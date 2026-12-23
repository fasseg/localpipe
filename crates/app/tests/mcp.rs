//! Starts the real program as an agent would, with the real library in an empty folder. Nothing
//! is installed there, so no engine starts.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tempfile::TempDir;

const PATIENCE: Duration = Duration::from_secs(20);

struct Program {
    child: Child,
    stdin: Option<ChildStdin>,
    /// Every line of stdout, without anything left out.
    lines: Receiver<String>,
    data: TempDir,
    _project: TempDir,
    game: TempDir,
}

fn project() -> TempDir {
    let folder = tempfile::tempdir().unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for file in ["catalog.toml", "presets.toml"] {
        std::fs::copy(root.join(file), folder.path().join(file)).unwrap();
    }
    std::fs::create_dir(folder.path().join("workflows")).unwrap();
    for file in std::fs::read_dir(root.join("workflows")).unwrap().flatten() {
        if file.path().is_file() {
            std::fs::copy(file.path(), folder.path().join("workflows").join(file.file_name()))
                .unwrap();
        }
    }
    folder
}

impl Program {
    fn start() -> Self {
        let (project, game) = (project(), tempfile::tempdir().unwrap());
        let data = tempfile::tempdir().unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_localpipe"))
            .arg("mcp")
            .current_dir("/")
            .env("LOCALPIPE_HOME", project.path())
            .env("LOCALPIPE_DATA", data.path())
            .env("CLAUDE_PROJECT_DIR", game.path())
            .env("RUST_LOG", "debug")
            // There is no display for an agent.
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stderr = child.stderr.take().unwrap();
        std::thread::spawn(move || stderr.read_to_end(&mut Vec::new()));
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let (sender, lines) = channel();
        std::thread::spawn(move || {
            for line in stdout.lines().map_while(Result::ok) {
                let _ = sender.send(line);
            }
        });
        let stdin = child.stdin.take();
        Self { child, stdin, lines, data, _project: project, game }
    }

    fn send(&mut self, message: &Value) {
        writeln!(self.stdin.as_mut().unwrap(), "{message}").unwrap();
    }

    /// The answer to a request. Everything else on the way has to be a message, too.
    fn ask(&mut self, id: u64, method: &str, params: Value) -> Value {
        self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        loop {
            let line = self.lines.recv_timeout(PATIENCE).expect("there is an answer");
            let message = message(&line);
            if message["id"] == id {
                assert!(message.get("error").is_none(), "{message}");
                return message["result"].clone();
            }
        }
    }

    fn game(&self) -> PathBuf {
        self.game.path().canonicalize().unwrap()
    }

    /// Ends by itself, quickly and without an error, and says nothing more.
    fn ends(mut self) {
        let end = Instant::now() + PATIENCE;
        let status = loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                break status;
            }
            assert!(Instant::now() < end, "the program goes on");
            std::thread::sleep(Duration::from_millis(10));
        };
        assert!(status.success(), "{status}");
        self.lines.iter().for_each(|line| drop(message(&line)));
    }

    fn signal(&self, signal: i32) {
        // SAFETY: this is a child that has not been waited for, so the number is still its own.
        assert_eq!(unsafe { libc::kill(self.child.id() as i32, signal) }, 0);
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn message(line: &str) -> Value {
    let message: Value = serde_json::from_str(line).unwrap_or_else(|_| panic!("no JSON: {line}"));
    assert_eq!(message["jsonrpc"], "2.0", "{line}");
    message
}

/// What every request carries since 2026-07-28.
fn meta() -> Value {
    json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientInfo": { "name": "claude-code", "version": "2.2.0" },
        "io.modelcontextprotocol/clientCapabilities": {},
    })
}

fn greet_as_before(program: &mut Program) {
    let hello = json!({ "protocolVersion": "2025-11-25", "capabilities": {},
                        "clientInfo": { "name": "claude-code", "version": "2.2.0" } });
    let server = program.ask(1, "initialize", hello);
    assert_eq!(server["protocolVersion"], "2025-11-25");
    assert!(server["instructions"].as_str().unwrap().contains("make_game_asset"));
    program.send(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
}

#[test]
fn an_agent_with_the_older_protocol_is_served_until_stdin_closes() {
    let mut program = Program::start();
    greet_as_before(&mut program);
    let listed = program.ask(2, "tools/list", json!({}));
    assert_eq!(listed["tools"].as_array().unwrap().len(), 15);
    let call = json!({ "name": "overview", "arguments": {} });
    let answer = program.ask(3, "tools/call", call)["structuredContent"].clone();
    assert_eq!(answer["ready"], false, "{answer}");
    assert_eq!(answer["folders"], json!([program.game()]), "the project of the agent");
    assert!(answer["problems"][0].as_str().unwrap().contains("Install the engine"));
    assert!(program.data.path().join("library/localpipe.db").is_file(), "it uses its own data");
    program.stdin = None;
    program.ends();
}

#[test]
fn an_agent_with_the_newer_protocol_is_served_until_a_signal() {
    for signal in [libc::SIGINT, libc::SIGTERM] {
        let mut program = Program::start();
        let server = program.ask(1, "server/discover", json!({ "_meta": meta() }));
        let versions = server["supportedVersions"].as_array().unwrap();
        assert!(versions.contains(&"2026-07-28".into()), "{server}");
        let call = json!({ "name": "make_pictures", "arguments": { "description": "a barrel" },
                           "_meta": meta() });
        let answer = program.ask(2, "tools/call", call);
        assert_eq!(answer["isError"], true);
        let text = answer["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("only the user can install it"), "{text}");
        program.signal(signal);
        program.ends();
    }
}

#[test]
fn it_ends_before_anyone_has_said_anything() {
    let mut program = Program::start();
    program.stdin = None;
    program.ends();

    let program = Program::start();
    // Without a greeting there is no sign that it listens for signals already.
    std::thread::sleep(Duration::from_millis(1500));
    program.signal(libc::SIGTERM);
    program.ends();
}

#[test]
fn a_wrong_folder_is_refused_at_once() {
    let run = |arguments: &[&str]| {
        let data = project();
        let mut program = Command::new(env!("CARGO_BIN_EXE_localpipe"));
        program.arg("mcp").args(arguments).env("LOCALPIPE_HOME", data.path());
        program.env_remove("LOCALPIPE_DATA");
        let output = program.stdin(Stdio::null()).output().unwrap();
        assert!(!output.status.success() && output.stdout.is_empty());
        String::from_utf8(output.stderr).unwrap()
    };
    assert!(run(&["--folder", "/"]).contains("Choose the folder of one project"));
    assert!(run(&["--folder", "/nowhere"]).contains("does not exist"));
    assert!(run(&["--folder"]).contains("needs the path"));
    assert!(run(&["--port", "80"]).contains("Usage"));
}
