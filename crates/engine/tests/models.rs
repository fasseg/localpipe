//! 3D models: jobs for the tools next to those for the engine, and exports, against the fake tool.

#[path = "support/harness.rs"]
#[allow(dead_code)]
mod harness;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use harness::{Backend, Project, fast_options, is_running, spec};
use lp_core::api::{Command, EngineState, Event, Export, Progress, SetupState};
use lp_core::rig::{self, Joint, Joints};
use lp_core::{
    ErrorKind, ExportProfile, JobError, JobId, JobSpec, JobStatus, ParamValue, Settings, Store,
    asset,
};
use lp_engine::Options;
use serde_json::Value;

const SOURCE: &str = "models/chest.glb";

/// The engine does not start by itself, so a test notices if a job for the tools starts it.
fn project() -> Project {
    let project = Project::with_models(&[("trellis2-int8", &[("3d.safetensors", b"3d")])]);
    project.model_file("3d.safetensors", b"3d");
    project.change_settings(|settings| settings.start_engine_on_launch = false);
    let model = project.paths.library().join(SOURCE);
    std::fs::create_dir_all(model.parent().unwrap()).unwrap();
    std::fs::write(model, "a chest").unwrap();
    project
}

fn prepare(name: &str) -> JobSpec {
    let text = |value: &str| ParamValue::Text(value.into());
    let params = [
        ("model", text(SOURCE)),
        ("name", text(name)),
        ("size", ParamValue::Float(0.35)),
        ("size_axis", text("height")),
        ("turn", ParamValue::Int(90)),
        ("pivot", text("bottom")),
        ("triangles", ParamValue::Int(20_000)),
        ("levels", ParamValue::Int(4)),
        ("collision", text("pieces")),
        ("pieces", ParamValue::Int(6)),
    ];
    JobSpec {
        workflow: asset::PREPARE.into(),
        params: params.map(|(name, value)| (name.to_owned(), value)).into(),
        ..spec(name)
    }
}

async fn progress(backend: &mut Backend, id: JobId) -> Progress {
    backend
        .wait(|e| match e {
            Event::Progress(progress) if progress.job == id => Some(progress.clone()),
            _ => None,
        })
        .await
}

/// Starts a job that runs until it is ended. Returns it with its processes.
async fn slow(backend: &mut Backend) -> (JobId, Vec<u32>) {
    let id = backend.enqueue_spec(prepare("slow")).await;
    let stage = progress(backend, id).await.stage;
    let processes: Vec<u32> = stage.split(' ').map(|pid| pid.parse().unwrap()).collect();
    assert!(processes.iter().all(|pid| is_running(*pid)));
    (id, processes)
}

/// A process may stay a zombie for a moment until its new parent collects it.
async fn gone(processes: &[u32]) {
    let wait = async {
        while processes.iter().any(|pid| is_running(*pid)) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), wait).await.expect("the processes end");
}

fn assert_no_working_folders(project: &Project) {
    let left = std::fs::read_dir(project.paths.tools_base()).into_iter().flatten().count();
    assert_eq!(left, 0, "working folders are removed");
}

/// The files that jobs have added to the library.
fn results(project: &Project) -> usize {
    let folders = std::fs::read_dir(project.paths.library()).unwrap().flatten();
    let files = folders.filter_map(|folder| std::fs::read_dir(folder.path()).ok()).flatten();
    files.count() - 1
}

#[tokio::test]
async fn a_model_is_prepared_without_the_engine() {
    let project = project();
    let mut backend = Backend::start(&project);
    assert!(backend.snapshot().await.tools);
    backend.enqueue_spec(prepare("rubbish")).await;
    let id = backend.enqueue_spec(prepare("Old Chest")).await;
    let job = backend.finished(id).await;
    assert_eq!(job.status, JobStatus::Succeeded, "{:?}", job.error);
    assert_eq!(job.outputs.len(), 1);
    assert!(job.outputs[0].ends_with(format!("{id}-model.glb")), "{:?}", job.outputs);
    let content = std::fs::read(project.paths.library().join(&job.outputs[0])).unwrap();
    let content: Value = serde_json::from_slice(&content).unwrap();
    assert_eq!((&content["from"], &content["nice"]), (&"a chest".into(), &"10".into()));
    let request = &content["request"];
    assert_eq!((&request["name"], &request["pieces"]), (&"old_chest".into(), &6.into()));
    assert_no_working_folders(&project);

    let events = backend.shutdown().await;
    let rubbish = events.iter().find_map(|e| match e {
        Event::Job(job) if job.id != id && job.status.is_finished() => Some(job.status),
        _ => None,
    });
    assert_eq!(rubbish, Some(JobStatus::Succeeded));
    let steps: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            Event::Progress(p) if p.job == id => Some((p.stage.as_str(), p.step, p.nodes)),
            _ => None,
        })
        .collect();
    let expected = [("Load", None, (0, 3)), ("Simplify", None, (1, 3)), ("Save", None, (2, 3))];
    assert_eq!(steps, expected);
    assert!(!events.iter().any(|e| matches!(e, Event::Engine(_))), "the engine is not touched");
}

#[tokio::test]
async fn failures_of_the_tools_are_explained() {
    let project = project();
    let options = Options { tool_silence: Duration::from_millis(300), ..fast_options() };
    let mut backend = Backend::start_with(&project, options);
    let mut no_size = prepare("chest");
    no_size.params.remove("size");
    for (spec, kind, message, detail) in [
        (prepare("fail"), ErrorKind::Other, "This model has no surface.", "ValueError: empty"),
        (prepare("crash"), ErrorKind::Other, "stopped unexpectedly", "about to crash"),
        (prepare("silent"), ErrorKind::Other, "stopped responding", ""),
        (prepare("empty"), ErrorKind::Other, "without a result", ""),
        (prepare("escape"), ErrorKind::Other, "unusable result", "request.json"),
        (no_size, ErrorKind::InvalidWorkflow, "\"size\" is missing", ""),
    ] {
        let id = backend.enqueue_spec(spec).await;
        let job = backend.finished(id).await;
        let error = job.error.unwrap();
        assert_eq!((job.status, error.kind), (JobStatus::Failed, kind), "{message}");
        assert!(error.message.contains(message), "{}", error.message);
        assert!(error.detail.unwrap_or_default().contains(detail), "{message}");
        assert!(job.outputs.is_empty());
        assert_eq!(results(&project), 0);
    }
    assert_no_working_folders(&project);
    backend.shutdown().await;
}

#[tokio::test]
async fn both_kinds_of_jobs_run_at_the_same_time() {
    let project = project();
    let mut backend = Backend::start(&project);
    let (tool, processes) = slow(&mut backend).await;
    let waiting = backend.enqueue_spec(prepare("chest")).await;
    let picture = backend.enqueue("slow").await;
    backend.working(picture).await;
    let next = backend.enqueue("next").await;

    // Stopping and crashing of the engine only end its own job.
    backend.send(Command::StopEngine);
    backend.job(picture, JobStatus::Cancelled).await;
    backend.engine(EngineState::Stopped).await;
    backend.send(Command::StartEngine);
    assert_eq!(backend.finished(next).await.status, JobStatus::Succeeded);
    let crash = backend.enqueue("crash").await;
    assert_eq!(backend.finished(crash).await.status, JobStatus::Failed);
    backend.engine(EngineState::Ready).await;
    assert!(processes.iter().all(|pid| is_running(*pid)));

    // Cancelling the job of the tools leaves the engine's job alone.
    let picture = backend.enqueue("slow").await;
    backend.working(picture).await;
    backend.send(Command::Cancel(tool));
    backend.job(tool, JobStatus::Cancelled).await;
    assert_eq!(backend.finished(waiting).await.status, JobStatus::Succeeded);
    gone(&processes).await;
    assert_no_working_folders(&project);
    backend.send(Command::Cancel(picture));
    let last = backend.enqueue("last").await;
    assert_eq!(backend.finished(last).await.status, JobStatus::Succeeded);

    let events = backend.shutdown().await;
    let news_of_tool =
        events.iter().filter(|e| matches!(e, Event::Job(job) if job.id == tool)).count();
    assert_eq!(news_of_tool, 3, "queued, running, cancelled");
}

#[tokio::test]
async fn a_job_for_the_tools_can_be_repeated_and_removed() {
    let project = project();
    let mut backend = Backend::start(&project);
    let (id, processes) = slow(&mut backend).await;
    backend.send(Command::Remove(id));
    backend.send(Command::Cancel(id));
    // The same job waits until its first run has ended.
    backend.send(Command::Retry { job: id, low_memory: false });
    let stage = progress(&mut backend, id).await.stage;
    gone(&processes).await;
    assert!(is_running(stage.split(' ').next().unwrap().parse().unwrap()));
    backend.send(Command::Cancel(id));
    backend.send(Command::Remove(id));
    let removed = |e: &Event| if let Event::JobRemoved(id) = e { Some(*id) } else { None };
    assert_eq!(backend.wait(removed).await, id);

    let id = backend.enqueue_spec(prepare("chest")).await;
    let output = project.paths.library().join(&backend.finished(id).await.outputs[0]);
    assert!(output.is_file());
    backend.send(Command::DeleteResults(vec![id]));
    assert_eq!(backend.wait(removed).await, id);
    assert!(!output.exists());
    assert!(project.paths.library().join(SOURCE).exists(), "the source stays");
    backend.shutdown().await;
}

#[tokio::test]
async fn closing_the_app_ends_the_tool_and_marks_its_job() {
    let project = project();
    // What an app that was killed leaves behind.
    let leftover = project.paths.tools_base().join("job-99/output");
    std::fs::create_dir_all(&leftover).unwrap();
    let mut backend = Backend::start(&project);
    let (id, processes) = slow(&mut backend).await;
    assert!(!leftover.exists());
    backend.shutdown().await;
    assert!(!is_running(processes[0]));
    gone(&processes).await;
    assert_no_working_folders(&project);

    let mut backend = Backend::start(&project);
    let job = backend.snapshot().await.jobs.remove(0);
    assert_eq!((job.id, job.status), (id, JobStatus::Interrupted));
    backend.shutdown().await;
}

#[tokio::test]
async fn the_setup_installs_missing_tools() {
    let project = project();
    std::fs::remove_file(project.paths.tools_marker()).unwrap();
    let mut backend = Backend::start(&project);
    assert!(!backend.snapshot().await.tools);
    let id = backend.enqueue_spec(prepare("chest")).await;
    let JobError { message, .. } = backend.finished(id).await.error.unwrap();
    assert!(message.contains("Run the setup again in Settings"), "{message}");
    let picture = backend.enqueue("a lake").await;
    assert_eq!(backend.finished(picture).await.status, JobStatus::Succeeded);

    let tools = |e: &Event| if let Event::Tools(tools) = e { Some(*tools) } else { None };
    project.setup_script("echo done\n");
    backend.send(Command::RunSetup);
    assert!(!backend.wait(tools).await);
    let message = backend
        .wait(|e| match e {
            Event::Setup(SetupState::Failed { message }) => Some(message.clone()),
            _ => None,
        })
        .await;
    assert!(message.contains("tools for 3D models"), "{message}");

    // A job that is added during the setup waits for the tools.
    project
        .setup_script("while [ ! -e go ]; do sleep 0.01; done\necho x > runtime/tools-installed");
    backend.send(Command::RunSetup);
    backend.wait(|e| matches!(e, Event::Setup(SetupState::Running { .. })).then_some(())).await;
    backend.send(Command::Retry { job: id, low_memory: false });
    backend.job(id, JobStatus::Queued).await;
    std::fs::write(project.paths.root().join("go"), "").unwrap();
    assert!(backend.wait(tools).await);
    backend.wait(|e| matches!(e, Event::Setup(SetupState::Idle)).then_some(())).await;
    assert_eq!(backend.finished(id).await.status, JobStatus::Succeeded);
    backend.shutdown().await;
}

async fn prepared(backend: &mut Backend, name: &str) -> JobId {
    let id = backend.enqueue_spec(prepare(name)).await;
    assert_eq!(backend.finished(id).await.status, JobStatus::Succeeded);
    id
}

async fn export(
    backend: &mut Backend,
    job: JobId,
    profile: ExportProfile,
    folder: &Path,
    replace: bool,
) -> Export {
    backend.send(Command::Export {
        job,
        profile,
        folder: folder.into(),
        movements: Vec::new(),
        replace,
    });
    backend
        .wait(|e| match e {
            Event::Exported { job: of, profile: with, result }
                if (*of, *with) == (job, profile) =>
            {
                Some(result.clone())
            }
            _ => None,
        })
        .await
}

fn sentence(export: Export) -> String {
    match export {
        Export::Failed(message) => message,
        other => panic!("the export did not fail: {other:?}"),
    }
}

#[tokio::test]
async fn a_model_is_exported_next_to_other_files() {
    let project = project();
    let games = tempfile::tempdir().unwrap();
    let mut backend = Backend::start(&project);
    let id = prepared(&mut backend, "Old Chest").await;
    // An export does not wait for the queue.
    slow(&mut backend).await;

    let target = games.path().join("old_chest_unreal");
    let files: Vec<PathBuf> =
        vec![target.join("old_chest.glb"), target.join("textures/colour.png")];
    let done = Export::Done { folder: target.clone(), files: files.clone() };
    let unreal = ExportProfile::Unreal;
    assert_eq!(export(&mut backend, id, unreal, games.path(), false).await, done);
    let content = std::fs::read_to_string(&files[0]).unwrap();
    assert!(content.starts_with("unreal: {") && content.contains("a chest"), "{content}");
    let settings = backend.seen.iter().rev().find_map(|e| match e {
        Event::Settings(settings) => Some(settings.clone()),
        _ => None,
    });
    let expected = Settings {
        export_profile: unreal,
        export_folder: Some(games.path().into()),
        start_engine_on_launch: false,
        ..Settings::default()
    };
    assert_eq!(settings, Some(expected.clone()));

    std::fs::write(&files[0], "changed").unwrap();
    std::fs::write(target.join("notes.txt"), "mine").unwrap();
    let again = export(&mut backend, id, unreal, games.path(), false).await;
    assert_eq!(again, Export::Exists(target.clone()));
    assert_eq!(std::fs::read_to_string(&files[0]).unwrap(), "changed");
    assert_eq!(export(&mut backend, id, unreal, games.path(), true).await, done);
    assert_eq!(std::fs::read_to_string(&files[0]).unwrap(), content);
    assert_eq!(std::fs::read_to_string(target.join("notes.txt")).unwrap(), "mine");

    // An empty folder is not an earlier export.
    std::fs::create_dir(games.path().join("old_chest_godot")).unwrap();
    let godot = export(&mut backend, id, ExportProfile::Godot, games.path(), false).await;
    assert!(matches!(godot, Export::Done { .. }), "{godot:?}");
    let working = std::fs::read_dir(project.paths.tools_base()).unwrap().count();
    assert_eq!(working, 1, "only the running job has a working folder");
    backend.shutdown().await;
    let saved = Store::open(&project.paths.database_file()).unwrap().settings().unwrap();
    assert_eq!(saved.export_profile, ExportProfile::Godot);
}

fn skeleton(model: &Path, name: &str) -> JobSpec {
    let text = |value: &str| ParamValue::Text(value.into());
    let joints = Joints::new(|joint| [0.1, joint as usize as f32 / 10.0, 0.0]);
    let params = [
        ("model", text(&model.to_string_lossy())),
        ("name", text(name)),
        ("joints", text(&joints.to_text())),
        ("softness", ParamValue::Float(0.15)),
    ];
    JobSpec {
        workflow: rig::RIG.into(),
        params: params.map(|(name, value)| (name.to_owned(), value)).into(),
        ..spec(name)
    }
}

#[tokio::test]
async fn a_character_gets_a_skeleton_and_is_exported_with_it() {
    let project = project();
    let games = tempfile::tempdir().unwrap();
    let mut backend = Backend::start(&project);
    let ready = backend.enqueue_spec(prepare("Old Knight")).await;
    let model = backend.finished(ready).await.outputs.remove(0);
    let id = backend.enqueue_spec(skeleton(&model, "Old Knight")).await;
    let job = backend.finished(id).await;
    assert_eq!(job.status, JobStatus::Succeeded, "{:?}", job.error);
    assert_eq!(job.outputs.len(), 1);
    assert!(job.outputs[0].ends_with(format!("{id}-model.glb")), "{:?}", job.outputs);
    let content = std::fs::read(project.paths.library().join(&job.outputs[0])).unwrap();
    let content: Value = serde_json::from_slice(&content).unwrap();
    let request = &content["request"];
    assert!(request["model"].as_str().unwrap().ends_with(&format!("{ready}-model.glb")));
    assert_eq!((&request["name"], &request["softness"]), (&"old_knight".into(), &0.15.into()));
    assert_eq!(request["joints"][Joint::Chest.id()], serde_json::json!([0.1, 0.1, 0.0]));

    // The same model without its skeleton goes to a folder of its own.
    let godot = ExportProfile::Godot;
    for (job, folder) in [(id, "old_knight_character_godot"), (ready, "old_knight_godot")] {
        let Export::Done { folder: target, files } =
            export(&mut backend, job, godot, games.path(), false).await
        else {
            panic!("{folder} was not exported")
        };
        assert_eq!(target, games.path().join(folder));
        let content = std::fs::read_to_string(&files[0]).unwrap();
        assert_eq!(content.contains("softness"), job == id, "{content}");
    }

    // With movements, which are remembered for the next character. Other things have none.
    let moving = |job, movements: &[&str]| Command::Export {
        job,
        profile: godot,
        folder: games.path().into(),
        movements: movements.iter().map(|id| (*id).to_owned()).collect(),
        replace: true,
    };
    for (job, movements) in [(id, ["dance", "punch"].as_slice()), (ready, &["walk"]), (id, &["x"])]
    {
        backend.send(moving(job, movements));
        let result = backend
            .wait(|e| match e {
                Event::Exported { result, .. } => Some(result.clone()),
                _ => None,
            })
            .await;
        if movements == ["x"] {
            assert_eq!(sentence(result), "There is no movement called \"x\".");
            continue;
        }
        let Export::Done { files, .. } = result else { panic!("{result:?}") };
        let content = std::fs::read_to_string(&files[0]).unwrap();
        assert_eq!(content.contains("movements.glb"), job == id, "{content}");
        assert_eq!(content.contains(r#""id":"dance","loops":true"#), job == id, "{content}");
    }

    let failed = backend.enqueue_spec(skeleton(&model, "fail")).await;
    assert_eq!(backend.finished(failed).await.status, JobStatus::Failed);
    let message = sentence(export(&mut backend, failed, godot, games.path(), false).await);
    assert!(message.contains("Make the skeleton first"), "{message}");
    let id = backend.enqueue_spec(skeleton(&model, "export_crash")).await;
    backend.finished(id).await;
    let message = sentence(export(&mut backend, id, godot, games.path(), false).await);
    assert!(message.contains("make the skeleton again"), "{message}");
    std::fs::remove_file(project.paths.library().join(&model)).unwrap();
    let gone = backend.enqueue_spec(skeleton(&model, "gone")).await;
    let error = backend.finished(gone).await.error.unwrap();
    assert!(error.message.contains("no longer in the library"), "{}", error.message);
    backend.shutdown().await;
    assert_no_working_folders(&project);
}

#[tokio::test]
async fn a_failed_export_is_explained_and_leaves_nothing() {
    let project = project();
    let games = tempfile::tempdir().unwrap();
    let mut backend = Backend::start(&project);
    let godot = ExportProfile::Godot;
    let picture = backend.enqueue("a lake").await;
    backend.finished(picture).await;
    let message = sentence(export(&mut backend, picture, godot, games.path(), false).await);
    assert!(message.contains("ready for games first"), "{message}");

    let id = prepared(&mut backend, "export_fail").await;
    let message = sentence(export(&mut backend, id, godot, games.path(), false).await);
    assert_eq!(message, "This model has no surface.");

    let id = prepared(&mut backend, "chest").await;
    let gone = games.path().join("gone");
    let message = sentence(export(&mut backend, id, godot, &gone, false).await);
    assert!(message.contains("does not exist"), "{message}");
    assert!(!gone.exists());

    let locked = games.path().join("locked");
    std::fs::create_dir(&locked).unwrap();
    std::fs::set_permissions(&locked, PermissionsExt::from_mode(0o555)).unwrap();
    let message = sentence(export(&mut backend, id, godot, &locked, false).await);
    assert!(message.contains("not allowed"), "{message}");

    std::fs::write(games.path().join("chest_godot"), "a file").unwrap();
    let message = sentence(export(&mut backend, id, godot, games.path(), true).await);
    assert!(message.contains("already a file"), "{message}");

    let events = backend.shutdown().await;
    assert!(!events.iter().any(|e| matches!(e, Event::Settings(_))), "nothing is remembered");
    assert_eq!(std::fs::read_dir(games.path()).unwrap().count(), 2);
    assert_no_working_folders(&project);
}

#[tokio::test]
async fn closing_the_app_ends_an_export() {
    let project = project();
    let games = tempfile::tempdir().unwrap();
    let mut backend = Backend::start(&project);
    let id = prepared(&mut backend, "export_slow").await;
    let (profile, folder) = (ExportProfile::Unity, games.path().to_owned());
    backend.send(Command::Export {
        job: id,
        profile,
        folder,
        movements: Vec::new(),
        replace: false,
    });
    let request = project.paths.tools_base().join("export/request.json");
    while !request.exists() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    backend.shutdown().await;
    assert_no_working_folders(&project);
    assert_eq!(std::fs::read_dir(games.path()).unwrap().count(), 0);
}

#[tokio::test]
async fn a_model_that_cannot_be_straightened_is_kept() {
    let project = project();
    let mut backend = Backend::start(&project);
    std::fs::write(project.paths.library().join("a.png"), "chest").unwrap();
    let params = [("image".to_owned(), ParamValue::Text("a.png".into()))].into();
    let workflow = "image_to_3d_pixal_draft".into();
    // The engine of the tests writes text instead of a GLB.
    let id = backend.enqueue_spec(JobSpec { workflow, params, ..spec("a") }).await;
    let job = backend.finished(id).await;
    assert_eq!(job.status, JobStatus::Succeeded, "{:?}", job.error);
    assert!(project.paths.library().join(&job.outputs[0]).is_file());
    backend.shutdown().await;
}

#[tokio::test]
async fn a_second_job_with_the_same_picture_uses_the_same_input() {
    let project = project();
    let mut backend = Backend::start(&project);
    let library = project.paths.library();
    for (name, content) in [("a.png", "chest"), ("copy.png", "chest"), ("b.png", "lamp")] {
        std::fs::write(library.join(name), content).unwrap();
        let params = [("image".to_owned(), ParamValue::Text(name.into()))].into();
        let workflow = "image_to_3d_draft".into();
        let id = backend.enqueue_spec(JobSpec { workflow, params, ..spec(name) }).await;
        let job = backend.finished(id).await;
        assert_eq!(job.status, JobStatus::Succeeded, "{:?}", job.error);
        assert_eq!(job.outputs.len(), 1, "a 3D job has no picture");
        assert!(job.outputs[0].ends_with(format!("{id}-model.glb")));
    }
    let requests = project.requests();
    let loaded: Vec<&String> = requests.iter().filter(|line| line.starts_with("load ")).collect();
    assert!(loaded[0].ends_with(".png chest") && loaded[2].ends_with(".png lamp"), "{loaded:?}");
    assert_eq!(loaded[0], loaded[1]);
    let inputs = std::fs::read_dir(project.paths.engine_base().join("input/localpipe")).unwrap();
    assert_eq!(inputs.count(), 2);
    backend.shutdown().await;
}
