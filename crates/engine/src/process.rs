//! Starting child processes that cannot outlive the app, and stopping them.

use std::collections::VecDeque;
use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::runtime::Handle;
use tokio::sync::{mpsc as async_mpsc, oneshot, watch};

const TAIL_BYTES: usize = 16 * 1024;

/// Programs may start others, which the kernel would not kill together with the app. A small
/// watcher in the same process group waits for the app's end of a pipe to close and then ends the
/// whole group.
const WATCHED: &str = r#"
exec 3<&0 </dev/null
{ read -r _ <&3; kill -KILL 0; } >/dev/null 2>&1 &
exec 3<&-
exec "$@"
"#;

/// A command that runs `program` with a watcher. Its input is the watcher's pipe and must stay
/// open. Its output is piped too. Call [`kill_group`] after it has ended, to end the watcher.
pub fn watched(program: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new("bash");
    command
        .args(["-c", WATCHED, "watched"])
        .arg(program)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

struct SpawnRequest {
    command: Command,
    runtime: Handle,
    reply: oneshot::Sender<io::Result<Child>>,
}

/// Starts `command` as the leader of a new process group. The kernel kills it when the app dies.
pub async fn spawn(mut command: Command) -> io::Result<Child> {
    let app = std::process::id();
    command.process_group(0).kill_on_drop(true);
    // SAFETY: the closure only makes async-signal-safe system calls.
    unsafe {
        command.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                return Err(io::Error::last_os_error());
            }
            // The app may have died before the call above took effect.
            if libc::getppid() as u32 != app {
                return Err(io::Error::from_raw_os_error(libc::ESRCH));
            }
            Ok(())
        });
    }
    let (reply, answer) = oneshot::channel();
    let request = SpawnRequest { command, runtime: Handle::current(), reply };
    spawner().send(request).map_err(io::Error::other)?;
    answer.await.map_err(io::Error::other)?
}

/// PR_SET_PDEATHSIG fires when the spawning *thread* exits, and async worker threads may exit at
/// any time. This thread lives as long as the app.
fn spawner() -> &'static mpsc::Sender<SpawnRequest> {
    static SPAWNER: OnceLock<mpsc::Sender<SpawnRequest>> = OnceLock::new();
    SPAWNER.get_or_init(|| {
        let (sender, requests) = mpsc::channel::<SpawnRequest>();
        std::thread::Builder::new()
            .name("process-spawner".into())
            .spawn(move || {
                for SpawnRequest { mut command, runtime, reply } in requests {
                    let _runtime = runtime.enter();
                    let _ = reply.send(command.spawn());
                }
            })
            .expect("the system can start a thread");
        sender
    })
}

/// Waits until the owner of a task asks it to stop, or is gone.
pub async fn stop_requested(stop: &mut watch::Receiver<bool>) {
    let _ = stop.wait_for(|stop| *stop).await;
}

/// Ends the child's whole process group: SIGTERM first, SIGKILL after `grace`.
pub async fn stop_group(child: &mut Child, grace: Duration) {
    let Some(pid) = child.id() else { return };
    signal_group(pid, libc::SIGTERM);
    if tokio::time::timeout(grace, child.wait()).await.is_err() {
        signal_group(pid, libc::SIGKILL);
        let _ = child.wait().await;
    }
    signal_group(pid, libc::SIGKILL);
}

/// Ends what a finished group leader left behind.
pub fn kill_group(leader: u32) {
    signal_group(leader, libc::SIGKILL);
}

fn signal_group(leader: u32, signal: libc::c_int) {
    // SAFETY: plain system call. Every leader passed here was started with its own group.
    unsafe { libc::kill(-(leader as libc::pid_t), signal) };
}

/// Identifies one process across restarts of the app. A pid alone may have been reused.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct ProcessRecord {
    pid: u32,
    /// Clock ticks since boot, from `/proc/<pid>/stat`.
    start_time: u64,
}

impl ProcessRecord {
    pub fn of(pid: u32) -> Option<Self> {
        Some(Self { pid, start_time: start_time(pid)? })
    }

    pub fn save(&self, file: &Path) -> io::Result<()> {
        std::fs::write(file, serde_json::to_vec(self)?)
    }

    pub fn load(file: &Path) -> Option<Self> {
        serde_json::from_slice(&std::fs::read(file).ok()?).ok()
    }

    /// True only if this very process still runs and its command line contains all of `arguments`.
    pub fn is_running_with(&self, arguments: &[&Path]) -> bool {
        let Ok(line) = std::fs::read(format!("/proc/{}/cmdline", self.pid)) else { return false };
        let actual: Vec<&[u8]> = line.split(|b| *b == 0).collect();
        arguments.iter().all(|a| actual.contains(&a.as_os_str().as_encoded_bytes()))
            && start_time(self.pid) == Some(self.start_time)
    }

    /// Stops a process that is not our child. Call only after `is_running_with`.
    pub async fn stop(&self, grace: Duration) {
        signal_group(self.pid, libc::SIGTERM);
        let deadline = tokio::time::Instant::now() + grace;
        while start_time(self.pid) == Some(self.start_time) {
            if tokio::time::Instant::now() >= deadline {
                signal_group(self.pid, libc::SIGKILL);
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

/// None if the process does not exist or is a zombie.
fn start_time(pid: u32) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The second field is the program name in brackets and may itself contain spaces and brackets.
    let mut fields = stat[stat.rfind(')')? + 1..].split_whitespace();
    if fields.next()? == "Z" {
        return None;
    }
    fields.nth(18)?.parse().ok()
}

/// A log file that also keeps its last part in memory.
#[derive(Debug, Clone)]
pub struct Log(Arc<Mutex<LogInner>>);

#[derive(Debug)]
struct LogInner {
    file: Option<File>,
    tail: VecDeque<u8>,
    unused_lora_keys: Vec<String>,
}

/// The engine writes this for every part of a LoRA that the model has no place for.
const UNUSED_LORA_KEY: &str = "lora key not loaded: ";
const MAX_UNUSED_KEYS: usize = 20_000;

impl Log {
    /// Starts a new file and keeps the one before it as `<name>.previous.log`.
    pub fn create(folder: &Path, name: &str) -> Self {
        let path = folder.join(format!("{name}.log"));
        let previous: PathBuf = folder.join(format!("{name}.previous.log"));
        let _ = std::fs::rename(&path, previous);
        let file = std::fs::create_dir_all(folder).and_then(|()| File::create(&path));
        if let Err(error) = &file {
            tracing::warn!("cannot write {}: {error}", path.display());
        }
        Self(Arc::new(Mutex::new(LogInner {
            file: file.ok(),
            tail: VecDeque::new(),
            unused_lora_keys: vec![],
        })))
    }

    pub fn write(&self, bytes: &[u8]) {
        let mut log = self.0.lock().expect("log lock");
        if let Some(file) = &mut log.file {
            let _ = file.write_all(bytes);
        }
        log.tail.extend(bytes);
        let excess = log.tail.len().saturating_sub(TAIL_BYTES);
        log.tail.drain(..excess);
    }

    /// The last lines, without colour codes and overwritten progress bars.
    pub fn tail(&self) -> String {
        let bytes: Vec<u8> = self.0.lock().expect("log lock").tail.iter().copied().collect();
        let text = String::from_utf8_lossy(&bytes);
        let lines: Vec<String> = text.lines().map(clean_line).filter(|l| !l.is_empty()).collect();
        lines[lines.len().saturating_sub(60)..].join("\n")
    }

    /// Copies everything from a child's output into the log until it closes.
    pub async fn copy_from(self, mut source: impl AsyncRead + Unpin) {
        let mut buffer = [0; 8192];
        // The end of the last piece, which may be an incomplete line.
        let mut line = vec![];
        while let Ok(count @ 1..) = source.read(&mut buffer).await {
            self.write(&buffer[..count]);
            for piece in buffer[..count].split_inclusive(|byte| *byte == b'\n') {
                if line.len() < TAIL_BYTES {
                    line.extend_from_slice(piece);
                }
                if piece.ends_with(b"\n") {
                    self.notice_line(&String::from_utf8_lossy(&line));
                    line.clear();
                }
            }
        }
    }

    fn notice_line(&self, line: &str) {
        let Some((_, key)) = line.split_once(UNUSED_LORA_KEY) else { return };
        let keys = &mut self.0.lock().expect("log lock").unused_lora_keys;
        if keys.len() < MAX_UNUSED_KEYS {
            keys.push(key.trim().to_owned());
        }
    }

    /// The unused parts of LoRAs since the last call.
    pub fn take_unused_lora_keys(&self) -> Vec<String> {
        std::mem::take(&mut self.0.lock().expect("log lock").unused_lora_keys)
    }
}

/// Passes on every line until the source closes.
pub async fn send_lines(
    source: impl AsyncRead + Unpin,
    sender: async_mpsc::UnboundedSender<String>,
) {
    let mut reader = BufReader::new(source);
    let mut line = vec![];
    while let Ok(1..) = reader.read_until(b'\n', &mut line).await {
        let _ = sender.send(clean_line(&String::from_utf8_lossy(&line)));
        line.clear();
    }
}

/// Removes terminal colour codes and everything that a carriage return would overwrite.
pub fn clean_line(line: &str) -> String {
    let visible = line.trim_end().rsplit('\r').next().unwrap_or_default();
    let mut clean = String::with_capacity(visible.len());
    let mut chars = visible.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            chars.by_ref().find(|c| c.is_ascii_alphabetic());
        } else {
            clean.push(c);
        }
    }
    clean
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sleeper() -> Command {
        let mut command = Command::new("sleep");
        command.arg("60");
        command
    }

    #[tokio::test]
    async fn a_record_matches_only_the_same_process_and_command() {
        let mut child = spawn(sleeper()).await.unwrap();
        let record = ProcessRecord::of(child.id().unwrap()).unwrap();
        assert!(record.is_running_with(&[Path::new("60")]));
        assert!(!record.is_running_with(&[Path::new("61")]));
        let reused = ProcessRecord { start_time: record.start_time + 1, ..record };
        assert!(!reused.is_running_with(&[Path::new("60")]));
        stop_group(&mut child, Duration::from_secs(5)).await;
        assert_eq!(ProcessRecord::of(reused.pid), None);
    }

    #[tokio::test]
    async fn a_group_that_ignores_sigterm_is_killed_with_its_children() {
        let mut command = Command::new("sh");
        command.args(["-c", "trap '' TERM; sleep 60 & echo $!; wait; wait"]);
        command.stdout(std::process::Stdio::piped());
        let mut child = spawn(command).await.unwrap();
        let mut buffer = [0; 32];
        let count = child.stdout.as_mut().unwrap().read(&mut buffer).await.unwrap();
        let grandchild: u32 =
            std::str::from_utf8(&buffer[..count]).unwrap().trim().parse().unwrap();
        assert!(start_time(grandchild).is_some());
        stop_group(&mut child, Duration::from_millis(50)).await;
        while start_time(grandchild).is_some() {
            tokio::task::yield_now().await;
        }
    }

    #[tokio::test]
    async fn a_watched_group_ends_when_the_app_is_gone() {
        let mut command = watched("sh");
        command.args(["-c", "sleep 60 & echo $!; wait"]);
        let mut child = spawn(command).await.unwrap();
        let mut buffer = [0; 32];
        let count = child.stdout.as_mut().unwrap().read(&mut buffer).await.unwrap();
        let grandchild: u32 =
            std::str::from_utf8(&buffer[..count]).unwrap().trim().parse().unwrap();
        assert!(start_time(grandchild).is_some());
        // The kernel closes the pipe in the same way when the app is killed.
        drop(child.stdin.take());
        child.wait().await.unwrap();
        while start_time(grandchild).is_some() {
            tokio::task::yield_now().await;
        }
    }

    #[tokio::test]
    async fn unused_lora_keys_are_collected_from_the_output() {
        let folder = tempfile::tempdir().unwrap();
        let log = Log::create(folder.path(), "test");
        let line = |n| format!("\u{1b}[33m[WARNING]\u{1b}[0m lora key not loaded: key.{n}\n");
        let text: String = (0..1000).map(line).collect();
        log.clone().copy_from(format!("start\n{text}end").as_bytes()).await;
        let keys = log.take_unused_lora_keys();
        assert_eq!((keys.len(), keys[999].as_str()), (1000, "key.999"));
        assert!(log.take_unused_lora_keys().is_empty());
    }

    #[test]
    fn log_lines_are_readable() {
        assert_eq!(clean_line("\u{1b}[32m[INFO]\u{1b}[0m ready\n"), "[INFO] ready");
        assert_eq!(clean_line(" 10%|#\r 100%|##########\r\n"), " 100%|##########");
    }
}
