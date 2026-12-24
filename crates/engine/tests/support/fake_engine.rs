//! Speaks ComfyUI's protocol without a GPU. The prompt text decides what happens to a job:
//! "slow" runs until cancelled, "stubborn" succeeds although it was cancelled, "crash" ends the
//! process, "oom" and "error" fail, "unused A B" reports two unused LoRA keys, and everything else
//! succeeds. "patient" succeeds as soon as the file `go-on` is in the base folder.
//! "no height" succeeds without the output of that name. The file `crash-on-start` in the
//! base folder makes the start fail.
//! 3D models always succeed.
//! The nodes for trainings read their behaviour from the text of the first picture. A training writes
//! its stages; with "slow" it stops after the first one until it is continued, and with "crash" it
//! ends the process there. Descriptions are "text of" and the file; "slow" only writes the first.
//! Every request that changes something is appended to `requests.log` in the base folder.

mod http;

use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, watch};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{
    Request as HandshakeRequest, Response as HandshakeResponse,
};

use http::{Request, write_head};

const STEPS: u32 = 8;

struct Engine {
    base: PathBuf,
    /// The newest connection and the id of its client.
    socket: Mutex<Option<(String, mpsc::UnboundedSender<Message>)>>,
    running: Mutex<Option<(String, watch::Sender<bool>)>>,
    history: Mutex<HashMap<String, Value>>,
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let value = |name: &str| {
        let position = args.iter().position(|a| a == name).expect("argument is present");
        args[position + 1].clone()
    };
    let base = PathBuf::from(value("--base-directory"));
    eprintln!("\u{1b}[32mfake engine\u{1b}[0m starting");
    if base.join("crash-on-start").exists() {
        eprintln!("cannot start");
        std::process::exit(3);
    }
    let listener = TcpListener::bind(format!("127.0.0.1:{}", value("--port"))).await.unwrap();
    let engine = Arc::new(Engine {
        base,
        socket: Mutex::default(),
        running: Mutex::default(),
        history: Mutex::default(),
    });
    engine.log(&format!("start {}", args[2..].join(" ")));
    loop {
        let (stream, _) = listener.accept().await.unwrap();
        tokio::spawn(engine.clone().serve(stream));
    }
}

impl Engine {
    fn log(&self, line: &str) {
        let path = self.base.join("requests.log");
        let mut file = std::fs::OpenOptions::new().create(true).append(true).open(path).unwrap();
        writeln!(file, "{line}").unwrap();
    }

    async fn serve(self: Arc<Self>, mut stream: TcpStream) {
        let mut start = [0; 7];
        while stream.peek(&mut start).await.unwrap_or(7) < 7 {
            tokio::task::yield_now().await;
        }
        if &start == b"GET /ws" {
            return self.serve_socket(stream).await;
        }
        let Some(request) = Request::read(&mut stream).await else { return };
        let body: Value = serde_json::from_slice(&request.body).unwrap_or_default();
        let path = request.path.as_str();
        let (status, answer) = match (request.method.as_str(), path) {
            ("GET", "/system_stats") => (200, json!({"devices": [{"torch_vram_total": 0}]})),
            ("GET", "/queue") => {
                let running = self.running.lock().unwrap();
                let running: Vec<Value> = running.iter().map(|(id, _)| json!([0, id])).collect();
                (200, json!({"queue_running": running, "queue_pending": []}))
            }
            ("POST", "/free") => {
                self.log("free");
                (200, Value::Null)
            }
            ("POST", "/prompt") => self.submit(&body),
            ("POST", _) if path.ends_with("/cancel") => {
                self.log("cancel");
                if let Some((_, cancel)) = &*self.running.lock().unwrap() {
                    cancel.send_replace(true);
                }
                (200, json!({"cancelled": true}))
            }
            ("GET", _) if path.starts_with("/history/") => {
                let id = path.trim_start_matches("/history/");
                let record = self.history.lock().unwrap().get(id).cloned();
                (200, record.map_or(json!({}), |record| json!({ id: record })))
            }
            _ => (404, Value::Null),
        };
        let answer = answer.to_string();
        write_head(&mut stream, status, answer.len(), "Content-Type: application/json\r\n").await;
        let _ = stream.write_all(answer.as_bytes()).await;
    }

    async fn serve_socket(&self, stream: TcpStream) {
        let mut client = String::new();
        let read_client = |request: &HandshakeRequest, response: HandshakeResponse| {
            let query = request.uri().query().unwrap_or_default();
            client = query.trim_start_matches("clientId=").to_owned();
            Ok(response)
        };
        let mut socket = tokio_tungstenite::accept_hdr_async(stream, read_client).await.unwrap();
        // The real engine sends previews with metadata only after this message.
        let first = socket.next().await.unwrap().unwrap().into_text().unwrap();
        assert!(first.contains("supports_preview_metadata"));
        let (sender, mut messages) = mpsc::unbounded_channel();
        *self.socket.lock().unwrap() = Some((client, sender));
        while let Some(message) = messages.recv().await {
            if socket.send(message).await.is_err() {
                return;
            }
        }
    }

    fn submit(self: &Arc<Self>, body: &Value) -> (u16, Value) {
        let graph = body["prompt"].clone();
        let text = match training_node(&graph) {
            Some((_, _, inputs)) => pictures(inputs)[0]["text"].as_str().unwrap().to_owned(),
            None => graph["text"]["inputs"]["text"].as_str().unwrap_or_default().to_owned(),
        };
        let decode = graph["decode"]["class_type"].as_str().unwrap_or_default();
        self.log(&format!("prompt {text} {decode}"));
        if let Some(image) = graph["load"]["inputs"]["image"].as_str() {
            let content = std::fs::read_to_string(self.base.join("input").join(image)).unwrap();
            self.log(&format!("load {image} {content}"));
        }
        if text == "rejected" {
            return (400, json!({"error": {"type": "prompt_no_outputs"}, "node_errors": {}}));
        }
        let mut history = self.history.lock().unwrap();
        let id = format!("prompt-{}", history.len());
        history.insert(id.clone(), json!({"status": {}}));
        let (cancel, cancelled) = watch::channel(false);
        *self.running.lock().unwrap() = Some((id.clone(), cancel));
        let client = body["client_id"].as_str().unwrap().to_owned();
        let engine = self.clone();
        let execution = self.clone().execute(id.clone(), text, graph, cancelled);
        tokio::spawn(async move {
            engine.listening(&client).await;
            execution.await;
        });
        (200, json!({"prompt_id": id, "number": 0, "node_errors": {}}))
    }

    /// The client may submit a job before we have noticed that its socket is complete. The messages
    /// about the job would be lost then.
    async fn listening(&self, client: &str) {
        let is_ready = || self.socket.lock().unwrap().as_ref().is_some_and(|(id, _)| id == client);
        while !is_ready() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    }

    fn send(&self, kind: &str, data: Value) {
        let text = json!({"type": kind, "data": data}).to_string();
        self.send_message(Message::text(text));
    }

    fn send_message(&self, message: Message) {
        if let Some((_, socket)) = &*self.socket.lock().unwrap() {
            let _ = socket.send(message);
        }
    }

    fn send_step(&self, id: &str, node: &str, state: &str, value: u32, max: u32) {
        let nodes = json!({node: {"state": state, "value": f64::from(value), "max": max}});
        self.send("progress_state", json!({"prompt_id": id, "nodes": nodes}));
    }

    async fn execute(
        self: Arc<Self>,
        id: String,
        text: String,
        graph: Value,
        mut cancelled: watch::Receiver<bool>,
    ) {
        self.send("execution_start", json!({"prompt_id": id}));
        self.send("execution_cached", json!({"prompt_id": id, "nodes": ["vae"]}));
        let (working, text) = match training_node(&graph) {
            Some((node, kind, inputs)) => (node.clone(), work_on_training(kind, inputs, &text)),
            None => ("sample".to_owned(), text),
        };
        self.send_step(&id, &working, "running", 0, 1);
        for step in 1..=STEPS {
            self.send_step(&id, &working, "running", step, STEPS);
            let metadata = json!({"prompt_id": id, "image_type": "image/jpeg"}).to_string();
            let image = format!("preview {step}");
            let length = (metadata.len() as u32).to_be_bytes();
            let frame = [&4u32.to_be_bytes(), &length, metadata.as_bytes(), image.as_bytes()];
            self.send_message(Message::binary(frame.concat()));
        }
        if text == "stubborn" {
            let _ = cancelled.wait_for(|cancelled| *cancelled).await;
        }
        while text == "patient" && !self.base.join("go-on").exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let (status, outputs) = match text.as_str() {
            "slow" => {
                let _ = cancelled.wait_for(|cancelled| *cancelled).await;
                (failed("execution_interrupted", "", ""), json!({}))
            }
            "crash" => {
                eprintln!("about to crash");
                // Lets the messages above reach the app.
                tokio::time::sleep(Duration::from_millis(50)).await;
                std::process::exit(134);
            }
            "oom" => {
                let message = "HIP out of memory. Tried to allocate 2.00 GiB.";
                (failed("execution_error", "torch.OutOfMemoryError", message), json!({}))
            }
            "error" => (failed("execution_error", "ValueError", "bad value"), json!({})),
            _ => {
                if let Some(keys) = text.strip_prefix("unused ") {
                    for key in keys.split(' ') {
                        eprintln!("\u{1b}[33m[WARNING]\u{1b}[0m lora key not loaded: {key}");
                    }
                    // The real engine writes this long before the job ends.
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                self.send_step(&id, &working, "finished", STEPS, STEPS);
                let mut outputs = json!({});
                // Output nodes are called "save", or "save_" and what they save.
                for node in graph.as_object().into_iter().flat_map(|nodes| nodes.keys()) {
                    let content = match node.as_str() {
                        "save" => "image",
                        other => match other.strip_prefix("save_") {
                            Some(content) => content,
                            None => continue,
                        },
                    };
                    if text.strip_prefix("no ") == Some(content) {
                        continue;
                    }
                    let node = node.as_str();
                    let prefix = &graph[node]["inputs"]["filename_prefix"];
                    let Some(prefix) = prefix.as_str() else { continue };
                    let (folder, name) = prefix.rsplit_once('/').unwrap();
                    let is_model = graph[node]["class_type"] == "SaveGLB";
                    let extension = if is_model { "glb" } else { "png" };
                    let file = format!("{name}_00001_.{extension}");
                    let target = self.base.join("output").join(folder);
                    std::fs::create_dir_all(&target).unwrap();
                    std::fs::write(target.join(&file), format!("{content} of {text}")).unwrap();
                    let image = json!({"filename": file, "subfolder": folder, "type": "output"});
                    outputs[node] = json!({ if is_model { "3d" } else { "images" }: [image] });
                }
                // Not one of the template's outputs.
                outputs["other"] = outputs["save"].clone();
                let status = json!({"status_str": "success", "completed": true, "messages": []});
                (status, outputs)
            }
        };
        let record = json!({"status": status, "outputs": outputs});
        self.history.lock().unwrap().insert(id.clone(), record);
        *self.running.lock().unwrap() = None;
        self.send("executing", json!({"node": null, "prompt_id": id}));
    }
}

/// The id, the class and the inputs of the node for trainings, if the graph has one.
fn training_node(graph: &Value) -> Option<(&String, &str, &Value)> {
    let mut nodes = graph.as_object()?.iter();
    nodes.find_map(|(id, node)| {
        let kind = node["class_type"].as_str()?.strip_prefix("Localpipe")?;
        Some((id, kind, &node["inputs"]))
    })
}

fn pictures(inputs: &Value) -> Vec<Value> {
    serde_json::from_str(inputs["pictures"].as_str().unwrap()).unwrap()
}

/// Writes what the real nodes write, and returns what should happen to the job.
fn work_on_training(kind: &str, inputs: &Value, text: &str) -> String {
    let path = |name: &str| PathBuf::from(inputs[name].as_str().unwrap());
    let (library, folder) = (path("library"), path("folder"));
    let pictures = pictures(inputs);
    assert!(pictures.iter().all(|entry| library.join(entry["file"].as_str().unwrap()).is_file()));
    let state = folder.join("state.pt");
    let goes_on = state.exists();
    let behaviour = ["slow", "crash", "oom"].into_iter().find(|word| text.contains(word));
    let behaviour = behaviour.filter(|_| !goes_on);
    if kind == "DescribePictures" {
        let count = if behaviour.is_some() { 1 } else { pictures.len() };
        let texts = pictures.iter().take(count).map(|entry| {
            let file = &entry["file"];
            json!({"file": file, "text": format!("text of {}", file.as_str().unwrap())})
        });
        let texts = Value::from_iter(texts).to_string();
        std::fs::write(folder.join("texts.json"), texts).unwrap();
    } else {
        let number = |name: &str| inputs[name].as_u64().unwrap() as usize;
        let tensor = json!({"dtype": "U8", "shape": [1], "data_offsets": [0, 1]});
        let metadata = json!({"modelspec.architecture": "Z-Image"});
        let header = json!({"__metadata__": metadata, "a.lora_up.weight": tensor}).to_string();
        let count = if behaviour.is_some() { 1 } else { usize::MAX };
        for step in
            (number("save_every")..=number("steps")).step_by(number("save_every")).take(count)
        {
            // Every stage has another content, like real ones.
            let content = [step as u8];
            let lora = [&(header.len() as u64).to_le_bytes(), header.as_bytes(), &content].concat();
            std::fs::write(folder.join(format!("step_{step:05}.safetensors")), lora).unwrap();
        }
        std::fs::write(&state, "state").unwrap();
        if behaviour.is_none() {
            std::fs::remove_file(state).unwrap();
        }
    }
    behaviour.unwrap_or("done").to_owned()
}

fn failed(event: &str, exception: &str, message: &str) -> Value {
    let details = json!({"node_id": "sample", "node_type": "KSampler", "traceback": ["line 1\n"],
        "exception_type": exception, "exception_message": message});
    json!({"status_str": "error", "completed": false, "messages": [[event, details]]})
}
