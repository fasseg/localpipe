//! ComfyUI's HTTP and websocket protocol. See `server.py`, `protocol.py` and
//! `comfy_execution/progress.py` in the engine.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use tokio::net::TcpStream;
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

use crate::progress::NodeProgress;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// PyTorch keeps a little memory even when every model is unloaded.
const UNLOADED_BYTES: u64 = 1 << 30;

pub type Result<T> = std::result::Result<T, ClientError>;

#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    #[error("{0}")]
    Http(#[from] reqwest::Error),
    #[error("{0}")]
    Socket(#[from] Box<tokio_tungstenite::tungstenite::Error>),
    #[error("the engine closed the connection")]
    Disconnected,
    /// The engine refused the graph.
    #[error("the engine rejected the job")]
    Rejected(Value),
}

#[derive(Debug, Clone)]
pub struct Client {
    http: reqwest::Client,
    address: String,
}

/// What the app needs from the engine's websocket messages.
#[derive(Debug)]
pub enum EngineMessage {
    /// These nodes are reused from an earlier job and will not run.
    Cached(Vec<String>),
    Progress(BTreeMap<String, NodeProgress>),
    Preview(Arc<[u8]>),
    /// The job has ended, successfully or not.
    Ended,
}

pub struct EngineSocket {
    stream: WebSocketStream<MaybeTlsStream<TcpStream>>,
}

impl Client {
    pub fn new(port: u16) -> reqwest::Result<Self> {
        // A proxy from the environment must not be used for a local address.
        let http = reqwest::Client::builder().no_proxy().timeout(REQUEST_TIMEOUT).build()?;
        Ok(Self { http, address: format!("127.0.0.1:{port}") })
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.address)
    }

    async fn get(&self, path: &str) -> Result<Value> {
        let answer = self.http.get(self.url(path)).send().await?;
        Ok(answer.error_for_status()?.json().await?)
    }

    async fn post(&self, path: &str, body: &Value) -> Result<reqwest::Response> {
        Ok(self.http.post(self.url(path)).json(body).send().await?)
    }

    pub async fn is_ready(&self) -> bool {
        self.get("/system_stats").await.is_ok()
    }

    /// Messages are only sent to the client that submitted the job, so connect first.
    pub async fn connect(&self, client_id: &str) -> Result<EngineSocket> {
        let url = format!("ws://{}/ws?clientId={client_id}", self.address);
        let (mut stream, _) = connect_async(url).await.map_err(Box::new)?;
        // Must be the first message. Previews then carry the id of their job.
        let flags = json!({"type": "feature_flags", "data": {"supports_preview_metadata": true}});
        stream.send(Message::text(flags.to_string())).await.map_err(Box::new)?;
        Ok(EngineSocket { stream })
    }

    /// Returns the engine's id for the job.
    pub async fn submit(&self, client_id: &str, graph: &Map<String, Value>) -> Result<String> {
        let body = json!({"prompt": graph, "client_id": client_id});
        let answer: Value = self.post("/prompt", &body).await?.json().await?;
        match answer["prompt_id"].as_str() {
            Some(id) => Ok(id.to_owned()),
            None => Err(ClientError::Rejected(answer)),
        }
    }

    /// Works for waiting and running jobs. A running node ends at its next checkpoint.
    pub async fn cancel(&self, prompt: &str) -> Result<()> {
        self.post(&format!("/api/jobs/{prompt}/cancel"), &json!({})).await?.error_for_status()?;
        Ok(())
    }

    pub async fn is_active(&self, prompt: &str) -> Result<bool> {
        let queue = self.get("/queue").await?;
        let mut entries = ["queue_running", "queue_pending"]
            .iter()
            .filter_map(|list| queue[list].as_array())
            .flatten();
        Ok(entries.any(|entry| entry[1] == prompt))
    }

    /// The record of an ended job, or None if it was cancelled before it ran.
    pub async fn history(&self, prompt: &str) -> Result<Option<Value>> {
        let mut history = self.get(&format!("/history/{prompt}")).await?;
        Ok(history.get_mut(prompt).map(Value::take))
    }

    /// Asks the engine to unload all models as soon as it is idle.
    pub async fn free(&self) -> Result<()> {
        let body = json!({"unload_models": true, "free_memory": true});
        self.post("/free", &body).await?.error_for_status()?;
        Ok(())
    }

    /// The engine frees memory only while its queue is empty, so a job must not be submitted
    /// right after `free`. It does not report when it is done.
    pub async fn free_and_wait(&self) -> Result<()> {
        self.free().await?;
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            tokio::time::sleep(Duration::from_millis(100)).await;
            let stats = self.get("/system_stats").await?;
            let device = &stats["devices"][0];
            let used = device["torch_vram_total"].as_u64().unwrap_or(0);
            if used < UNLOADED_BYTES || Instant::now() > deadline {
                return Ok(());
            }
        }
    }
}

impl EngineSocket {
    /// The next message about `prompt`, or None if the connection is lost.
    pub async fn next(&mut self, prompt: &str) -> Option<EngineMessage> {
        loop {
            let message = match self.stream.next().await?.ok()? {
                Message::Text(text) => parse_text(&text, prompt),
                Message::Binary(bytes) => parse_preview(&bytes, prompt),
                Message::Close(_) => return None,
                _ => None,
            };
            if message.is_some() {
                return message;
            }
        }
    }
}

fn parse_text(text: &str, prompt: &str) -> Option<EngineMessage> {
    #[derive(Deserialize)]
    struct Envelope {
        r#type: String,
        #[serde(default)]
        data: Value,
    }
    let Envelope { r#type, mut data } = serde_json::from_str(text).ok()?;
    if data["prompt_id"] != prompt {
        return None;
    }
    let nodes = data["nodes"].take();
    match r#type.as_str() {
        "execution_cached" => Some(EngineMessage::Cached(serde_json::from_value(nodes).ok()?)),
        "progress_state" => Some(EngineMessage::Progress(serde_json::from_value(nodes).ok()?)),
        // Sent after the result has been stored, unlike "execution_success".
        "executing" if data["node"].is_null() => Some(EngineMessage::Ended),
        _ => None,
    }
}

/// All numbers are big-endian u32. Type 1 is followed by an image format and the image, type 4 by
/// the length of a JSON object, that object and the image.
fn parse_preview(bytes: &[u8], prompt: &str) -> Option<EngineMessage> {
    let (kind, rest) = split_number(bytes)?;
    let (second, rest) = split_number(rest)?;
    let image = match kind {
        1 => rest,
        4 => {
            let (metadata, image) = rest.split_at_checked(second as usize)?;
            let metadata: Value = serde_json::from_slice(metadata).ok()?;
            if metadata["prompt_id"] != prompt {
                return None;
            }
            image
        }
        _ => return None,
    };
    (!image.is_empty()).then(|| EngineMessage::Preview(image.into()))
}

fn split_number(bytes: &[u8]) -> Option<(u32, &[u8])> {
    let (number, rest) = bytes.split_first_chunk::<4>()?;
    Some((u32::from_be_bytes(*number), rest))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn preview(bytes: &[u8]) -> Option<Vec<u8>> {
        match parse_preview(bytes, "p") {
            Some(EngineMessage::Preview(image)) => Some(image.to_vec()),
            _ => None,
        }
    }

    fn with_metadata(length: usize, metadata: &str) -> Vec<u8> {
        [&4u32.to_be_bytes(), &(length as u32).to_be_bytes(), metadata.as_bytes(), b"image"]
            .concat()
    }

    #[test]
    fn reads_both_preview_formats() {
        assert_eq!(preview(b"\0\0\0\x01\0\0\0\x01image").unwrap(), b"image");
        let own = r#"{"prompt_id":"p"}"#;
        assert_eq!(preview(&with_metadata(own.len(), own)).unwrap(), b"image");
        let foreign = r#"{"prompt_id":"q"}"#;
        assert_eq!(preview(&with_metadata(foreign.len(), foreign)), None);
    }

    #[test]
    fn ignores_damaged_and_unknown_frames() {
        for frame in [&b""[..], b"\0\0", b"\0\0\0\x01\0\0\0\x01", b"\0\0\0\x03\0\0\0\x01text"] {
            assert_eq!(preview(frame), None);
        }
        assert_eq!(preview(&with_metadata(9999, "{}")), None);
        assert_eq!(preview(&with_metadata(usize::MAX, "{}")), None);
    }

    #[test]
    fn a_job_ends_only_with_its_own_empty_node() {
        let ended = |text| matches!(parse_text(text, "p"), Some(EngineMessage::Ended));
        assert!(ended(r#"{"type":"executing","data":{"node":null,"prompt_id":"p"}}"#));
        assert!(!ended(r#"{"type":"executing","data":{"node":null,"prompt_id":"q"}}"#));
        assert!(!ended(r#"{"type":"executing","data":{"node":"a","prompt_id":"p"}}"#));
        assert!(!ended(r#"{"type":"status"}"#));
    }
}
