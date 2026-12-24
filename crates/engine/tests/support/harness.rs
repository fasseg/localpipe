//! A temporary project with the fake engine, and a backend running on it.

use std::path::{Path, PathBuf};
use std::time::Duration;

use lp_core::api::{Command, EngineState, Event, ModelState, Notice, Snapshot, UiLink, link};
use lp_core::{
    Addon, HostInfo, Job, JobId, JobSpec, JobStatus, ParamValue, ProjectPaths, Settings, Store,
};
use lp_engine::Options;
use sha2::{Digest, Sha256};
use tempfile::TempDir;
use tokio::task::JoinHandle;

const PATIENCE: Duration = Duration::from_secs(20);

pub struct Project {
    pub paths: ProjectPaths,
    _folder: TempDir,
}

impl Project {
    /// Has an installed engine, the tools for 3D models and one installed model, "z-image-turbo-int8".
    pub fn new() -> Self {
        Self::with_models(&[])
    }

    /// Adds models to the catalogue: id, then file names and contents.
    pub fn with_models(models: &[(&str, &[(&str, &[u8])])]) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let paths = ProjectPaths::new(folder.path());
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        std::fs::create_dir(paths.workflows()).unwrap();
        for (template, name) in [
            ("text_to_image.json", "text_to_image.json"),
            ("text_to_image.json", "other.json"),
            ("text_to_image_sdxl.json", "text_to_image_sdxl.json"),
            ("image_to_3d_draft.json", "image_to_3d_draft.json"),
            // The same steps under the name of a workflow whose models are straightened.
            ("image_to_3d_draft.json", "image_to_3d_pixal_draft.json"),
            ("text_to_texture.json", "text_to_texture.json"),
            ("texture_to_maps.json", "texture_to_maps.json"),
            ("texture_to_maps_2k.json", "texture_to_maps_2k.json"),
            ("train_lora.json", "train_lora.json"),
            ("describe_pictures.json", "describe_pictures.json"),
        ] {
            let template = source.join("workflows").join(template);
            std::fs::copy(template, paths.workflows().join(name)).unwrap();
        }

        let image_model: (&str, &[(&str, &[u8])]) =
            ("z-image-turbo-int8", &[("image.safetensors", b"image model")]);
        let catalog: String = std::iter::once(&image_model).chain(models).map(entry).collect();
        std::fs::write(paths.catalog_file(), catalog).unwrap();
        std::fs::create_dir_all(paths.models()).unwrap();
        std::fs::write(paths.models().join("image.safetensors"), b"image model").unwrap();

        std::fs::create_dir_all(paths.engine_dir()).unwrap();
        std::fs::create_dir_all(paths.engine_base()).unwrap();
        std::fs::create_dir_all(paths.engine_python().parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_fake-engine"), paths.engine_python())
            .unwrap();
        std::fs::write(paths.engine_marker(), "test").unwrap();
        std::fs::create_dir_all(paths.tools_python().parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_fake-tool"), paths.tools_python()).unwrap();
        std::fs::write(paths.tools_marker(), "test").unwrap();
        Self { paths, _folder: folder }
    }

    pub fn change_settings(&self, change: impl FnOnce(&mut Settings)) {
        let store = Store::open(&self.paths.database_file()).unwrap();
        let mut settings = store.settings().unwrap();
        change(&mut settings);
        store.save_settings(&settings).unwrap();
    }

    /// Writes a file below the models folder.
    pub fn model_file(&self, name: &str, content: &[u8]) -> PathBuf {
        let path = self.paths.models().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, content).unwrap();
        path
    }

    pub fn setup_script(&self, text: &str) {
        std::fs::create_dir_all(self.paths.setup_script().parent().unwrap()).unwrap();
        std::fs::write(self.paths.setup_script(), text).unwrap();
    }

    /// What the fake engine was asked to do, in order and without its start line.
    pub fn requests(&self) -> Vec<String> {
        let log = std::fs::read_to_string(self.paths.engine_base().join("requests.log"));
        let log = log.unwrap_or_default();
        log.lines().filter(|l| !l.starts_with("start ")).map(str::to_owned).collect()
    }

    pub fn engine_pid(&self) -> u32 {
        let text = std::fs::read_to_string(self.paths.runtime().join("engine.pid")).unwrap();
        let record: serde_json::Value = serde_json::from_str(&text).unwrap();
        record["pid"].as_u64().unwrap() as u32
    }
}

fn entry((id, files): &(&str, &[(&str, &[u8])])) -> String {
    let mut text = format!(
        "[[model]]\nid='{id}'\nname='Name of {id}'\nuse='u'\nlicence='l'\ncommercial='yes'\n\
         repo='o/r'\nrevision='abc'\n"
    );
    for (name, content) in *files {
        let hash = sha256(content);
        let size = content.len();
        text += &format!(
            "[[model.file]]\npath='{name}'\ndest='{name}'\nsize={size}\nsha256='{hash}'\n"
        );
    }
    text
}

pub fn sha256(content: &[u8]) -> String {
    Sha256::digest(content).iter().map(|b| format!("{b:02x}")).collect()
}

/// A valid LoRA or checkpoint. `base` is what training tools call the family.
pub fn safetensors(base: &str, tensors: &[&str], size: usize) -> Vec<u8> {
    let mut header = serde_json::json!({"__metadata__": {"ss_base_model_version": base}});
    for name in tensors {
        header[name] =
            serde_json::json!({"dtype": "U8", "shape": [size], "data_offsets": [0, size]});
    }
    let header = header.to_string();
    let data: Vec<u8> = (0..size).map(|i| (i * 31 % 251) as u8).collect();
    [&(header.len() as u64).to_le_bytes(), header.as_bytes(), &data].concat()
}

pub fn fast_options() -> Options {
    Options {
        // Nothing listens here, so a test never reaches the internet by accident.
        hub_url: "http://127.0.0.1:1".into(),
        restart_delay: Duration::from_millis(10),
        download_retry_delay: Duration::from_millis(1),
        ..Options::default()
    }
}

pub struct Backend {
    ui: UiLink,
    task: JoinHandle<()>,
    /// Everything received so far.
    pub seen: Vec<Event>,
}

impl Backend {
    pub fn start(project: &Project) -> Self {
        Self::start_with(project, fast_options())
    }

    pub fn start_with(project: &Project, options: Options) -> Self {
        let (ui, backend) = link();
        let task = tokio::spawn(lp_engine::run_with(project.paths.clone(), backend, options));
        Self { ui, task, seen: vec![] }
    }

    pub async fn ready(project: &Project) -> Self {
        let mut backend = Self::start(project);
        backend.engine(EngineState::Ready).await;
        backend
    }

    pub fn send(&self, command: Command) {
        self.ui.commands.send(command).unwrap();
    }

    /// Waits for the next event for which `pick` returns a value.
    pub async fn wait<T>(&mut self, mut pick: impl FnMut(&Event) -> Option<T>) -> T {
        loop {
            let event = tokio::time::timeout(PATIENCE, self.ui.events.recv()).await;
            let event = match event {
                Ok(Some(event)) => event,
                Ok(None) => panic!("the backend has ended; events: {:#?}", self.seen),
                Err(_) => panic!("nothing more happened; events: {:#?}", self.seen),
            };
            let picked = pick(&event);
            self.seen.push(event);
            if let Some(picked) = picked {
                return picked;
            }
        }
    }

    pub async fn engine(&mut self, wanted: EngineState) {
        self.wait(|e| matches!(e, Event::Engine(state) if *state == wanted).then_some(())).await;
    }

    pub async fn engine_failure(&mut self) -> (String, String) {
        self.wait(|e| match e {
            Event::Engine(EngineState::Failed { message, log_tail }) => {
                Some((message.clone(), log_tail.clone()))
            }
            _ => None,
        })
        .await
    }

    pub async fn model(
        &mut self,
        wanted: &str,
        matches: impl Fn(&ModelState) -> bool,
    ) -> ModelState {
        self.wait(|e| match e {
            Event::Model { id, state } if id == wanted && matches(state) => Some(state.clone()),
            _ => None,
        })
        .await
    }

    pub async fn snapshot(&mut self) -> Snapshot {
        self.wait(|e| if let Event::Snapshot(s) = e { Some((**s).clone()) } else { None }).await
    }

    pub async fn notice(&mut self) -> Notice {
        self.wait(|e| if let Event::Notice(notice) = e { Some(notice.clone()) } else { None }).await
    }

    /// Waits for news about the add-on with this file name.
    pub async fn addon(&mut self, wanted: &str, matches: impl Fn(&Addon) -> bool) -> Addon {
        self.wait(|e| match e {
            Event::Addon(addon) if addon.file == wanted && matches(addon) => Some(addon.clone()),
            _ => None,
        })
        .await
    }

    pub async fn addon_removed(&mut self, wanted: &str) {
        self.wait(|e| {
            matches!(e, Event::AddonRemoved { file, .. } if file == wanted).then_some(())
        })
        .await;
    }

    pub async fn hosts(&mut self) -> Vec<HostInfo> {
        self.wait(|e| if let Event::Hosts(hosts) = e { Some(hosts.clone()) } else { None }).await
    }

    /// Enqueues a text_to_image job and returns its id.
    pub async fn enqueue(&mut self, prompt: &str) -> JobId {
        self.enqueue_spec(spec(prompt)).await
    }

    pub async fn enqueue_spec(&mut self, spec: JobSpec) -> JobId {
        self.send(Command::Enqueue(spec));
        self.wait(|e| match e {
            Event::Job(job) if job.status == JobStatus::Queued => Some(job.id),
            _ => None,
        })
        .await
    }

    pub async fn job(&mut self, id: JobId, status: JobStatus) -> Job {
        self.wait(|e| match e {
            Event::Job(job) if job.id == id && job.status == status => Some(job.clone()),
            _ => None,
        })
        .await
    }

    pub async fn finished(&mut self, id: JobId) -> Job {
        self.wait(|e| match e {
            Event::Job(job) if job.id == id && job.status.is_finished() => Some(job.clone()),
            _ => None,
        })
        .await
    }

    /// Waits until the job has reported progress, so the engine is working on it.
    pub async fn working(&mut self, id: JobId) {
        self.wait(|e| matches!(e, Event::Progress(p) if p.job == id).then_some(())).await;
    }

    /// Shuts down and returns all events, also checking that the channel closes.
    pub async fn shutdown(mut self) -> Vec<Event> {
        self.send(Command::Shutdown);
        tokio::time::timeout(PATIENCE, self.task).await.expect("shutdown ends").unwrap();
        while let Some(event) = self.ui.events.recv().await {
            self.seen.push(event);
        }
        self.seen
    }

    /// Waits for the end after a command that causes it.
    pub async fn ended(self) {
        tokio::time::timeout(PATIENCE, self.task).await.expect("the backend ends").unwrap();
    }

    /// Ends the app the way closing its window without a command would.
    pub async fn drop_link(self) {
        drop(self.ui);
        tokio::time::timeout(PATIENCE, self.task).await.expect("the backend ends").unwrap();
    }
}

pub fn spec(prompt: &str) -> JobSpec {
    JobSpec {
        workflow: "text_to_image".into(),
        title: prompt.into(),
        params: [("prompt".to_owned(), ParamValue::Text(prompt.into()))].into(),
        loras: vec![],
        low_memory: false,
        written_prompt: None,
        preset: None,
        agent: None,
        training: None,
    }
}

pub fn is_running(pid: u32) -> bool {
    PathBuf::from(format!("/proc/{pid}")).exists()
}
