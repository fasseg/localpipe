//! Drives the backend on the real engine and prints every event with the peak VRAM.
//!
//! `cargo run -p lp-engine --example gpu_check -- PROJECT_ROOT [MODE]`
//!
//! Use a copy of the project folder whose library is temporary. Modes:
//! - `run` (default) finishes one job and cancels a second one.
//! - `kill` prints its process id during a job and waits for a SIGKILL.
//! - `crash` kills the engine during a job and expects a restart and a working next job.
//! - `download ID` pauses and resumes a real download. Needs an empty models folder, no engine.
//! - `model IMAGE` makes a 3D model, which takes over four minutes.
//! - `prepare GLB FOLDER` makes a 3D model ready for games and exports it for every game engine
//!   into the folder. Uses the tools only, not the graphics card.
//! - `material FOLDER [2k]` makes a texture and its maps, at twice the size with `2k`, finishes the
//!   material, builds all pieces from it and exports both for every game engine into the folder.
//! - `training FOLDER TRIGGER [STEPS]` makes a LoRA for a character from the PNG pictures in the folder:
//!   descriptions, a run with a pause, test pictures, and a picture with the LoRA that was kept.
//!   Without the steps it only makes the descriptions and a picture.
//! - `character NAME PROMPT` makes a character from words and gets it ready for games.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use lp_core::api::{Command, EngineState, Event, Export, ModelState, UiLink, link};
use lp_core::material::{self, Piece};
use lp_core::movement::USUAL;
use lp_core::training::TrainingPicture;
use lp_core::{
    ExportProfile, Job, JobId, JobSpec, JobStatus, LoraUse, ParamValue, Preset, ProjectPaths,
    Settings, Store, Training, asset,
};

#[tokio::main]
async fn main() {
    let mut args = std::env::args().skip(1);
    let root = args.next().expect("the project folder is the first argument");
    let mode = args.next().unwrap_or_else(|| "run".into());
    let paths = ProjectPaths::new(&root);
    if mode == "prepare" || mode == "download" {
        let settings = Settings { start_engine_on_launch: false, ..Settings::default() };
        let store = Store::open(&paths.database_file()).expect("the library is writable");
        store.save_settings(&settings).expect("the settings can be saved");
    }
    let (ui, backend) = link();
    let engine_record = Path::new(&root).join("runtime/engine.pid");
    let backend = tokio::spawn(lp_engine::run(paths.clone(), backend));
    let mut check = Check { ui, start: Instant::now(), peak: PeakVram::watch() };

    if mode == "download" {
        check.download(args.next().expect("the model id is the third argument")).await;
        return check.shut_down(backend).await;
    }
    if mode == "prepare" {
        let model = args.next().expect("the model is the third argument");
        let folder = args.next().expect("the export folder is the fourth argument");
        check.prepare(&paths, model.as_ref(), folder.as_ref()).await;
        return check.shut_down(backend).await;
    }
    // The engine starts with the first job that needs it.
    if mode == "material" {
        let folder = args.next().expect("the export folder is the third argument");
        let large = args.next().is_some_and(|size| size == "2k");
        check.material(folder.as_ref(), large).await;
        return check.shut_down(backend).await;
    }
    if mode == "training" {
        let folder = args.next().expect("the folder with pictures is the third argument");
        let trigger = args.next().expect("the trigger word is the fourth argument");
        let steps = args.next().map(|steps| steps.parse().expect("the steps are a number"));
        check.training(&paths, folder.as_ref(), trigger, steps).await;
        return check.shut_down(backend).await;
    }
    if mode == "character" {
        let name = args.next().expect("the name is the third argument");
        let prompt = args.next().expect("the description is the fourth argument");
        check.character(&paths, &name, &prompt).await;
        return check.shut_down(backend).await;
    }
    check.until(|e| matches!(e, Event::Engine(EngineState::Ready))).await;
    if mode == "crash" {
        check.enqueue(1);
        check.until(|e| matches!(e, Event::Progress(p) if p.step.is_some())).await;
        let record = std::fs::read_to_string(engine_record).expect("the engine is recorded");
        let record: serde_json::Value = serde_json::from_str(&record).expect("valid record");
        let pid = record["pid"].as_i64().expect("a process id") as libc::pid_t;
        // SAFETY: plain system call. The backend started this process.
        unsafe { libc::kill(pid, libc::SIGKILL) };
        let failed = |e: &Event| finished(e).is_some_and(|j| j.status == JobStatus::Failed);
        check.until(failed).await;
        check.until(|e| matches!(e, Event::Engine(EngineState::Ready))).await;
        check.enqueue(2);
        let done = |e: &Event| finished(e).is_some_and(|j| j.status == JobStatus::Succeeded);
        check.until(done).await;
        return check.shut_down(backend).await;
    }
    if mode == "model" {
        let image = args.next().expect("the image is the third argument");
        check.peak.reset();
        check.send(Command::Enqueue(JobSpec {
            workflow: "image_to_3d".into(),
            title: "Model".into(),
            params: [("image".to_owned(), ParamValue::Text(image))].into(),
            loras: vec![],
            low_memory: false,
            written_prompt: None,
            preset: None,
            agent: None,
            training: None,
        }));
        check.until(|e| finished(e).is_some()).await;
        println!("peak VRAM of the 3D job: {:.2} GB", check.peak.gigabytes());
        return check.shut_down(backend).await;
    }
    if mode == "kill" {
        check.enqueue(1);
        check.until(|e| matches!(e, Event::Progress(p) if p.step.is_some())).await;
        println!("KILL ME {}", std::process::id());
        check.until(|_| false).await;
    }

    check.peak.reset();
    check.enqueue(1);
    check.until(|e| finished(e).is_some()).await;
    println!("peak VRAM of the first job: {:.2} GB", check.peak.gigabytes());

    check.enqueue(2);
    let mut id = 0;
    check
        .until(|e| match e {
            Event::Progress(p) if p.step.is_some_and(|(step, _)| step >= 3) => {
                id = p.job;
                true
            }
            _ => false,
        })
        .await;
    println!("cancelling job {id}");
    let cancelled = Instant::now();
    check.send(Command::Cancel(id));
    check.until(|e| finished(e).is_some_and(|job| job.status == JobStatus::Cancelled)).await;
    println!("cancelled after {:?}", cancelled.elapsed());

    // Runs only once the engine is free again, and frees its models first.
    let mut spec = landscape(3);
    spec.low_memory = true;
    check.peak.reset();
    check.send(Command::Enqueue(spec));
    check.until(|e| finished(e).is_some()).await;
    println!("peak VRAM of the low memory job: {:.2} GB", check.peak.gigabytes());

    check.send(Command::FreeVram);
    tokio::time::sleep(Duration::from_secs(3)).await;
    check.peak.reset();
    tokio::time::sleep(Duration::from_secs(1)).await;
    println!("VRAM after freeing: {:.2} GB", check.peak.gigabytes());

    check.shut_down(backend).await;
}

fn landscape(seed: i64) -> JobSpec {
    let prompt = "Wide photograph of a misty pine valley, overcast morning light";
    JobSpec {
        workflow: "text_to_image".into(),
        title: "Valley".into(),
        params: [
            ("prompt".to_owned(), ParamValue::Text(prompt.into())),
            ("seed".to_owned(), ParamValue::Int(seed)),
        ]
        .into(),
        loras: vec![],
        low_memory: false,
        written_prompt: None,
        preset: None,
        agent: None,
        training: None,
    }
}

fn preparation(name: &str) -> JobSpec {
    let text = |value: &str| ParamValue::Text(value.into());
    let params = [
        ("model", text(&format!("models/{name}.glb"))),
        ("name", text(name)),
        ("size", ParamValue::Float(0.6)),
        ("size_axis", text("height")),
        ("turn", ParamValue::Int(0)),
        ("pivot", text("bottom")),
        ("triangles", ParamValue::Int(20_000)),
        ("levels", ParamValue::Int(4)),
        ("collision", text("pieces")),
        ("pieces", ParamValue::Int(8)),
    ];
    JobSpec {
        workflow: asset::PREPARE.into(),
        title: name.into(),
        params: params.map(|(name, value)| (name.to_owned(), value)).into(),
        ..landscape(0)
    }
}

fn job(workflow: &str, title: &str, params: Vec<(&str, ParamValue)>) -> JobSpec {
    JobSpec {
        workflow: workflow.into(),
        title: title.into(),
        params: params.into_iter().map(|(name, value)| (name.to_owned(), value)).collect(),
        ..landscape(0)
    }
}

fn text(value: impl Into<String>) -> ParamValue {
    ParamValue::Text(value.into())
}

/// The file of a job for one of its outputs, as the parameter of the next job.
fn output(job: &Job, name: &str) -> ParamValue {
    let file = material::output(job, name).expect("the job has this output");
    text(file.to_string_lossy())
}

fn finished(event: &Event) -> Option<&Job> {
    match event {
        Event::Job(job) if job.status.is_finished() => Some(job),
        _ => None,
    }
}

struct Check {
    ui: UiLink,
    start: Instant,
    peak: PeakVram,
}

impl Check {
    fn send(&self, command: Command) {
        self.ui.commands.send(command).expect("the backend is running");
    }

    async fn download(&mut self, id: String) {
        self.send(Command::DownloadModel(id.clone()));
        let started = |e: &Event| matches!(e, Event::Model { state: ModelState::Downloading { done, .. }, .. } if *done > 40_000_000);
        self.until(started).await;
        self.send(Command::PauseDownload(id.clone()));
        let paused = |e: &Event| matches!(e, Event::Model { state: ModelState::Paused { done, .. }, .. } if *done > 40_000_000);
        self.until(paused).await;
        self.send(Command::DownloadModel(id));
        self.until(|e| matches!(e, Event::Model { state: ModelState::Installed, .. })).await;
    }

    async fn prepare(&mut self, paths: &ProjectPaths, model: &Path, folder: &Path) {
        let name = asset::file_name(&model.file_stem().unwrap_or_default().to_string_lossy());
        let copy = paths.library().join(format!("models/{name}.glb"));
        std::fs::create_dir_all(copy.parent().expect("it has a folder")).expect("it is writable");
        std::fs::copy(model, copy).expect("the model can be copied");
        let job = self.make(preparation(&name)).await;
        self.export(job.id, folder).await;
    }

    async fn character(&mut self, paths: &ProjectPaths, name: &str, prompt: &str) {
        let presets = Preset::load_all(&paths.presets_file()).expect("the presets can be read");
        let preset = presets.iter().find(|preset| preset.id == "character-sheet");
        let prompt =
            preset.expect("there is one for characters").template.replace("{prompt}", prompt);
        let params = vec![("prompt", text(prompt)), ("seed", ParamValue::Int(1))];
        let first = |job: &Job| text(job.outputs[0].to_string_lossy());
        let picture = self.make(job("text_to_image", name, params)).await;
        let cut_out = self.make(job("cut_out", name, vec![("image", first(&picture))])).await;
        let model = self.make(job("image_to_3d", name, vec![("image", first(&cut_out))])).await;
        let params = vec![
            ("model", first(&model)),
            ("name", text(name)),
            ("size", ParamValue::Float(1.8)),
            ("size_axis", text("height")),
            ("turn", ParamValue::Int(0)),
            ("pivot", text("bottom")),
            ("triangles", ParamValue::Int(30_000)),
            ("levels", ParamValue::Int(3)),
            ("collision", text("none")),
        ];
        let ready = self.make(job(asset::PREPARE, name, params)).await;
        for (job, ending) in [(&picture, "png"), (&ready, "glb")] {
            let copy = paths.root().join(format!("{name}.{ending}"));
            std::fs::copy(paths.library().join(&job.outputs[0]), copy).expect("it can be copied");
        }
    }

    async fn training(
        &mut self,
        paths: &ProjectPaths,
        folder: &Path,
        trigger: String,
        steps: Option<u32>,
    ) {
        let mut files: Vec<PathBuf> = std::fs::read_dir(folder)
            .expect("the pictures can be read")
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|extension| extension == "png"))
            .collect();
        files.sort();
        std::fs::create_dir_all(paths.inputs()).expect("the library is writable");
        let mut training = Training { trigger, ..Training::new("Check".into()) };
        training.settings.steps = steps.unwrap_or(training.settings.steps);
        for (index, file) in files.iter().enumerate() {
            let copy = paths.inputs().join(format!("{index}.png"));
            std::fs::copy(file, copy).expect("the picture can be copied");
            training.pictures.push(TrainingPicture {
                file: format!("inputs/{index}.png"),
                text: String::new(),
                size: (1024, 1024),
            });
        }
        self.send(Command::SaveTraining(training));
        let training = self.changed().await;
        self.make(training.describe(false).expect("there are pictures")).await;
        let training = self.changed().await;
        for picture in &training.pictures {
            println!("{}: {}", picture.file, training.full_text(picture));
        }
        let Some(steps) = steps else {
            self.make(landscape(1)).await;
            return;
        };

        self.peak.reset();
        self.send(Command::Enqueue(training.train().expect("it is ready")));
        let mut run = 0;
        let half = |e: &Event| match e {
            Event::Progress(p) if p.step.is_some_and(|(step, of)| of == steps && step > of / 2) => {
                run = p.job;
                true
            }
            _ => false,
        };
        self.until(half).await;
        let pause = Instant::now();
        self.send(Command::Cancel(run));
        let paused = self.changed().await;
        println!("paused after {:.1?} with {:?}", pause.elapsed(), paused.stages);
        self.make(landscape(1)).await;
        self.send(Command::Retry { job: run, low_memory: false });
        let training = self.changed().await;
        println!("finished with {:?}, peak VRAM {:.2} GB", training.stages, self.peak.gigabytes());
        let mut tests: Vec<Job> = vec![];
        let count = training.tests(run).len();
        self.until(|e| {
            tests.extend(finished(e).filter(|job| job.id != run).cloned());
            tests.len() == count
        })
        .await;
        for job in &tests {
            let lora = job.spec.loras.first().map_or("without", |lora| &lora.file);
            println!("{lora}: {:?} {:?}", job.spec.params["prompt"], job.outputs);
        }

        let stage = *training.stages.last().expect("there is a stage");
        let preview = Some(tests[0].outputs[0].clone());
        self.send(Command::KeepStage { training: training.id, stage, preview });
        let kept = self.changed().await.kept;
        let mut spec = landscape(7);
        let prompt = format!("{} riding a bicycle through a city", training.trigger);
        spec.params.insert("prompt".into(), text(prompt));
        spec.loras = vec![LoraUse { file: kept[0].file.clone(), strength: 1.0 }];
        self.make(spec).await;
    }

    async fn changed(&mut self) -> Training {
        let mut changed = None;
        self.until(|e| {
            if let Event::Training(training) = e {
                changed = Some(training.clone());
            }
            changed.is_some()
        })
        .await;
        changed.expect("it was just set")
    }

    async fn material(&mut self, folder: &Path, large: bool) {
        // The backend runs elsewhere, so it needs an absolute path.
        std::fs::create_dir_all(folder).expect("the export folder can be made");
        let folder: PathBuf = folder.canonicalize().expect("it exists");
        let tiles = || [("tile_x", ParamValue::Bool(true)), ("tile_y", ParamValue::Bool(true))];
        let prompt = "Old red brick wall with worn mortar";
        let mut params = vec![("prompt", text(prompt)), ("seed", ParamValue::Int(1))];
        params.extend(tiles());
        let texture = self.make(job(material::TEXTURES[0], "Brick", params)).await;

        let mut params = vec![("image", output(&texture, "texture"))];
        params.extend(tiles());
        if large {
            params.extend([("prompt", text(prompt)), ("seed", ParamValue::Int(1))]);
        }
        let maps = self.make(job(material::MAPS[usize::from(large)], "Brick", params)).await;

        let names = [
            material::BASE_COLOR,
            material::NORMAL,
            material::HEIGHT,
            material::ROUGHNESS,
            material::OCCLUSION,
        ];
        let mut params: Vec<(&str, ParamValue)> =
            names.iter().map(|name| (*name, output(&maps, name))).collect();
        params.extend([
            ("name", text("brick")),
            ("size", ParamValue::Float(2.0)),
            ("relief", ParamValue::Float(1.0)),
            ("gloss", ParamValue::Float(0.0)),
            ("metal", text("none")),
        ]);
        let brick = self.make(job(material::FINISH, "Brick", params)).await;

        let pieces: Vec<&str> = Piece::ALL.iter().map(|piece| piece.id()).collect();
        let params = vec![
            ("name", text("house")),
            ("grid", ParamValue::Float(2.0)),
            ("height", ParamValue::Float(3.0)),
            ("thickness", ParamValue::Float(0.2)),
            ("pivot", text("corner")),
            ("pieces", text(pieces.join(","))),
            ("wall_base_color", output(&brick, material::BASE_COLOR)),
            ("wall_normal", output(&brick, material::NORMAL)),
            ("wall_orm", output(&brick, material::ORM)),
            ("wall_size", ParamValue::Float(2.0)),
        ];
        let house = self.make(job(material::PIECES, "House", params)).await;
        self.export(brick.id, &folder).await;
        self.export(house.id, &folder).await;
    }

    /// Runs a job that has to succeed.
    async fn make(&mut self, spec: JobSpec) -> Job {
        let workflow = spec.workflow.clone();
        self.peak.reset();
        let start = Instant::now();
        self.send(Command::Enqueue(spec));
        let mut done = None;
        self.until(|e| {
            done = finished(e).cloned();
            done.is_some()
        })
        .await;
        let (time, peak) = (start.elapsed(), self.peak.gigabytes());
        println!("{workflow}: {time:.1?}, peak VRAM {peak:.2} GB");
        done.filter(|job| job.status == JobStatus::Succeeded).expect("the job succeeds")
    }

    async fn export(&mut self, job: JobId, folder: &Path) {
        for profile in ExportProfile::ALL {
            let folder = folder.to_owned();
            let movements = USUAL.map(Into::into).into();
            self.send(Command::Export { job, profile, folder, movements, replace: true });
            let mut succeeded = false;
            self.until(|e| match e {
                Event::Exported { result, .. } => {
                    succeeded = matches!(result, Export::Done { .. });
                    true
                }
                _ => false,
            })
            .await;
            assert!(succeeded, "the export for {} succeeds", profile.name());
        }
    }

    fn enqueue(&self, seed: i64) {
        self.send(Command::Enqueue(landscape(seed)));
    }

    async fn until(&mut self, mut stop: impl FnMut(&Event) -> bool) {
        while let Some(event) = self.ui.events.recv().await {
            self.print(&event);
            if stop(&event) {
                return;
            }
        }
        panic!("the backend ended early");
    }

    async fn shut_down(mut self, backend: tokio::task::JoinHandle<()>) {
        self.send(Command::Shutdown);
        while let Some(event) = self.ui.events.recv().await {
            self.print(&event);
        }
        backend.await.expect("the backend ends normally");
        println!("the backend has ended");
    }

    fn print(&self, event: &Event) {
        let text = match event {
            Event::Snapshot(s) => {
                let jobs: Vec<_> = s.jobs.iter().map(|job| (job.id, job.status)).collect();
                format!("Snapshot: engine {:?}, jobs {jobs:?}, models {:?}", s.engine, s.models)
            }
            Event::Preview { job, image } => format!("Preview of job {job}, {} bytes", image.len()),
            Event::Job(j) => format!("Job {} {:?} {:?} {:?}", j.id, j.status, j.outputs, j.error),
            other => format!("{other:?}"),
        };
        println!("{:7.2} {text}", self.start.elapsed().as_secs_f32());
    }
}

/// Samples more often than the backend does, because decoding takes less than a second.
struct PeakVram(Arc<AtomicU64>);

impl PeakVram {
    fn watch() -> Self {
        let read = |path: &Path| std::fs::read_to_string(path).ok()?.trim().parse::<u64>().ok();
        let card = std::fs::read_dir("/sys/class/drm")
            .expect("sysfs is available")
            .flatten()
            .map(|entry| entry.path().join("device"))
            .max_by_key(|device| read(&device.join("mem_info_vram_total")))
            .expect("there is a graphics card");
        let peak = Arc::new(AtomicU64::new(0));
        let thread_peak = peak.clone();
        std::thread::spawn(move || {
            loop {
                let used = read(&card.join("mem_info_vram_used")).unwrap_or(0);
                thread_peak.fetch_max(used, Ordering::Relaxed);
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        Self(peak)
    }

    fn reset(&self) {
        self.0.store(0, Ordering::Relaxed);
    }

    fn gigabytes(&self) -> f64 {
        self.0.load(Ordering::Relaxed) as f64 / 1e9
    }
}
