//! Keeps one engine process running: starts it, waits until it answers, restarts it after a
//! crash, and stops it.

use std::collections::VecDeque;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use lp_core::training::STAGES_FOLDER;
use lp_core::{AddonKind, ProjectPaths, Settings};
use tokio::net::TcpListener;
use tokio::process::{Child, Command};
use tokio::sync::watch;
use tokio::time::{Instant, sleep, timeout};

use crate::Options;
use crate::client::Client;
use crate::process::{self, Log, ProcessRecord};

/// The folder of our own nodes, see `python/nodes`.
const NODES: &str = "localpipe_nodes";
const MAX_CRASHES: usize = 3;
const HEALTH_CHECK: Duration = Duration::from_millis(200);

#[derive(Debug)]
pub enum EngineEvent {
    Ready(Client, Log),
    /// Will be restarted. `attempt` counts recent crashes, starting at 1.
    Crashed {
        attempt: u32,
        log_tail: String,
    },
    /// Will not be restarted.
    GaveUp {
        message: String,
        log_tail: String,
    },
    /// Always the last event. The process is gone.
    Ended,
}

pub struct Supervisor {
    pub paths: ProjectPaths,
    pub settings: Settings,
    pub options: Options,
    pub stop: watch::Receiver<bool>,
}

enum RunEnd {
    Stopped,
    Crashed { reason: String, log_tail: String },
}

impl Supervisor {
    pub async fn run(mut self, report: impl Fn(EngineEvent) + Send + Sync) {
        let mut crashes = VecDeque::new();
        while let RunEnd::Crashed { reason, log_tail } = self.run_once(&report).await {
            tracing::warn!("engine crashed: {reason}");
            crashes.push_back(Instant::now());
            while crashes.front().is_some_and(|c| c.elapsed() > self.options.crash_window) {
                crashes.pop_front();
            }
            if crashes.len() >= MAX_CRASHES {
                let message = format!("The engine stopped {MAX_CRASHES} times in a row. {reason}");
                report(EngineEvent::GaveUp { message, log_tail });
                break;
            }
            let attempt = crashes.len() as u32;
            report(EngineEvent::Crashed { attempt, log_tail });
            tokio::select! {
                () = sleep(self.options.restart_delay * 2u32.pow(attempt - 1)) => {}
                () = process::stop_requested(&mut self.stop) => break,
            }
        }
        report(EngineEvent::Ended);
    }

    async fn run_once(&mut self, report: &(impl Fn(EngineEvent) + Sync)) -> RunEnd {
        let log = Log::create(&self.paths.logs(), "engine");
        let started = match self.start(&log).await {
            Ok(started) => started,
            Err(e) => {
                let reason = format!("It could not be started: {e}");
                return RunEnd::Crashed { reason, log_tail: log.tail() };
            }
        };
        let (mut child, client) = started;
        let leader = child.id();
        let mut ready = false;
        let deadline = Instant::now() + self.options.startup_timeout;
        let end = loop {
            tokio::select! {
                () = process::stop_requested(&mut self.stop) => {
                    process::stop_group(&mut child, self.options.stop_grace).await;
                    break RunEnd::Stopped;
                }
                status = child.wait() => {
                    // Lets the log readers catch up with the last lines.
                    sleep(Duration::from_millis(50)).await;
                    let status = status.map_or_else(|e| e.to_string(), |s| s.to_string());
                    let reason = format!("It ended by itself ({status}).");
                    break RunEnd::Crashed { reason, log_tail: log.tail() };
                }
                answered = is_ready(&client), if !ready => {
                    if answered {
                        ready = true;
                        report(EngineEvent::Ready(client.clone(), log.clone()));
                    } else if Instant::now() > deadline {
                        process::stop_group(&mut child, self.options.stop_grace).await;
                        let reason = "It did not become ready in time.".into();
                        break RunEnd::Crashed { reason, log_tail: log.tail() };
                    }
                }
            }
        };
        if let Some(leader) = leader {
            process::kill_group(leader);
        }
        let _ = std::fs::remove_file(pid_file(&self.paths));
        end
    }

    async fn start(&self, log: &Log) -> io::Result<(Child, Client)> {
        prepare_base(&self.paths)?;
        let port = TcpListener::bind("127.0.0.1:0").await?.local_addr()?.port();
        let client = Client::new(port).map_err(io::Error::other)?;
        let mut command = Command::new(self.paths.engine_python());
        command
            .arg(main_script(&self.paths))
            .args(["--listen", "127.0.0.1", "--port", &port.to_string(), "--base-directory"])
            .arg(self.paths.engine_base())
            .args(engine_arguments(&self.settings))
            .envs(environment(&self.paths))
            .current_dir(self.paths.engine_dir())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = process::spawn(command).await?;
        tokio::spawn(log.clone().copy_from(child.stdout.take().expect("stdout is piped")));
        tokio::spawn(log.clone().copy_from(child.stderr.take().expect("stderr is piped")));
        if let Some(record) = child.id().and_then(ProcessRecord::of) {
            record.save(&pid_file(&self.paths))?;
        }
        Ok((child, client))
    }
}

async fn is_ready(client: &Client) -> bool {
    sleep(HEALTH_CHECK).await;
    timeout(Duration::from_secs(5), client.is_ready()).await.unwrap_or(false)
}

fn engine_arguments(settings: &Settings) -> Vec<String> {
    let reserve = settings.reserve_vram_gb.to_string();
    let preview = if settings.live_preview { "auto" } else { "none" };
    [
        "--disable-auto-launch",
        "--disable-all-custom-nodes",
        // Except our own ones, see `prepare_base`.
        "--whitelist-custom-nodes",
        NODES,
        "--offline",
        // Otherwise repeating a finished job returns no files, because we have moved them away.
        "--force-output-rerun",
        "--preview-method",
        preview,
        "--reserve-vram",
        &reserve,
        // With dynamic VRAM, which is on for this GPU, `--reserve-vram` alone does not stop
        // PyTorch from filling the reserve. This does.
        "--vram-headroom",
        &reserve,
    ]
    .map(str::to_owned)
    .into()
}

/// Same values as `scripts/env.sh`, so that all caches stay inside the project.
fn environment(paths: &ProjectPaths) -> Vec<(&'static str, PathBuf)> {
    let cache = paths.cache();
    vec![
        ("HF_HOME", cache.join("huggingface")),
        ("HF_HUB_DISABLE_TELEMETRY", "1".into()),
        ("TORCH_HOME", cache.join("torch")),
        ("MIOPEN_USER_DB_PATH", cache.join("miopen/db")),
        ("MIOPEN_CUSTOM_CACHE_DIR", cache.join("miopen/kernels")),
        ("HIPBLAS_WORKSPACE_CONFIG", ":65536:8".into()),
    ]
}

fn prepare_base(paths: &ProjectPaths) -> io::Result<()> {
    let base = paths.engine_base();
    for folder in ["input", "output", "temp", "user", "custom_nodes"] {
        std::fs::create_dir_all(base.join(folder))?;
    }
    let loras = paths.models().join(AddonKind::Lora.folder());
    std::fs::create_dir_all(&loras)?;
    std::fs::create_dir_all(paths.trainings())?;
    link(&paths.models(), &base.join("models"))?;
    link(&paths.nodes().join(NODES), &base.join("custom_nodes").join(NODES))?;
    // Lets the engine load stages of a training for the test pictures.
    link(&paths.trainings(), &loras.join(STAGES_FOLDER))
}

/// Makes `link` lead to `target`. Something else with that name stays, unless it is a link.
fn link(target: &Path, link: &Path) -> io::Result<()> {
    // It may lead to a project folder that has been moved, or to another version of the app.
    if link.is_symlink() && std::fs::read_link(link)? != target {
        std::fs::remove_file(link)?;
    }
    if link.symlink_metadata().is_ok() {
        return Ok(());
    }
    std::os::unix::fs::symlink(target, link)
}

fn main_script(paths: &ProjectPaths) -> PathBuf {
    paths.engine_dir().join("main.py")
}

fn pid_file(paths: &ProjectPaths) -> PathBuf {
    paths.runtime().join("engine.pid")
}

/// Stops an engine that an earlier run of the app left behind. The caller must hold the app's
/// lock, so that the engine cannot belong to another running app.
pub async fn clean_up_earlier_engine(paths: &ProjectPaths, grace: Duration) {
    let file = pid_file(paths);
    if let Some(record) = ProcessRecord::load(&file) {
        let (script, base) = (main_script(paths), paths.engine_base());
        let ours: [&Path; 2] = [&script, &base];
        if record.is_running_with(&ours) {
            tracing::warn!("stopping an engine left by an earlier run");
            record.stop(grace).await;
        }
    }
    let _ = std::fs::remove_file(file);
}
