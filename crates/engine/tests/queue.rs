//! The engine process and the job queue, against the fake engine.

#[path = "support/harness.rs"]
#[allow(dead_code)]
mod harness;

use std::process::{Child, Command as Process, Stdio};
use std::time::{Duration, Instant};

use harness::{Backend, Project, fast_options, is_running, safetensors, spec};
use lp_core::api::{Command, EngineState, Event, NoticeLevel, SetupState};
use lp_core::{ErrorKind, JobSpec, JobStatus, LoraUse, ParamValue, Settings, Store};
use lp_engine::Options;

#[tokio::test]
async fn a_job_succeeds_with_progress_previews_and_a_library_file() {
    let project = Project::new();
    let mut backend = Backend::ready(&project).await;
    let id = backend.enqueue("a lake").await;
    let job = backend.finished(id).await;
    assert_eq!(job.status, JobStatus::Succeeded, "{:?}", job.error);

    assert_eq!(job.outputs.len(), 1, "only the template's outputs are kept");
    assert!(job.outputs[0].ends_with(format!("{id}-image.png")));
    let file = project.paths.library().join(&job.outputs[0]);
    assert_eq!(std::fs::read_to_string(file).unwrap(), "image of a lake");
    let original = project.paths.engine_base().join(format!("output/job-{id}"));
    assert!(!original.exists(), "the engine's copy is deleted");

    let events = backend.shutdown().await;
    assert!(matches!(events[0], Event::Snapshot(_)));
    assert_eq!(events.iter().filter(|e| matches!(e, Event::Snapshot(_))).count(), 1);
    let progress: Vec<_> = events
        .iter()
        .filter_map(|e| if let Event::Progress(p) = e { Some(p) } else { None })
        .collect();
    let last = progress.last().unwrap();
    assert_eq!((last.stage.as_str(), last.step), ("Generate image", Some((8, 8))));
    assert_eq!(last.nodes, (2, 10), "the cached and the finished node count");
    let previews: Vec<_> = events
        .iter()
        .filter_map(|e| if let Event::Preview { image, .. } = e { Some(image) } else { None })
        .collect();
    assert_eq!(&***previews.last().unwrap(), b"preview 8", "the last preview always arrives");
    assert!(previews.len() < 8 && progress.len() < 8, "a burst is thinned out");
}

#[tokio::test]
async fn repeating_a_finished_job_keeps_its_image() {
    let project = Project::new();
    let mut backend = Backend::ready(&project).await;
    let id = backend.enqueue("a lake").await;
    let first = backend.finished(id).await.outputs;
    backend.send(Command::Retry { job: id, low_memory: true });
    assert_eq!(backend.finished(id).await.outputs, first);
    let second = backend.enqueue("a lake").await;
    assert_ne!(backend.finished(second).await.outputs, first);
    assert!(project.paths.library().join(&first[0]).is_file());
    backend.shutdown().await;
}

#[tokio::test]
async fn a_running_job_can_be_cancelled_and_the_next_one_runs() {
    let project = Project::new();
    let mut backend = Backend::ready(&project).await;
    let slow = backend.enqueue("slow").await;
    let queued = backend.enqueue("never").await;
    let next = backend.enqueue("next").await;
    backend.send(Command::Cancel(queued));
    backend.job(queued, JobStatus::Cancelled).await;
    backend.send(Command::Cancel(slow));
    backend.job(slow, JobStatus::Cancelled).await;
    assert_eq!(backend.finished(next).await.status, JobStatus::Succeeded);
    let requests = project.requests();
    assert!(!requests.iter().any(|r| r.contains("never")), "{requests:?}");

    let events = backend.shutdown().await;
    let after = events.iter().skip_while(
        |e| !matches!(e, Event::Job(j) if j.id == slow && j.status == JobStatus::Cancelled),
    );
    let late = after.skip(1).filter(|e| match e {
        Event::Job(job) => job.id == slow,
        Event::Progress(progress) => progress.job == slow,
        Event::Preview { job, .. } => *job == slow,
        _ => false,
    });
    assert_eq!(late.count(), 0, "a cancelled job is never heard of again");
}

#[tokio::test]
async fn a_late_success_does_not_undo_a_cancel() {
    let project = Project::new();
    let mut backend = Backend::ready(&project).await;
    let stubborn = backend.enqueue("stubborn").await;
    let last = backend.enqueue("last").await;
    backend.working(stubborn).await;
    backend.send(Command::Cancel(stubborn));
    assert_eq!(backend.finished(stubborn).await.status, JobStatus::Cancelled);
    let kept = backend.finished(last).await;
    backend.shutdown().await;

    let store = Store::open(&project.paths.database_file()).unwrap();
    assert_eq!(store.job(stubborn).unwrap().status, JobStatus::Cancelled);
    let file = project.paths.library().join(&kept.outputs[0]);
    let folder = std::fs::read_dir(file.parent().unwrap()).unwrap();
    assert_eq!(folder.count(), 1, "the cancelled job leaves no file");
}

#[tokio::test]
async fn failures_are_explained() {
    let project = Project::new();
    let mut backend = Backend::ready(&project).await;
    for (prompt, kind, detail) in [
        ("error", ErrorKind::Other, "ValueError: bad value"),
        ("oom", ErrorKind::OutOfMemory, "HIP out of memory"),
        ("rejected", ErrorKind::InvalidWorkflow, "prompt_no_outputs"),
    ] {
        let id = backend.enqueue(prompt).await;
        let job = backend.finished(id).await;
        let error = job.error.unwrap();
        assert_eq!((job.status, error.kind), (JobStatus::Failed, kind), "{prompt}");
        assert!(error.detail.unwrap().contains(detail), "{prompt}");
        assert!(!error.message.contains(detail), "{prompt}");
    }
    backend.shutdown().await;
}

#[tokio::test]
async fn missing_models_and_loras_are_found_before_the_job_is_sent() {
    let project = Project::new();
    let mut backend = Backend::ready(&project).await;
    let mut with_lora = spec("a");
    with_lora.loras = vec![LoraUse { file: "gone.safetensors".into(), strength: 1.0 }];
    let id = backend.enqueue_spec(with_lora).await;
    let error = backend.finished(id).await.error.unwrap();
    assert_eq!(error.kind, ErrorKind::ModelMissing);
    assert!(error.message.contains("gone.safetensors"));

    std::fs::remove_file(project.paths.models().join("image.safetensors")).unwrap();
    let id = backend.enqueue("b").await;
    let error = backend.finished(id).await.error.unwrap();
    assert_eq!(error.kind, ErrorKind::ModelMissing);
    assert!(error.message.contains("Name of z-image-turbo-int8"));
    assert!(project.requests().is_empty());
    backend.shutdown().await;
}

#[tokio::test]
async fn an_engine_crash_fails_only_the_running_job() {
    let project = Project::new();
    let mut backend = Backend::ready(&project).await;
    let first_pid = project.engine_pid();
    let crash = backend.enqueue("crash").await;
    let next = backend.enqueue("next").await;
    let job = backend.finished(crash).await;
    let error = job.error.unwrap();
    assert_eq!((job.status, error.kind), (JobStatus::Failed, ErrorKind::EngineCrashed));
    assert!(error.detail.unwrap().contains("about to crash"));
    backend.engine(EngineState::Restarting { attempt: 1 }).await;
    assert_eq!(backend.finished(next).await.status, JobStatus::Succeeded);
    assert_ne!(project.engine_pid(), first_pid);
    assert_eq!(project.requests().iter().filter(|r| r.contains("crash")).count(), 1);
    backend.shutdown().await;
}

#[tokio::test]
async fn the_engine_is_given_up_after_three_crashes() {
    let project = Project::new();
    let blocker = project.paths.engine_base().join("crash-on-start");
    std::fs::write(&blocker, "").unwrap();
    let mut backend = Backend::start(&project);
    let (message, log_tail) = backend.engine_failure().await;
    assert!(message.contains("3 times"), "{message}");
    assert_eq!(log_tail, "fake engine starting\ncannot start");
    let restarts = |e: &&Event| matches!(e, Event::Engine(EngineState::Restarting { .. }));
    assert_eq!(backend.seen.iter().filter(restarts).count(), 2);

    std::fs::remove_file(blocker).unwrap();
    backend.send(Command::StartEngine);
    backend.engine(EngineState::Ready).await;
    backend.shutdown().await;
}

#[tokio::test]
async fn a_new_job_starts_a_stopped_engine() {
    let project = Project::new();
    project.change_settings(|s| s.start_engine_on_launch = false);
    let mut backend = Backend::start(&project);
    let id = backend.enqueue("first").await;
    assert_eq!(backend.finished(id).await.status, JobStatus::Succeeded);

    let slow = backend.enqueue("slow").await;
    backend.working(slow).await;
    let pid = project.engine_pid();
    backend.send(Command::StopEngine);
    backend.job(slow, JobStatus::Cancelled).await;
    backend.engine(EngineState::Stopped).await;
    assert!(!is_running(pid));
    let id = backend.enqueue("second").await;
    assert_eq!(backend.finished(id).await.status, JobStatus::Succeeded);
    backend.shutdown().await;
}

#[tokio::test]
async fn shutdown_during_a_job_leaves_no_process_and_marks_it_interrupted() {
    let project = Project::new();
    let mut backend = Backend::ready(&project).await;
    let id = backend.enqueue("slow").await;
    backend.working(id).await;
    let pid = project.engine_pid();
    assert!(is_running(pid));
    backend.shutdown().await;
    assert!(!is_running(pid));

    project.change_settings(|s| s.start_engine_on_launch = false);
    let mut backend = Backend::start(&project);
    let jobs = backend
        .wait(|e| if let Event::Snapshot(s) = e { Some(s.jobs.clone()) } else { None })
        .await;
    assert_eq!((jobs[0].id, jobs[0].status), (id, JobStatus::Interrupted));
    backend.shutdown().await;
}

#[tokio::test]
async fn dropping_the_link_stops_the_engine() {
    let project = Project::new();
    let backend = Backend::ready(&project).await;
    let pid = project.engine_pid();
    backend.drop_link().await;
    assert!(!is_running(pid));
}

#[tokio::test]
async fn a_second_app_leaves_the_first_one_alone() {
    let project = Project::new();
    let first = Backend::ready(&project).await;
    let pid = project.engine_pid();
    let mut second = Backend::start(&project);
    let engine = second
        .wait(|e| if let Event::Snapshot(s) = e { Some(s.engine.clone()) } else { None })
        .await;
    assert!(matches!(engine, EngineState::Failed { message, .. } if message.contains("already")));
    second.shutdown().await;
    assert!(is_running(pid));
    first.shutdown().await;
}

/// A process that does not outlive its test, whatever happens.
struct Leftover(Child);

impl Drop for Leftover {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Writes the pid file that an app killed long ago would have left for `child`.
fn leave_pid_file(project: &Project, child: &Child) {
    // A process has no command line in its first moments, so it could not be recognised.
    let command = format!("/proc/{}/cmdline", child.id());
    while std::fs::read(&command).unwrap().is_empty() {
        std::thread::sleep(Duration::from_millis(5));
    }
    let stat = std::fs::read_to_string(format!("/proc/{}/stat", child.id())).unwrap();
    let start: u64 =
        stat.rsplit(')').next().unwrap().split_whitespace().nth(19).unwrap().parse().unwrap();
    let record = serde_json::json!({"pid": child.id(), "start_time": start});
    std::fs::write(project.paths.runtime().join("engine.pid"), record.to_string()).unwrap();
}

#[tokio::test]
async fn only_our_own_leftover_engine_is_stopped() {
    use std::os::unix::process::{CommandExt, ExitStatusExt};
    let project = Project::new();
    project.change_settings(|s| s.start_engine_on_launch = false);
    let mut other = Leftover(Process::new("sleep").arg("60").process_group(0).spawn().unwrap());
    leave_pid_file(&project, &other.0);
    Backend::start(&project).shutdown().await;
    assert!(other.0.try_wait().unwrap().is_none(), "a foreign process keeps running");

    let engine = Process::new(project.paths.engine_python())
        .arg(project.paths.engine_dir().join("main.py"))
        .args(["--port", "0", "--base-directory"])
        .arg(project.paths.engine_base())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .unwrap();
    let mut engine = Leftover(engine);
    leave_pid_file(&project, &engine.0);
    Backend::start(&project).shutdown().await;
    // The last threads of a killed process may take a moment longer than its first one.
    let end = Instant::now() + Duration::from_secs(10);
    let status = loop {
        match engine.0.try_wait().unwrap() {
            Some(status) => break status,
            None => assert!(Instant::now() < end, "our own engine is still running"),
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    assert!(status.signal().is_some());
}

#[tokio::test]
async fn models_are_unloaded_only_between_unrelated_jobs() {
    let project = Project::new();
    project.model_file("checkpoints/one.safetensors", &safetensors("sdxl", &["a"], 1));
    project.model_file("checkpoints/two.safetensors", &safetensors("sdxl", &["a"], 2));
    let mut backend = Backend::ready(&project).await;
    let jobs = [
        spec("a"),
        JobSpec { workflow: "other".into(), ..spec("b") },
        with_checkpoint("c", "one.safetensors"),
        with_checkpoint("d", "one.safetensors"),
        with_checkpoint("e", "two.safetensors"),
        spec("f"),
    ];
    for job in jobs {
        let id = backend.enqueue_spec(job).await;
        assert_eq!(backend.finished(id).await.status, JobStatus::Succeeded);
    }
    let requests = project.requests();
    let order: Vec<&str> = requests
        .iter()
        .map(|r| r.trim_start_matches("prompt ").split(' ').next().unwrap())
        .collect();
    assert_eq!(order, ["a", "b", "free", "c", "d", "free", "e", "free", "f"]);
    backend.shutdown().await;
}

fn with_checkpoint(prompt: &str, file: &str) -> JobSpec {
    let mut spec = JobSpec { workflow: "text_to_image_sdxl".into(), ..spec(prompt) };
    spec.params.insert("checkpoint".into(), ParamValue::Text(file.into()));
    spec
}

#[tokio::test]
async fn a_missing_checkpoint_is_found_before_the_job_is_sent() {
    let project = Project::new();
    std::fs::write(project.paths.models().join("x.safetensors"), "").unwrap();
    let mut backend = Backend::ready(&project).await;
    for file in ["gone.safetensors", "../x.safetensors", ""] {
        let id = backend.enqueue_spec(with_checkpoint("a", file)).await;
        let error = backend.finished(id).await.error.unwrap();
        assert_eq!(error.kind, ErrorKind::ModelMissing);
        assert!(error.message.contains(file));
    }
    assert!(project.requests().is_empty());
    backend.shutdown().await;
}

#[tokio::test]
async fn a_lora_for_another_model_is_reported_once() {
    let project = Project::new();
    project.model_file("loras/wrong.safetensors", &safetensors("", &["k1", "k2", "k3"], 1));
    project.model_file("loras/right.safetensors", &safetensors("", &["r1", "r2", "r3"], 1));
    let mut backend = Backend::ready(&project).await;
    let lora = |name: &str| LoraUse { file: format!("{name}.safetensors"), strength: 1.0 };
    let run = async |backend: &mut Backend, prompt: &str, loras| {
        let id = backend.enqueue_spec(JobSpec { loras, ..spec(prompt) }).await;
        assert_eq!(backend.finished(id).await.status, JobStatus::Succeeded);
    };
    run(&mut backend, "unused k1", vec![lora("wrong")]).await;
    run(&mut backend, "unused k1 k2 k3 r1", vec![lora("right"), lora("wrong")]).await;
    run(&mut backend, "fine", vec![lora("wrong")]).await;
    let events = backend.shutdown().await;
    let notices: Vec<_> = events
        .iter()
        .filter_map(|e| if let Event::Notice(n) = e { Some(n) } else { None })
        .collect();
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert_eq!(notices[0].level, NoticeLevel::Warning);
    assert!(notices[0].text.contains("\"wrong\"") && !notices[0].text.contains("right"));
}

#[tokio::test]
async fn the_main_image_comes_before_the_guide() {
    let project = Project::new();
    let file = project.paths.workflows().join("other.json");
    let mut template: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    template["graph"]["save_guide"] = template["graph"]["save"].clone();
    template["outputs"]["guide"] = "save_guide".into();
    std::fs::write(&file, template.to_string()).unwrap();
    let mut backend = Backend::ready(&project).await;
    let id = backend.enqueue_spec(JobSpec { workflow: "other".into(), ..spec("a lake") }).await;
    let outputs = backend.finished(id).await.outputs;
    let read = |index: usize| {
        std::fs::read_to_string(project.paths.library().join(&outputs[index])).unwrap()
    };
    assert_eq!((read(0), read(1)), ("image of a lake".into(), "guide of a lake".into()));
    backend.shutdown().await;
}

#[tokio::test]
async fn results_can_be_marked_and_deleted() {
    let project = Project::new();
    let mut backend = Backend::ready(&project).await;
    let id = backend.enqueue("a").await;
    let output = project.paths.library().join(&backend.finished(id).await.outputs[0]);
    backend.send(Command::SetFavourite { job: id, favourite: true });
    assert!(backend.finished(id).await.favourite);
    let missing = backend.enqueue("b").await;
    let gone = project.paths.library().join(&backend.finished(missing).await.outputs[0]);
    std::fs::remove_file(gone).unwrap();
    let running = backend.enqueue("slow").await;
    backend.working(running).await;
    backend.send(Command::DeleteResults(vec![running, id, missing]));
    let removed = |e: &Event| if let Event::JobRemoved(id) = e { Some(*id) } else { None };
    assert_eq!((backend.wait(removed).await, backend.wait(removed).await), (id, missing));
    assert!(!output.exists());
    backend.shutdown().await;
    let store = Store::open(&project.paths.database_file()).unwrap();
    let left: Vec<_> = store.jobs().unwrap().iter().map(|job| job.id).collect();
    assert_eq!(left, [running]);
}

#[tokio::test]
async fn files_outside_the_library_are_never_deleted() {
    let project = Project::new();
    project.change_settings(|s| s.start_engine_on_launch = false);
    let outside = project.model_file("precious.png", b"x");
    let store = Store::open(&project.paths.database_file()).unwrap();
    let id = store.enqueue(&spec("a")).unwrap().id;
    store.succeed(id, &["../models/precious.png".into(), outside.clone()]).unwrap();
    drop(store);
    let mut backend = Backend::start(&project);
    backend.send(Command::DeleteResults(vec![id]));
    backend.wait(|e| matches!(e, Event::JobRemoved(_)).then_some(())).await;
    assert!(outside.exists());
    backend.shutdown().await;
}

#[tokio::test]
async fn memory_is_freed_when_idle_and_on_request() {
    let project = Project::new();
    project.change_settings(|s| s.unload_after_minutes = 1);
    let options = Options { idle_minute: Duration::from_millis(20), ..fast_options() };
    let mut backend = Backend::start_with(&project, options);
    let id = backend.enqueue("a").await;
    backend.finished(id).await;
    let freed = async |count: usize| {
        let requests = || project.requests().iter().filter(|r| *r == "free").count();
        let wait = async {
            while requests() < count {
                tokio::task::yield_now().await;
            }
        };
        tokio::time::timeout(Duration::from_secs(10), wait).await.expect("memory is freed");
    };
    freed(1).await;
    backend.send(Command::FreeVram);
    freed(2).await;
    backend.shutdown().await;
}

#[tokio::test]
async fn settings_are_cleaned_saved_and_used_for_the_next_start() {
    let project = Project::new();
    project.change_settings(|s| s.start_engine_on_launch = false);
    let mut backend = Backend::start(&project);
    let wanted = Settings { reserve_vram_gb: 99.0, live_preview: false, ..Settings::default() };
    backend.send(Command::UpdateSettings(wanted));
    let saved =
        backend.wait(|e| if let Event::Settings(s) = e { Some(s.clone()) } else { None }).await;
    assert_eq!(saved.reserve_vram_gb, 8.0);
    backend.send(Command::StartEngine);
    backend.engine(EngineState::Ready).await;
    let log = std::fs::read_to_string(project.paths.engine_base().join("requests.log")).unwrap();
    assert!(log.contains("--preview-method none"), "{log}");
    assert!(log.contains("--reserve-vram 8 --vram-headroom 8"), "{log}");
    backend.shutdown().await;
}

#[tokio::test]
async fn setup_reports_its_steps_and_starts_the_engine() {
    let project = Project::new();
    std::fs::remove_file(project.paths.engine_marker()).unwrap();
    project.setup_script(
        "echo '==> First'\necho working\necho '==> Last'\necho x > runtime/engine-installed\n",
    );
    let mut backend = Backend::start(&project);
    let engine = backend
        .wait(|e| if let Event::Snapshot(s) = e { Some(s.engine.clone()) } else { None })
        .await;
    assert_eq!(engine, EngineState::NotInstalled);
    backend.send(Command::StartEngine);
    backend
        .wait(|e| matches!(e, Event::Notice(n) if n.level == NoticeLevel::Warning).then_some(()))
        .await;
    let id = backend.enqueue("waits").await;
    backend.send(Command::RunSetup);
    assert_eq!(backend.finished(id).await.status, JobStatus::Succeeded);
    let events = backend.shutdown().await;
    let steps: Vec<_> = events
        .iter()
        .filter_map(|e| if let Event::Setup(s) = e { Some(s.clone()) } else { None })
        .collect();
    let running = |step: &str| SetupState::Running { step: step.into() };
    assert_eq!(steps, [running("Starting"), running("First"), running("Last"), SetupState::Idle]);
    assert!(events.contains(&Event::SetupLog("working".into())));
}

#[tokio::test]
async fn setup_can_fail_and_be_cancelled_without_leaving_processes() {
    let project = Project::new();
    project.setup_script("rm runtime/engine-installed\necho '==> Step'\necho broken >&2\nexit 1\n");
    let mut backend = Backend::ready(&project).await;
    backend.send(Command::RunSetup);
    let message = backend
        .wait(|e| match e {
            Event::Setup(SetupState::Failed { message }) => Some(message.clone()),
            _ => None,
        })
        .await;
    assert_eq!(message, "Setup failed during \"Step\": broken");
    backend.engine(EngineState::NotInstalled).await;

    project.setup_script("sleep 60 & echo $!\nwait\n");
    backend.send(Command::RunSetup);
    let pid: u32 = backend
        .wait(|e| if let Event::SetupLog(line) = e { line.parse().ok() } else { None })
        .await;
    assert!(is_running(pid));
    backend.send(Command::CancelSetup);
    backend.wait(|e| matches!(e, Event::Setup(SetupState::Idle)).then_some(())).await;
    // The process may stay a zombie for a moment until its new parent collects it.
    while is_running(pid) {
        tokio::task::yield_now().await;
    }
    backend.shutdown().await;
}
