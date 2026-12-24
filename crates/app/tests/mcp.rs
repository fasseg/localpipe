//! Starts the real program as an agent would, with the real library in an empty folder. Nothing
//! is installed there, so no engine starts.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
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
    /// What it tells the user.
    log: Receiver<String>,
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
        Self::start_with(&[])
    }

    fn start_with(arguments: &[&str]) -> Self {
        let (project, game) = (project(), tempfile::tempdir().unwrap());
        let data = tempfile::tempdir().unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_localpipe"))
            .arg("mcp")
            .args(arguments)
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
        let log = read(child.stderr.take().unwrap());
        let lines = read(child.stdout.take().unwrap());
        let stdin = child.stdin.take();
        Self { child, stdin, lines, log, data, _project: project, game }
    }

    /// Where it listens for agents on other computers.
    fn address(&self) -> SocketAddr {
        let end = Instant::now() + PATIENCE;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            let line = self.log.recv_timeout(left).expect("it says where it listens");
            if let Some((_, url)) = line.split_once("agents can connect to http://") {
                return url.strip_suffix("/mcp").unwrap().parse().unwrap();
            }
        }
    }

    fn key(&self) -> String {
        let file = self.data.path().join("runtime/agents.key");
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "only the user can read it");
        std::fs::read_to_string(file).unwrap().trim().to_owned()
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

/// All lines, so that the program never has to wait for a reader.
fn read(from: impl Read + Send + 'static) -> Receiver<String> {
    let (sender, lines) = channel();
    std::thread::spawn(move || {
        for line in BufReader::new(from).lines().map_while(Result::ok) {
            let _ = sender.send(line);
        }
    });
    lines
}

/// The status of an HTTP answer, its headers in small letters, and its body.
fn request(to: SocketAddr, first: &str, headers: &[&str], body: &str) -> (u16, String, String) {
    let mut stream = TcpStream::connect(to).unwrap();
    stream.set_read_timeout(Some(PATIENCE)).unwrap();
    let length = format!("Content-Length: {}", body.len());
    let usual = ["Host: a-name-in-the-network:7420", "Connection: close", &length];
    let head = [&[first], &usual[..], headers].concat().join("\r\n");
    write!(stream, "{head}\r\n\r\n{body}").unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    let (head, body) = answer.split_once("\r\n\r\n").unwrap();
    (head[9..12].parse().unwrap(), head.to_lowercase(), body.to_owned())
}

/// Asks as an agent on another computer. The answer comes as an event.
fn ask_over_network(
    to: SocketAddr,
    key: &str,
    session: Option<&str>,
    message: &Value,
) -> (String, Option<Value>) {
    let key = format!("Authorization: Bearer {key}");
    let session = session.map(|id| format!("Mcp-Session-Id: {id}"));
    let mut headers = vec![
        key.as_str(),
        "Content-Type: application/json",
        "Accept: application/json, text/event-stream",
        "MCP-Protocol-Version: 2025-11-25",
    ];
    headers.extend(session.as_deref());
    let (status, head, body) = request(to, "POST /mcp HTTP/1.1", &headers, &message.to_string());
    assert!((200..300).contains(&status), "{status}: {body}");
    let events = body.lines().filter_map(|line| line.strip_prefix("data:"));
    let mut events = events.filter_map(|data| serde_json::from_str::<Value>(data.trim()).ok());
    let session = head.lines().find_map(|line| line.strip_prefix("mcp-session-id: "));
    let answer = events.find(|event| event["id"] == message["id"] && !event["id"].is_null());
    (session.unwrap_or_default().to_owned(), answer)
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
    for wrong in [&["--listen"][..], &["--listen", "7420"], &["--listen", "example.org:7420"]] {
        assert!(run(wrong).contains("needs an address and a port"), "{wrong:?}");
    }
}

#[test]
fn agents_on_other_computers_are_served_until_a_signal() {
    let mut program = Program::start_with(&["--listen", "127.0.0.1:0"]);
    let to = program.address();
    // It does not end with the terminal it was started from.
    program.stdin = None;
    let key = program.key();

    let hello = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-11-25", "capabilities": {},
        "clientInfo": { "name": "claude-code", "version": "2.2.0" } } });
    let (session, server) = ask_over_network(to, &key, None, &hello);
    let about = server.unwrap()["result"]["instructions"].as_str().unwrap().to_owned();
    assert!(about.contains("make_game_asset") && about.contains("on another computer"), "{about}");
    let ready = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
    ask_over_network(to, &key, Some(&session), &ready);
    let call = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call",
                       "params": { "name": "overview", "arguments": {} } });
    let (_, answer) = ask_over_network(to, &key, Some(&session), &call);
    let answer = answer.unwrap()["result"]["structuredContent"].clone();
    assert_eq!(answer["folders"], json!([program.game()]), "{answer}");

    // Sessions keep connections open, which must not hold up the end.
    let _idle = TcpStream::connect(to).unwrap();
    program.signal(libc::SIGTERM);
    program.ends();
}

#[test]
fn nobody_gets_in_without_the_key() {
    let program = Program::start_with(&["--listen", "127.0.0.1:0"]);
    let (to, key) = (program.address(), program.key());
    let bearer = |key: &str| format!("Authorization: Bearer {key}");
    let list = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }).to_string();
    let short = &key[..key.len() - 1];
    let (no_key, cut, long) = (bearer(""), bearer(short), bearer(&format!("{key}0")));
    let basic = format!("Authorization: Basic {key}");
    let wrong: [&[&str]; 6] =
        [&[], &[&no_key], &[&cut], &[&long], &[&basic], &["Authorization: x"]];
    for headers in wrong {
        for first in ["POST /mcp HTTP/1.1", "GET /mcp HTTP/1.1", "GET / HTTP/1.1"] {
            let (status, head, body) = request(to, first, headers, &list);
            assert_eq!(status, 401, "{first} {headers:?}: {body}");
            assert!(head.contains("www-authenticate: bearer") && !body.contains("tools"));
        }
    }
    let good = bearer(&key);
    assert_eq!(request(to, "GET /other HTTP/1.1", &[&good], "").0, 404);
    // A web page cannot use the key of an agent, even if it knows it.
    let page = ["Origin: http://evil.example", &good, "Content-Type: application/json"];
    assert_eq!(request(to, "POST /mcp HTTP/1.1", &page, &list).0, 403);

    // The key stays the same, and its file is never overwritten.
    let again = Command::new(env!("CARGO_BIN_EXE_localpipe"))
        .args(["mcp", "--listen", &to.to_string()])
        .env("LOCALPIPE_HOME", program._project.path())
        .env("LOCALPIPE_DATA", program.data.path())
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let text = String::from_utf8(again.stderr).unwrap();
    assert!(
        !again.status.success() && text.contains("Another program already uses port"),
        "{text}"
    );
    assert_eq!(program.key(), key);
    assert!(!program.log.try_iter().any(|line| line.contains(&key)), "the key is not logged");
}

#[test]
fn a_key_that_could_be_guessed_is_refused() {
    let (project, data) = (project(), tempfile::tempdir().unwrap());
    std::fs::create_dir(data.path().join("runtime")).unwrap();
    std::fs::write(data.path().join("runtime/agents.key"), "secret\n").unwrap();
    let free = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().to_string();
    let output = Command::new(env!("CARGO_BIN_EXE_localpipe"))
        .args(["mcp", "--listen", &free])
        .env("LOCALPIPE_HOME", project.path())
        .env("LOCALPIPE_DATA", data.path())
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let text = String::from_utf8(output.stderr).unwrap();
    assert!(!output.status.success() && text.contains("too short"), "{text}");
    assert!(!text.contains("secret"), "{text}");
}
