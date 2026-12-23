//! Model downloads, against a small server that can misbehave.

#[path = "support/harness.rs"]
#[allow(dead_code)]
mod harness;
#[path = "support/http.rs"]
#[allow(dead_code)]
mod http;

use std::sync::{Arc, Mutex};

use harness::{Backend, Project, fast_options};
use http::{Request, write_head};
use lp_core::api::{Command, ModelState};
use lp_engine::Options;
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};

const SIZE: usize = 300_000;

#[derive(Clone, Copy, PartialEq)]
enum Answer {
    Correct,
    /// Always sends the whole file with status 200.
    IgnoreRange,
    WrongContent,
    /// Closes the connection after the given number of bytes.
    BreakAfter(usize),
    /// Sends the given number of bytes and then nothing more.
    StallAfter(usize),
    Status(u16),
}

/// Answers the first requests as listed and all others correctly.
struct Hub {
    url: String,
    /// Path and Range header of every request.
    requests: Arc<Mutex<Vec<(String, Option<String>)>>>,
}

fn content(name: &str) -> Vec<u8> {
    let seed = name.bytes().map(usize::from).sum::<usize>();
    (0..SIZE).map(|i| ((i * 31 + seed) % 251) as u8).collect()
}

impl Hub {
    async fn start(answers: &[Answer]) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(vec![]));
        let (log, answers) = (requests.clone(), answers.to_vec());
        tokio::spawn(async move {
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                let Some(request) = Request::read(&mut stream).await else { continue };
                let range = request.header("range").map(str::to_owned);
                let number = {
                    let mut log = log.lock().unwrap();
                    log.push((request.path.clone(), range.clone()));
                    log.len() - 1
                };
                let answer = answers.get(number).copied().unwrap_or(Answer::Correct);
                tokio::spawn(serve(stream, request.path, range, answer));
            }
        });
        Self { url, requests }
    }

    fn options(&self) -> Options {
        Options { hub_url: self.url.clone(), ..fast_options() }
    }

    fn ranges(&self) -> Vec<Option<String>> {
        self.requests.lock().unwrap().iter().map(|(_, range)| range.clone()).collect()
    }
}

async fn serve(mut stream: TcpStream, path: String, range: Option<String>, answer: Answer) {
    let mut content = content(path.rsplit('/').next().unwrap());
    let from =
        range.and_then(|r| r.trim_start_matches("bytes=").trim_end_matches('-').parse().ok());
    let from: usize = if answer == Answer::IgnoreRange { 0 } else { from.unwrap_or(0) };
    if let Answer::Status(status) = answer {
        return write_head(&mut stream, status, 0, "").await;
    }
    if from >= SIZE {
        return write_head(&mut stream, 416, 0, "").await;
    }
    if answer == Answer::WrongContent {
        content[SIZE - 1] ^= 1;
    }
    let range = format!("Content-Range: bytes {from}-{}/{SIZE}\r\n", SIZE - 1);
    let (status, extra) = if from > 0 { (206, range.as_str()) } else { (200, "") };
    write_head(&mut stream, status, SIZE - from, extra).await;
    let end = match answer {
        Answer::BreakAfter(count) | Answer::StallAfter(count) => from + count,
        _ => SIZE,
    };
    let _ = stream.write_all(&content[from..end]).await;
    if matches!(answer, Answer::StallAfter(_)) {
        std::future::pending::<()>().await;
    }
}

fn project(models: &[(&str, &[&str])]) -> Project {
    let models: Vec<(&str, Vec<(&str, Vec<u8>)>)> = models
        .iter()
        .map(|(id, files)| (*id, files.iter().map(|f| (*f, content(f))).collect()))
        .collect();
    let borrowed: Vec<(&str, Vec<(&str, &[u8])>)> = models
        .iter()
        .map(|(id, files)| (*id, files.iter().map(|(n, c)| (*n, c.as_slice())).collect()))
        .collect();
    let slices: Vec<(&str, &[(&str, &[u8])])> =
        borrowed.iter().map(|(id, files)| (*id, files.as_slice())).collect();
    let project = Project::with_models(&slices);
    project.change_settings(|s| s.start_engine_on_launch = false);
    project
}

fn installed(state: &ModelState) -> bool {
    *state == ModelState::Installed
}

fn failed(state: &ModelState) -> bool {
    matches!(state, ModelState::Failed { .. })
}

fn download(id: &str) -> Command {
    Command::DownloadModel(id.into())
}

#[tokio::test]
async fn models_are_downloaded_one_after_the_other() {
    let hub = Hub::start(&[]).await;
    let project = project(&[("a", &["1.bin", "2.bin"]), ("b", &["3.bin"])]);
    let mut backend = Backend::start_with(&project, hub.options());
    backend.send(download("a"));
    backend.send(download("b"));
    backend.model("b", |s| *s == ModelState::Waiting).await;
    backend.model("a", |s| *s == ModelState::Verifying).await;
    backend.model("a", installed).await;
    backend.model("b", installed).await;
    for name in ["1.bin", "2.bin", "3.bin"] {
        assert_eq!(std::fs::read(project.paths.models().join(name)).unwrap(), content(name));
        assert!(!project.paths.models().join(format!("{name}.part")).exists());
    }
    let paths: Vec<_> = hub.requests.lock().unwrap().iter().map(|(p, _)| p.clone()).collect();
    assert_eq!(paths, ["1.bin", "2.bin", "3.bin"].map(|f| format!("/o/r/resolve/abc/{f}")));
    backend.shutdown().await;
}

#[tokio::test]
async fn a_partial_file_is_resumed() {
    let hub = Hub::start(&[]).await;
    let project = project(&[("a", &["1.bin"])]);
    let partial = project.paths.models().join("1.bin.part");
    std::fs::write(&partial, &content("1.bin")[..1000]).unwrap();
    let mut backend = Backend::start_with(&project, hub.options());
    backend.send(download("a"));
    backend.model("a", installed).await;
    assert_eq!(hub.ranges(), [Some("bytes=1000-".into())]);
    backend.shutdown().await;
}

#[tokio::test]
async fn a_server_that_ignores_the_range_is_handled() {
    let hub = Hub::start(&[Answer::IgnoreRange]).await;
    let project = project(&[("a", &["1.bin"])]);
    std::fs::write(project.paths.models().join("1.bin.part"), vec![0; 1000]).unwrap();
    let mut backend = Backend::start_with(&project, hub.options());
    backend.send(download("a"));
    backend.model("a", installed).await;
    assert_eq!(hub.ranges().len(), 1);
    backend.shutdown().await;
}

#[tokio::test]
async fn complete_and_unusable_partial_files_are_handled() {
    let hub = Hub::start(&[Answer::Status(416)]).await;
    let project = project(&[("full", &["1.bin"]), ("refused", &["2.bin"])]);
    std::fs::write(project.paths.models().join("1.bin.part"), content("1.bin")).unwrap();
    std::fs::write(project.paths.models().join("2.bin.part"), vec![0; 1000]).unwrap();
    let mut backend = Backend::start_with(&project, hub.options());
    backend.send(download("full"));
    backend.model("full", installed).await;
    assert!(hub.ranges().is_empty(), "a complete file needs no request");
    backend.send(download("refused"));
    backend.model("refused", installed).await;
    assert_eq!(hub.ranges(), [Some("bytes=1000-".into()), None], "it starts again after 416");
    backend.shutdown().await;
}

#[tokio::test]
async fn broken_connections_and_server_errors_are_retried() {
    let hub = Hub::start(&[Answer::BreakAfter(5000), Answer::Status(503)]).await;
    let project = project(&[("a", &["1.bin"])]);
    let mut backend = Backend::start_with(&project, hub.options());
    backend.send(download("a"));
    backend.model("a", installed).await;
    let resumed = Some("bytes=5000-".to_owned());
    assert_eq!(hub.ranges(), [None, resumed.clone(), resumed]);
    backend.shutdown().await;
}

#[tokio::test]
async fn permanent_errors_are_not_retried() {
    let hub = Hub::start(&[Answer::Status(404)]).await;
    let project = project(&[("a", &["1.bin"])]);
    let mut backend = Backend::start_with(&project, hub.options());
    backend.send(download("a"));
    backend.model("a", failed).await;
    assert_eq!(hub.ranges().len(), 1);
    backend.shutdown().await;
}

#[tokio::test]
async fn a_hash_mismatch_deletes_the_partial_file() {
    let hub = Hub::start(&[Answer::WrongContent]).await;
    let project = project(&[("a", &["1.bin"])]);
    let mut backend = Backend::start_with(&project, hub.options());
    backend.send(download("a"));
    backend.model("a", failed).await;
    assert!(!project.paths.models().join("1.bin.part").exists());
    assert!(!project.paths.models().join("1.bin").exists());
    backend.send(download("a"));
    backend.model("a", installed).await;
    backend.shutdown().await;
}

#[tokio::test]
async fn a_paused_download_keeps_its_partial_file() {
    let hub = Hub::start(&[Answer::StallAfter(5000)]).await;
    let project = project(&[("a", &["1.bin"]), ("b", &["2.bin"])]);
    let partial = project.paths.models().join("1.bin.part");
    let mut backend = Backend::start_with(&project, hub.options());
    backend.send(download("a"));
    backend.send(download("b"));
    let arrived = async {
        while std::fs::metadata(&partial).map_or(0, |m| m.len()) < 5000 {
            tokio::task::yield_now().await;
        }
    };
    tokio::time::timeout(std::time::Duration::from_secs(10), arrived).await.unwrap();
    backend.send(Command::PauseDownload("a".into()));
    let paused = backend.model("a", |s| matches!(s, ModelState::Paused { .. })).await;
    assert_eq!(paused, ModelState::Paused { done: 5000, total: SIZE as u64 });
    backend.model("b", installed).await;
    backend.send(download("a"));
    backend.model("a", installed).await;
    assert_eq!(hub.ranges(), [None, None, Some("bytes=5000-".into())]);
    backend.shutdown().await;
}

#[tokio::test]
async fn deleting_a_model_keeps_shared_files() {
    let hub = Hub::start(&[]).await;
    let project = project(&[("a", &["own.bin", "shared.bin"]), ("b", &["shared.bin"])]);
    let models = project.paths.models();
    let mut backend = Backend::start_with(&project, hub.options());
    backend.send(download("a"));
    backend.model("a", installed).await;
    backend.model("b", installed).await;
    backend.send(Command::DeleteModel("a".into()));
    backend.model("a", |s| !installed(s)).await;
    assert!(!models.join("own.bin").exists() && models.join("shared.bin").exists());
    backend.send(Command::DeleteModel("b".into()));
    backend.model("b", |s| *s == ModelState::Missing).await;
    assert!(!models.join("shared.bin").exists());
    backend.shutdown().await;
}
