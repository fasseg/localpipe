//! A small web server that plays Civitai or its storage. Tests say what each path answers.

use std::sync::{Arc, Mutex};

use lp_core::online::BUILT_IN_HOSTS;
use lp_core::{HostSetting, Settings};
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};

use crate::harness::sha256;
use crate::http::{Request, write_head};

#[derive(Debug, Clone)]
pub enum Answer {
    Json(Value),
    Status(u16),
    Redirect(String),
    /// Supports the Range header.
    File(Vec<u8>),
    /// Sends this many bytes of the file and then nothing more.
    Stall(Vec<u8>, usize),
    /// A web page with status 200.
    Page,
    /// Never answers.
    Hang,
}

#[derive(Debug, Clone)]
pub struct Seen {
    pub path: String,
    pub key: Option<String>,
    pub range: Option<String>,
    pub agent: Option<String>,
}

pub struct Site {
    /// Address with the port, as in the settings.
    pub host: String,
    answers: Arc<Mutex<Vec<(String, Answer)>>>,
    seen: Arc<Mutex<Vec<Seen>>>,
}

impl Site {
    pub async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let host = listener.local_addr().unwrap().to_string();
        let answers: Arc<Mutex<Vec<(String, Answer)>>> = Arc::default();
        let seen: Arc<Mutex<Vec<Seen>>> = Arc::default();
        let (table, log) = (answers.clone(), seen.clone());
        tokio::spawn(async move {
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                let (table, log) = (table.clone(), log.clone());
                tokio::spawn(async move {
                    let Some(request) = Request::read(&mut stream).await else { return };
                    let header = |name| request.header(name).map(str::to_owned);
                    let range = header("range");
                    log.lock().unwrap().push(Seen {
                        path: request.path.clone(),
                        key: header("authorization"),
                        range: range.clone(),
                        agent: header("user-agent"),
                    });
                    let answer = {
                        let table = table.lock().unwrap();
                        let fits = |(path, _): &&(String, Answer)| request.path.starts_with(path);
                        table.iter().rev().find(fits).map(|(_, answer)| answer.clone())
                    };
                    send(&mut stream, answer.unwrap_or(Answer::Status(404)), range).await;
                });
            }
        });
        Self { host, answers, seen }
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.host)
    }

    /// Later rules win over earlier ones.
    pub fn on(&self, path: &str, answer: Answer) {
        self.answers.lock().unwrap().push((path.to_owned(), answer));
    }

    /// Answers every search with these models.
    pub fn search(&self, items: &[Value], next: Option<&str>) {
        let answer = json!({"items": items, "metadata": {"nextCursor": next}});
        self.on("/api/v1/models?", Answer::Json(answer));
    }

    pub fn seen(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }

    /// A LoRA with one version, whose number is ten times that of the model.
    pub fn model(&self, id: u64, name: &str, content: &[u8]) -> Value {
        json!({
            "id": id, "name": name, "type": "LORA", "nsfw": false, "nsfwLevel": 1,
            "tags": ["test"], "allowCommercialUse": ["Image"],
            "modelVersions": [self.version(id * 10, name, content)],
        })
    }

    pub fn version(&self, id: u64, name: &str, content: &[u8]) -> Value {
        json!({
            "id": id, "name": "v1", "baseModel": "ZImageTurbo", "trainedWords": ["trigger"],
            "files": [{
                "name": format!("{name}.safetensors"), "type": "Model", "primary": true,
                "sizeKB": content.len() as f64 / 1024.0, "metadata": {"format": "SafeTensor"},
                "hashes": {"SHA256": sha256(content).to_uppercase()},
            }],
            "images": [{"url": self.url(&format!("/original=true/{id}.jpeg")), "nsfwLevel": 1}],
        })
    }
}

async fn send(stream: &mut TcpStream, answer: Answer, range: Option<String>) {
    let (content, sent) = match answer {
        Answer::Json(value) => {
            let text = value.to_string();
            write_head(stream, 200, text.len(), "Content-Type: application/json\r\n").await;
            let _ = stream.write_all(text.as_bytes()).await;
            return;
        }
        Answer::Page => {
            write_head(stream, 200, 4, "Content-Type: text/html; charset=utf-8\r\n").await;
            let _ = stream.write_all(b"<p/>").await;
            return;
        }
        Answer::Status(status) => return write_head(stream, status, 0, "").await,
        Answer::Redirect(target) => {
            return write_head(stream, 307, 0, &format!("Location: {target}\r\n")).await;
        }
        Answer::Hang => return std::future::pending().await,
        Answer::File(content) => {
            let length = content.len();
            (content, length)
        }
        Answer::Stall(content, sent) => (content, sent),
    };
    let from = range.map_or(0, |range| {
        range.trim_start_matches("bytes=").trim_end_matches('-').parse::<usize>().unwrap()
    });
    let size = content.len();
    let extra = format!("Content-Range: bytes {from}-{}/{size}\r\n", size - 1);
    let (status, extra) = if from > 0 { (206, extra.as_str()) } else { (200, "") };
    write_head(stream, status, size - from, extra).await;
    let _ = stream.write_all(&content[from..sent.max(from)]).await;
    if sent < size {
        std::future::pending::<()>().await;
    }
}

pub const PICTURE: &[u8] = b"\xff\xd8\xff small picture";

/// Uses only these hosts, so that a test never reaches the internet.
pub fn use_hosts(settings: &mut Settings, sites: &[&Site]) {
    let own = sites.iter().map(|site| HostSetting { host: site.host.clone(), enabled: true });
    let built_in = BUILT_IN_HOSTS.map(|host| HostSetting { host: host.into(), enabled: false });
    settings.hosts = own.chain(built_in).collect();
    settings.start_engine_on_launch = false;
}
