//! LoRAs that the user makes, from the pictures to a LoRA in the list, against the fake engine.

#[path = "support/harness.rs"]
#[allow(dead_code)]
mod harness;

use std::path::{Path, PathBuf};

use harness::{Backend, Project, spec};
use lp_core::api::{Command, Event};
use lp_core::training::{Entry, Stage, TEST, TrainingPicture};
use lp_core::{
    AddonKind, ErrorKind, Family, Job, JobSpec, JobStatus, ParamValue, Store, Training, TrainingId,
};

const PICTURES: usize = 5;

/// The fake engine does not look into the models, so each one is a single small file.
fn project() -> Project {
    let project = Project::with_models(&[
        ("z-image-base-int8", &[("base.safetensors", b"base")]),
        ("qwen3-vl-8b-int8", &[("reader.safetensors", b"reader")]),
    ]);
    project.model_file("base.safetensors", b"base");
    project.model_file("reader.safetensors", b"reader");
    std::fs::create_dir_all(project.paths.inputs()).unwrap();
    for index in 0..PICTURES {
        std::fs::write(project.paths.inputs().join(format!("{index}.png")), "picture").unwrap();
    }
    project
}

/// `text` tells the fake engine what to do.
fn training(text: &str) -> Training {
    let picture = |index| TrainingPicture {
        file: format!("inputs/{index}.png"),
        text: text.into(),
        size: (1024, 1024),
    };
    Training {
        trigger: "jaxel".into(),
        pictures: (0..PICTURES).map(picture).collect(),
        ..Training::new("Jaxel / the explorer".into())
    }
}

fn folder(project: &Project, id: TrainingId) -> PathBuf {
    project.paths.trainings().join(id.to_string())
}

async fn changed(backend: &mut Backend, matches: impl Fn(&Training) -> bool) -> Training {
    backend
        .wait(|e| match e {
            Event::Training(training) if matches(training) => Some(training.clone()),
            _ => None,
        })
        .await
}

async fn saved(backend: &mut Backend, training: Training) -> Training {
    backend.send(Command::SaveTraining(training));
    changed(backend, |_| true).await
}

/// Waits until all jobs that the backend has ordered are done, and returns the test pictures.
async fn tests(backend: &mut Backend, count: usize) -> Vec<Job> {
    let mut jobs = vec![];
    while jobs.len() < count {
        let is_test = |job: &Job| job.spec.training.is_some() && job.spec.workflow == TEST;
        let job = backend
            .wait(|e| match e {
                Event::Job(job) if is_test(job) && job.status.is_finished() => Some(job.clone()),
                _ => None,
            })
            .await;
        jobs.push(job);
    }
    jobs
}

#[tokio::test]
async fn pictures_become_a_lora() {
    let project = project();
    let mut backend = Backend::ready(&project).await;
    let mut wanted = training("");
    wanted.pictures[1].text = "my own words".into();
    let training = saved(&mut backend, wanted).await;
    assert!(training.id > 0);

    backend.enqueue_spec(training.describe(false).unwrap()).await;
    let training = changed(&mut backend, |_| true).await;
    let texts: Vec<&str> = training.pictures.iter().map(|p| p.text.as_str()).collect();
    assert_eq!(texts[..2], ["text of inputs/0.png", "my own words"]);
    assert!(training.unready().is_none());

    let run = backend.enqueue_spec(training.train().unwrap()).await;
    let training = changed(&mut backend, |training| !training.stages.is_empty()).await;
    let steps: Vec<u32> = training.stages.iter().map(|stage| stage.step).collect();
    assert_eq!(steps, [100, 200, 300, 400, 500, 600]);
    assert!(training.stages.iter().all(|stage| stage.run == run));

    // The test pictures come by themselves: two for each stage and two without the LoRA.
    let tests = tests(&mut backend, 14).await;
    assert!(tests.iter().all(|job| job.status == JobStatus::Succeeded), "{tests:?}");
    assert_eq!(tests.iter().filter(|job| job.spec.loras.is_empty()).count(), 2);

    let stage = Stage { run, step: 400 };
    let preview = Some(tests[0].outputs[0].clone());
    backend.send(Command::KeepStage { training: training.id, stage, preview });
    let addon = backend.addon("the explorer.safetensors", |_| true).await;
    assert_eq!((addon.name.as_str(), addon.family), ("Jaxel / the explorer", Some(Family::ZImage)));
    assert_eq!(
        (addon.version.as_str(), &addon.trigger_words[..]),
        ("400 steps", &["jaxel".into()][..])
    );
    assert!(addon.preview.is_some_and(|preview| preview.is_file()));
    let kept = changed(&mut backend, |_| true).await;
    assert_eq!((kept.kept[0].stage, kept.kept[0].file.as_str()), (stage, addon.file.as_str()));

    // It can be used like any other.
    let mut picture = spec("a man");
    picture.loras = vec![lp_core::LoraUse { file: addon.file.clone(), strength: 1.0 }];
    let id = backend.enqueue_spec(picture).await;
    assert_eq!(backend.finished(id).await.status, JobStatus::Succeeded);

    // Deleting the training leaves the LoRA alone, and the unfinished stages were never in the list.
    backend.send(Command::DeleteTraining(training.id));
    backend.wait(|e| matches!(e, Event::TrainingRemoved(_)).then_some(())).await;
    for _ in 0..16 {
        backend.wait(|e| matches!(e, Event::JobRemoved(_)).then_some(())).await;
    }
    let events = backend.shutdown().await;
    let is_stage = |e: &&Event| matches!(e, Event::Addon(addon) if addon.file.contains("step_"));
    assert_eq!(events.iter().find(is_stage).map(|_| ()), None);
    assert!(!folder(&project, training.id).exists());
    assert!(project.paths.models().join("loras").join(&addon.file).is_file());
    assert!(!project.paths.library().join(&tests[3].outputs[0]).exists());
    let store = Store::open(&project.paths.database_file()).unwrap();
    let left: Vec<JobSpec> = store.jobs().unwrap().into_iter().map(|job| job.spec).collect();
    assert_eq!(left.iter().filter(|spec| spec.training.is_some()).count(), 0);
    assert_eq!(left.len(), 1);
}

#[tokio::test]
async fn a_run_can_be_paused_and_goes_on() {
    let project = project();
    let mut backend = Backend::ready(&project).await;
    let training = saved(&mut backend, training("slow")).await;
    let run = backend.enqueue_spec(training.train().unwrap()).await;
    backend.working(run).await;
    let waiting = backend.enqueue("a lake").await;
    backend.send(Command::Cancel(run));
    let paused = changed(&mut backend, |_| true).await;
    assert_eq!(paused.stages, [Stage { run, step: 100 }]);
    // Other work gets its turn meanwhile.
    assert_eq!(backend.finished(waiting).await.status, JobStatus::Succeeded);

    // The list of finished jobs is cleared, but the run is only paused.
    backend.send(Command::ClearFinished);
    let cleared = |e: &Event| matches!(e, Event::Job(job) if job.id == run && !job.in_queue);
    backend.wait(|e| cleared(e).then_some(())).await;
    backend.send(Command::Retry { job: run, low_memory: false });
    let finished = backend.job(run, JobStatus::Succeeded).await;
    assert_eq!(finished.id, run);
    let training = changed(&mut backend, |_| true).await;
    assert_eq!(training.stages.len(), 6);
    assert!(!folder(&project, training.id).join(format!("run-{run}/state.pt")).exists());
    backend.shutdown().await;
}

#[tokio::test]
async fn a_crash_leaves_the_stages_and_the_run_goes_on() {
    let project = project();
    let mut backend = Backend::ready(&project).await;
    let training = saved(&mut backend, training("crash")).await;
    let run = backend.enqueue_spec(training.train().unwrap()).await;
    let failed = backend.finished(run).await;
    assert_eq!(failed.error.unwrap().kind, ErrorKind::EngineCrashed);
    assert_eq!(changed(&mut backend, |_| true).await.stages.len(), 1);
    backend.shutdown().await;

    // Also after the app was closed.
    let mut backend = Backend::start(&project);
    let snapshot = backend.snapshot().await;
    assert_eq!(snapshot.trainings[0].stages, [Stage { run, step: 100 }]);
    backend.send(Command::Retry { job: run, low_memory: false });
    assert_eq!(backend.finished(run).await.status, JobStatus::Succeeded);
    backend.shutdown().await;
}

#[tokio::test]
async fn running_out_of_memory_says_that_nothing_is_lost() {
    let project = project();
    let mut backend = Backend::ready(&project).await;
    let training = saved(&mut backend, training("oom")).await;
    let run = backend.enqueue_spec(training.train().unwrap()).await;
    let error = backend.finished(run).await.error.unwrap();
    assert_eq!(error.kind, ErrorKind::OutOfMemory);
    assert!(error.message.contains("go on"), "{}", error.message);
    backend.shutdown().await;
}

#[tokio::test]
async fn descriptions_of_a_stopped_job_count_and_the_user_has_the_last_word() {
    let project = project();
    let mut backend = Backend::ready(&project).await;
    let mut training = saved(&mut backend, training("")).await;
    let mut order = training.describe(false).unwrap();
    // The text of the first picture stops the fake engine after one answer.
    let mut entries: Vec<Entry> = match &order.params["pictures"] {
        ParamValue::Text(text) => serde_json::from_str(text).unwrap(),
        other => panic!("{other:?}"),
    };
    training.pictures[0].text = "slow".into();
    entries[0].text = "slow".into();
    let text = serde_json::to_string(&entries).unwrap();
    order.params.insert("pictures".into(), ParamValue::Text(text));
    let mut training = saved(&mut backend, training).await;
    let job = backend.enqueue_spec(order.clone()).await;
    backend.working(job).await;
    backend.send(Command::Cancel(job));
    let described = changed(&mut backend, |_| true).await;
    assert_eq!(described.pictures[0].text, "text of inputs/0.png");
    assert_eq!(described.pictures[1].text, "");
    assert!(!folder(&project, training.id).join(format!("run-{job}")).exists());

    // The same again, but the user writes a text of their own while the model works.
    training.pictures[0].text = "slow".into();
    saved(&mut backend, training.clone()).await;
    let job = backend.enqueue_spec(order).await;
    backend.working(job).await;
    training.pictures[0].text = "mine".into();
    saved(&mut backend, training.clone()).await;
    backend.send(Command::Cancel(job));
    backend.job(job, JobStatus::Cancelled).await;
    let id = backend.enqueue("a lake").await;
    backend.finished(id).await;
    backend.shutdown().await;
    let store = Store::open(&project.paths.database_file()).unwrap();
    assert_eq!(store.trainings().unwrap()[0].pictures[0].text, "mine");
}

#[tokio::test]
async fn a_training_is_deleted_while_it_runs() {
    let project = project();
    let mut backend = Backend::ready(&project).await;
    let training = saved(&mut backend, training("slow")).await;
    let run = backend.enqueue_spec(training.train().unwrap()).await;
    backend.working(run).await;
    backend.send(Command::DeleteTraining(training.id));
    // A late change does not bring it back.
    backend.send(Command::SaveTraining(training.clone()));
    let gone = |e: &Event| matches!(e, Event::JobRemoved(id) if *id == run);
    backend.wait(|e| gone(e).then_some(())).await;
    let events = backend.shutdown().await;
    let after = events.iter().skip_while(|e| !matches!(e, Event::TrainingRemoved(_)));
    assert_eq!(after.filter(|e| matches!(e, Event::Training(_))).count(), 0);
    assert!(!folder(&project, training.id).exists());
}

#[tokio::test]
async fn what_was_left_of_a_deleted_training_is_removed_at_the_start() {
    let project = project();
    std::fs::create_dir_all(project.paths.library()).unwrap();
    let store = Store::open(&project.paths.database_file()).unwrap();
    let ids = [0; 3].map(|_| store.save_training(&training("x")).unwrap().unwrap());
    for id in ids {
        let run = folder(&project, id).join("run-1");
        std::fs::create_dir_all(&run).unwrap();
        std::fs::write(run.join("step_00100.safetensors"), "lora").unwrap();
    }
    let spec = Training { id: ids[0], ..training("x") }.test(None).remove(0);
    let job = store.enqueue(&spec).unwrap();
    store.cancel(job.id).unwrap();
    // The app was closed while it deleted the first one. The folder of the second one has no entry
    // for a reason that nobody knows, so it is not touched.
    std::fs::write(folder(&project, ids[0]).join(".deleted"), "").unwrap();
    store.delete_training(ids[0]).unwrap();
    store.delete_training(ids[1]).unwrap();
    drop(store);

    let mut backend = Backend::start(&project);
    let snapshot = backend.snapshot().await;
    let known: Vec<TrainingId> = snapshot.trainings.iter().map(|training| training.id).collect();
    assert_eq!(known, [ids[2]]);
    assert_eq!(snapshot.trainings[0].stages, [Stage { run: 1, step: 100 }]);
    assert!(snapshot.jobs.is_empty());
    backend.shutdown().await;
    let exist = ids.map(|id| folder(&project, id).exists());
    assert_eq!(exist, [false, true, true]);
}

#[tokio::test]
async fn a_deleted_lora_can_be_kept_again() {
    let project = project();
    let mut backend = Backend::ready(&project).await;
    let training = saved(&mut backend, training("x")).await;
    let run = backend.enqueue_spec(training.train().unwrap()).await;
    changed(&mut backend, |training| !training.stages.is_empty()).await;
    let keep = |step| Command::KeepStage {
        training: training.id,
        stage: Stage { run, step },
        preview: Some("../../outside.png".into()),
    };
    backend.send(keep(100));
    let first = changed(&mut backend, |training| training.kept.len() == 1).await.kept[0].clone();
    backend.send(keep(200));
    let addon = backend.addon("the explorer 200.safetensors", |_| true).await;
    assert_eq!((addon.name.as_str(), addon.preview), ("Jaxel / the explorer 200", None));
    changed(&mut backend, |training| training.kept.len() == 2).await;

    backend.send(Command::DeleteAddon { kind: AddonKind::Lora, file: first.file.clone() });
    let left = changed(&mut backend, |training| training.kept.len() == 1).await;
    assert_eq!(left.kept[0].stage.step, 200);
    backend.send(keep(100));
    let again = changed(&mut backend, |training| training.kept.len() == 2).await;
    assert_eq!(again.kept[1].stage.step, 100);
    backend.shutdown().await;
}

#[tokio::test]
async fn a_missing_picture_is_explained() {
    let project = project();
    let mut backend = Backend::ready(&project).await;
    let training = saved(&mut backend, training("x")).await;
    std::fs::remove_file(project.paths.inputs().join("3.png")).unwrap();
    let run = backend.enqueue_spec(training.train().unwrap()).await;
    let error = backend.finished(run).await.error.unwrap();
    assert!(error.message.contains("pictures of this training is missing"), "{error:?}");
    assert_eq!(error.detail.unwrap().split(':').next(), Some("inputs/3.png"));
    assert!(project.requests().is_empty());
    assert!(Path::new(&project.paths.trainings()).is_dir());
    backend.shutdown().await;
}
