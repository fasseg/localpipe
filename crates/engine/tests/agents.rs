//! MCP servers and the app, which share one library.

#[path = "support/harness.rs"]
#[allow(dead_code)]
mod harness;

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use harness::{Backend, Project, fast_options, is_running, spec};
use lp_core::agent::{Answer, Ask, Overview, Question, Seen};
use lp_core::api::{Command, EngineState, Event, Export};
use lp_core::asset::PREPARE;
use lp_core::{
    ExportProfile, Job, JobId, JobSpec, JobStatus, ParamValue, ProjectPaths, Settings, Store,
    Submitted,
};
use lp_engine::Options;
use lp_engine::agent::Library;
use tokio::time::{sleep, timeout};

const PATIENCE: Duration = Duration::from_secs(20);

fn library(project: &Project) -> Library {
    Library::new(project.paths.clone(), fast_options())
}

async fn submit(library: &Library, prompts: &[&str]) -> Vec<JobId> {
    submit_specs(library, prompts.iter().map(|prompt| spec(prompt)).collect()).await
}

async fn submit_specs(library: &Library, specs: Vec<JobSpec>) -> Vec<JobId> {
    match library.ask(Ask::Submit(specs)).await {
        Ok(Answer::Submitted(ids)) => ids,
        other => panic!("{other:?}"),
    }
}

async fn jobs(library: &Library, ask: Ask) -> Vec<Seen> {
    match library.ask(ask).await {
        Ok(Answer::Jobs(jobs)) => jobs,
        other => panic!("{other:?}"),
    }
}

async fn overview(library: &Library) -> Overview {
    match library.ask(Ask::Overview).await {
        Ok(Answer::Overview(overview)) => overview,
        other => panic!("{other:?}"),
    }
}

/// Asks until the job is as wanted.
async fn job(library: &Library, id: JobId, wanted: impl Fn(&Seen) -> bool) -> Seen {
    let look = async {
        loop {
            let seen = jobs(library, Ask::Look(vec![id])).await.remove(0);
            if wanted(&seen) {
                return seen;
            }
            sleep(Duration::from_millis(10)).await;
        }
    };
    timeout(PATIENCE, look).await.expect("the job gets there")
}

async fn finished(library: &Library, id: JobId) -> Job {
    job(library, id, |seen| seen.job.status.is_finished()).await.job
}

/// Waits until the engine is working on the job.
async fn working(library: &Library, id: JobId) {
    job(library, id, |seen| seen.progress.is_some()).await;
}

async fn until(what: &str, mut is_true: impl FnMut() -> bool) {
    let wait = async {
        while !is_true() {
            sleep(Duration::from_millis(5)).await;
        }
    };
    timeout(PATIENCE, wait).await.unwrap_or_else(|_| panic!("{what} takes too long"));
}

fn is_free(project: &Project) -> bool {
    let file = std::fs::File::create(project.paths.lock_file()).unwrap();
    file.try_lock().is_ok()
}

fn engine_starts(project: &Project) -> usize {
    let log = std::fs::read_to_string(project.paths.engine_base().join("requests.log"));
    log.unwrap_or_default().lines().filter(|line| line.starts_with("start ")).count()
}

/// Lets jobs called "patient" finish.
fn go_on(project: &Project) {
    std::fs::write(project.paths.engine_base().join("go-on"), "").unwrap();
}

/// Sends lines as they are and returns the answers.
fn say(paths: &ProjectPaths, lines: &[&[u8]]) -> Vec<Answer> {
    let mut stream = UnixStream::connect(paths.socket_file()).unwrap();
    let mut answers = BufReader::new(stream.try_clone().unwrap()).lines();
    lines
        .iter()
        .map(|line| {
            stream.write_all(&[line, &b"\n"[..]].concat()).unwrap();
            serde_json::from_str(&answers.next().unwrap().unwrap()).unwrap()
        })
        .collect()
}

#[tokio::test]
async fn the_app_works_for_two_agents_and_the_user_sees_it() {
    let project = Project::new();
    let mut app = Backend::ready(&project).await;
    let (one, two) = (library(&project), library(&project));
    let named = JobSpec { agent: Some("Claude Code".into()), ..spec("patient") };
    let first = submit_specs(&one, vec![named, spec("b")]).await;
    let last = submit(&two, &["c"]).await[0];
    assert_eq!(app.job(first[0], JobStatus::Running).await.spec.agent.unwrap(), "Claude Code");

    working(&two, first[0]).await;
    let seen = jobs(&two, Ask::Look(vec![last, 999, first[0]])).await;
    let order: Vec<_> = seen.iter().map(|s| (s.job.id, s.ahead, s.progress.is_some())).collect();
    assert_eq!(order, [(last, 2, false), (first[0], 0, true)]);
    assert_eq!(seen[1].progress.as_ref().unwrap().job, first[0]);
    let about = overview(&one).await;
    assert!(about.app_is_open && about.engine_installed && about.tools_installed);
    assert_eq!((about.engine_problem, about.models), (None, vec!["z-image-turbo-int8".into()]));
    let active: Vec<_> = about.active.iter().map(|seen| seen.job.id).collect();
    assert_eq!(active, [first[0], first[1], last]);

    assert_eq!(one.ask(Ask::Cancel(first[1])).await, Ok(Answer::Done));
    let cancelled = jobs(&two, Ask::Look(vec![first[1]])).await.remove(0).job;
    assert_eq!(cancelled.status, JobStatus::Cancelled);
    assert_eq!(one.ask(Ask::Cancel(first[1])).await, Ok(Answer::Done), "it has already ended");
    go_on(&project);
    assert_eq!(finished(&one, last).await.status, JobStatus::Succeeded);
    let results: Vec<_> =
        jobs(&two, Ask::Results { limit: 9 }).await.iter().map(|seen| seen.job.id).collect();
    assert_eq!(results, [last, first[0]]);
    assert_eq!(jobs(&two, Ask::Results { limit: 1 }).await.len(), 1);

    one.close().await;
    two.close().await;
    app.shutdown().await;
    assert!(!project.paths.socket_file().exists());
}

#[tokio::test]
async fn an_agent_can_export_without_changing_what_the_user_has_chosen() {
    let project = Project::new();
    let games = tempfile::tempdir().unwrap();
    let mut app = Backend::ready(&project).await;
    let agent = library(&project);
    std::fs::create_dir_all(project.paths.library()).unwrap();
    std::fs::write(project.paths.library().join("raw.glb"), "model").unwrap();
    let text = |value: &str| ParamValue::Text(value.into());
    let params = [
        ("model", text("raw.glb")),
        ("name", text("chair")),
        ("size", ParamValue::Float(1.0)),
        ("size_axis", text("height")),
        ("turn", ParamValue::Int(0)),
        ("pivot", text("bottom")),
        ("triangles", ParamValue::Int(20_000)),
        ("levels", ParamValue::Int(1)),
        ("collision", text("none")),
        ("pieces", ParamValue::Int(1)),
    ];
    let prepare = JobSpec {
        workflow: PREPARE.into(),
        params: params.map(|(name, value)| (name.to_owned(), value)).into(),
        ..spec("chair")
    };
    let id = submit_specs(&agent, vec![prepare]).await[0];
    let export = |job, folder: &Path, replace| Ask::Export {
        job,
        profile: ExportProfile::Unity,
        folder: folder.into(),
        movements: Vec::new(),
        replace,
    };
    let result = finished(&agent, id).await;
    assert_eq!(result.status, JobStatus::Succeeded, "{:?}", result.error);
    let answer = agent.ask(export(id, games.path(), false)).await;
    let Ok(Answer::Exported(Export::Done { files, .. })) = &answer else { panic!("{answer:?}") };
    assert!(!files.is_empty() && files.iter().all(|file| file.is_file()));
    let again = agent.ask(export(id, games.path(), false)).await;
    assert!(matches!(again, Ok(Answer::Exported(Export::Exists(_)))), "{again:?}");
    let missing = agent.ask(export(999, games.path(), false)).await;
    assert!(matches!(missing, Ok(Answer::Exported(Export::Failed(_)))), "{missing:?}");
    let relative = agent.ask(export(id, Path::new("games"), false)).await;
    assert!(relative.unwrap_err().contains("complete path"));

    let is_ours = |e: &Event| matches!(e, Event::Exported { .. } | Event::Settings(_));
    let own = app.enqueue("own").await;
    app.finished(own).await;
    assert!(!app.seen.iter().any(is_ours));
    app.shutdown().await;
    let settings = Store::open(&project.paths.database_file()).unwrap().settings().unwrap();
    assert_eq!(settings, Settings::default());
}

#[tokio::test]
async fn an_agent_opens_the_library_and_another_one_joins() {
    let project = Project::new();
    let (one, two) = (library(&project), library(&project));
    assert!(!overview(&one).await.app_is_open);
    assert!(!overview(&two).await.app_is_open);
    sleep(Duration::from_millis(300)).await;
    assert_eq!(engine_starts(&project), 0, "nothing needs the engine yet");

    let id = submit(&two, &["a"]).await[0];
    let done = finished(&one, id).await;
    assert_eq!(done.status, JobStatus::Succeeded);
    assert!(project.paths.library().join(&done.outputs[0]).is_file());
    let pid = project.engine_pid();
    two.close().await;
    assert!(is_running(pid), "the other one has the library open");
    one.close().await;
    assert!(!is_running(pid) && is_free(&project) && !project.paths.socket_file().exists());
}

#[tokio::test]
async fn an_idle_agent_closes_the_library_and_opens_it_again() {
    let project = Project::new();
    let options = Options { agents_idle: Duration::from_millis(400), ..fast_options() };
    let agent = Library::new(project.paths.clone(), options);
    let id = submit(&agent, &["patient"]).await[0];
    working(&agent, id).await;
    let pid = project.engine_pid();
    sleep(Duration::from_millis(1000)).await;
    assert!(is_running(pid), "a running job keeps it open without any question");
    go_on(&project);
    until("closing", || is_free(&project)).await;
    assert!(!is_running(pid) && !project.paths.socket_file().exists());

    assert_eq!(finished(&agent, id).await.status, JobStatus::Succeeded);
    assert_eq!(engine_starts(&project), 1);
    agent.close().await;
}

#[tokio::test]
async fn the_app_takes_over_and_the_running_job_runs_again() {
    let project = Project::new();
    project.change_settings(|s| s.start_engine_on_launch = false);
    let (host, client) = (library(&project), library(&project));
    let first = submit(&host, &["patient", "b"]).await;
    let last = submit(&client, &["c"]).await[0];
    working(&client, first[0]).await;
    let pid = project.engine_pid();

    let mut app = Backend::start(&project);
    let snapshot = app.snapshot().await;
    assert!(!is_running(pid), "there is only one engine");
    assert_eq!(snapshot.engine, EngineState::Stopped);
    let waiting: Vec<_> = snapshot.jobs.iter().map(|job| (job.id, job.status)).collect();
    assert_eq!(waiting, [first[0], first[1], last].map(|id| (id, JobStatus::Queued)));
    go_on(&project);
    for (agent, id) in [(&host, first[0]), (&host, first[1]), (&client, last)] {
        assert_eq!(finished(agent, id).await.status, JobStatus::Succeeded);
    }
    assert!(overview(&host).await.app_is_open && overview(&client).await.app_is_open);
    let requests = project.requests();
    let count = |start: &str| requests.iter().filter(|r| r.starts_with(start)).count();
    assert_eq!((count("prompt patient"), count("prompt b"), count("prompt c")), (2, 1, 1));

    app.shutdown().await;
    assert!(!overview(&host).await.app_is_open, "the agent can open it again at once");
    host.close().await;
    client.close().await;
}

#[tokio::test]
async fn a_cancelled_job_stays_cancelled_when_the_app_takes_over() {
    let project = Project::new();
    let agent = library(&project);
    let id = submit(&agent, &["stubborn"]).await[0];
    working(&agent, id).await;
    agent.ask(Ask::Cancel(id)).await.unwrap();
    let mut app = Backend::start(&project);
    assert_eq!(app.snapshot().await.jobs[0].status, JobStatus::Cancelled);
    app.shutdown().await;
}

#[tokio::test]
async fn another_agent_goes_on_when_the_first_one_leaves() {
    let project = Project::new();
    let (host, client) = (library(&project), library(&project));
    overview(&host).await;
    let id = submit(&client, &["patient"]).await[0];
    working(&client, id).await;
    let pid = project.engine_pid();
    host.close().await;
    assert!(!is_running(pid));
    go_on(&project);
    assert_eq!(finished(&client, id).await.status, JobStatus::Succeeded);
    client.close().await;
}

#[tokio::test]
async fn dropping_the_library_closes_it() {
    let project = Project::new();
    let agent = library(&project);
    let id = submit(&agent, &["slow"]).await[0];
    working(&agent, id).await;
    let pid = project.engine_pid();
    let copy = agent.clone();
    drop(agent);
    overview(&copy).await;
    drop(copy);
    until("closing", || is_free(&project)).await;
    assert!(!is_running(pid));
}

#[tokio::test]
async fn questions_after_closing_are_refused() {
    let project = Project::new();
    let agent = library(&project);
    let copy = agent.clone();
    overview(&agent).await;
    agent.close().await;
    assert!(copy.ask(Ask::Overview).await.unwrap_err().contains("closed"));
    assert!(is_free(&project));
}

/// Otherwise an agent could be faster than an app that has just asked for the library.
#[tokio::test]
async fn agents_let_a_waiting_app_go_first() {
    let project = Project::new();
    let turn = std::fs::File::create(project.paths.turn_file()).unwrap();
    turn.lock().unwrap();
    let agent = library(&project);
    let question = agent.clone();
    let asked = tokio::spawn(async move { overview(&question).await });
    sleep(Duration::from_millis(300)).await;
    assert!(is_free(&project) && !asked.is_finished());
    turn.unlock().unwrap();
    assert!(!asked.await.unwrap().app_is_open);
    agent.close().await;
}

/// Not a test. `a_killed_host_is_replaced` runs it in a process of its own.
#[tokio::test]
#[ignore = "only used by another test"]
async fn host_process() {
    let Some(root) = std::env::var_os("LOCALPIPE_TEST_ROOT") else { return };
    let agent = Library::new(ProjectPaths::new(root), fast_options());
    let id = submit(&agent, &["patient", "b"]).await[0];
    working(&agent, id).await;
    println!("working");
    sleep(PATIENCE).await;
}

#[tokio::test]
async fn a_killed_host_is_replaced() {
    let project = Project::new();
    let mut host = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "host_process", "--ignored", "--nocapture"])
        .env("LOCALPIPE_TEST_ROOT", project.paths.root())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(host.stdout.take().unwrap()).lines();
    // The test runner may have written the name of the test on the same line.
    assert!(lines.any(|line| line.unwrap().ends_with("working")));
    let agent = library(&project);
    assert_eq!(overview(&agent).await.active.len(), 2);
    let pid = project.engine_pid();

    let question = agent.clone();
    let asked = tokio::spawn(async move { submit(&question, &["c"]).await[0] });
    host.kill().unwrap();
    host.wait().unwrap();
    until("the end of the engine", || !is_running(pid)).await;
    let id = asked.await.unwrap();
    assert_eq!(finished(&agent, id).await.status, JobStatus::Succeeded);
    let all = Store::open(&project.paths.database_file()).unwrap().jobs().unwrap();
    let mut all: Vec<_> = all.iter().map(|job| (job.spec.title.as_str(), job.status)).collect();
    all.sort_by_key(|(title, _)| *title);
    let done = JobStatus::Succeeded;
    assert_eq!(all, [("b", done), ("c", done), ("patient", JobStatus::Interrupted)]);
    agent.close().await;
}

/// The host dies after it has added the jobs and before it has said so.
#[tokio::test]
async fn jobs_are_not_added_twice_if_the_answer_is_lost() {
    let project = Project::new();
    let paths = &project.paths;
    let lock = std::fs::File::create(paths.lock_file()).unwrap();
    lock.lock().unwrap();
    let listener = UnixListener::bind(paths.socket_file()).unwrap();
    let database = paths.database_file();
    let dying = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut line = String::new();
        BufReader::new(&stream).read_line(&mut line).unwrap();
        let Question { ticket, ask } = serde_json::from_str(&line).unwrap();
        let Ask::Submit(specs) = ask else { panic!("{ask:?}") };
        let added = Store::open(&database).unwrap().submit(&ticket, &specs).unwrap();
        drop((listener, lock));
        let Submitted::New(jobs) = added else { panic!("{added:?}") };
        jobs.iter().map(|job| job.id).collect::<Vec<_>>()
    });
    let agent = library(&project);
    let ids = submit(&agent, &["a", "b"]).await;
    assert_eq!(ids, dying.join().unwrap());
    finished(&agent, ids[1]).await;
    assert_eq!(jobs(&agent, Ask::Results { limit: 9 }).await.len(), 2);
    agent.close().await;
}

/// The app itself listens for agents on other computers.
#[tokio::test]
async fn a_guest_asks_the_app_but_never_opens_the_library() {
    let project = Project::new();
    let options = Options { answer_limit: Duration::from_millis(300), ..fast_options() };
    let guest = Library::guest(project.paths.clone(), options);
    assert!(guest.ask(Ask::Overview).await.is_err());
    assert!(is_free(&project) && !project.paths.database_file().exists());

    let app = Backend::ready(&project).await;
    let id = submit(&guest, &["a"]).await[0];
    assert_eq!(finished(&guest, id).await.status, JobStatus::Succeeded);
    app.shutdown().await;
    assert!(guest.ask(Ask::Overview).await.is_err());
    assert!(is_free(&project));
}

#[tokio::test]
async fn agents_can_be_switched_off() {
    let project = Project::new();
    project.change_settings(|s| s.agents = false);
    let store = Store::open(&project.paths.database_file()).unwrap();
    store.enqueue(&spec("of the user")).unwrap();
    drop(store);
    let agent = library(&project);
    for ask in [Ask::Overview, Ask::Submit(vec![spec("a")]), Ask::Results { limit: 1 }] {
        assert!(agent.ask(ask).await.unwrap_err().contains("Settings page"));
        until("closing", || is_free(&project)).await;
    }
    assert_eq!(engine_starts(&project), 0);

    let mut app = Backend::ready(&project).await;
    assert!(agent.ask(Ask::Overview).await.unwrap_err().contains("Settings page"));
    app.send(Command::UpdateSettings(Settings::default()));
    app.wait(|e| matches!(e, Event::Settings(_)).then_some(())).await;
    let about = overview(&agent).await;
    assert!(about.app_is_open);
    app.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn broken_input_does_not_disturb_the_host() {
    let project = Project::new();
    let app = Backend::ready(&project).await;
    let paths = &project.paths;
    let mode = std::fs::metadata(paths.socket_file()).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);

    let good = serde_json::to_vec(&Question { ticket: "t".into(), ask: Ask::Overview }).unwrap();
    let long = vec![b'a'; (1 << 20) + 1];
    let unknown = br#"{"ticket": "t", "ask": "delete_everything"}"#;
    let answers = say(paths, &[b"", b"{broken", b"\xff\xfe", unknown, &long, &good]);
    let (last, refused) = answers.split_last().unwrap();
    assert!(refused.iter().all(|a| matches!(a, Answer::Refused(_))), "{refused:?}");
    assert!(matches!(last, Answer::Overview(_)));

    // The same ticket gets the same answer.
    let ask = Ask::Submit(vec![spec("patient")]);
    let add = serde_json::to_vec(&Question { ticket: "u".into(), ask }).unwrap();
    let answers = say(paths, &[&add, &add]);
    assert!(matches!(&answers[0], Answer::Submitted(ids) if ids.len() == 1));
    assert_eq!(answers[0], answers[1]);
    assert_eq!(say(paths, &[&add])[0], answers[0]);

    // Clients that leave in the middle of a line, before the answer, or never say anything.
    for piece in [&good[..5], &[&good[..], b"\n"].concat()] {
        UnixStream::connect(paths.socket_file()).unwrap().write_all(piece).unwrap();
    }
    let _silent = UnixStream::connect(paths.socket_file()).unwrap();
    assert_eq!(overview(&library(&project)).await.active.len(), 1);
    app.shutdown().await;
}

#[tokio::test]
async fn a_second_app_is_refused_while_agents_are_connected() {
    let project = Project::new();
    let app = Backend::ready(&project).await;
    let agent = library(&project);
    overview(&agent).await;
    let mut second = Backend::start(&project);
    let EngineState::Failed { message, .. } = second.snapshot().await.engine else { panic!() };
    assert_eq!(message, "localpipe is already running. Close the other window first.");
    second.shutdown().await;
    assert!(overview(&agent).await.app_is_open);
    app.shutdown().await;
}

#[tokio::test]
async fn a_program_that_does_not_answer_is_reported() {
    let project = Project::new();
    let lock = std::fs::File::create(project.paths.lock_file()).unwrap();
    lock.lock().unwrap();
    let limit = Duration::from_millis(200);
    let options = Options { hand_over_limit: limit, answer_limit: limit, ..fast_options() };
    let agent = Library::new(project.paths.clone(), options.clone());
    assert!(agent.ask(Ask::Overview).await.unwrap_err().contains("does not answer"));
    let mut app = Backend::start_with(&project, options.clone());
    let engine = app.snapshot().await.engine;
    assert!(matches!(engine, EngineState::Failed { message, .. } if message.contains("already")));
    app.shutdown().await;

    // It can be closed while it is still waiting for the library.
    let patient = Options { hand_over_limit: PATIENCE, ..options };
    let app = Backend::start_with(&project, patient);
    sleep(Duration::from_millis(100)).await;
    assert_eq!(app.shutdown().await, []);
}

#[tokio::test]
async fn a_library_that_cannot_be_opened_is_explained_each_time() {
    let project = Project::new();
    let catalog = std::fs::read(project.paths.catalog_file()).unwrap();
    std::fs::write(project.paths.catalog_file(), "{broken").unwrap();
    let agent = library(&project);
    assert!(agent.ask(Ask::Overview).await.unwrap_err().contains("model list"));
    until("closing", || is_free(&project)).await;
    std::fs::write(project.paths.catalog_file(), catalog).unwrap();
    overview(&agent).await;
    agent.close().await;
}

/// Agents come and go, and the app is opened and closed, all at the same time.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn no_job_is_lost_or_doubled_in_a_crowd() {
    let project = Project::new();
    let agents: Vec<_> = (0..4)
        .map(|agent| {
            let library = library(&project);
            tokio::spawn(async move {
                let mut ids = vec![];
                for number in 0..5 {
                    let id = submit(&library, &[&format!("{agent}-{number}")]).await[0];
                    assert_eq!(finished(&library, id).await.status, JobStatus::Succeeded);
                    ids.push(id);
                }
                library.close().await;
                ids
            })
        })
        .collect();
    for _ in 0..3 {
        let mut app = Backend::start(&project);
        let engine = app.snapshot().await.engine;
        assert!(!matches!(engine, EngineState::Failed { .. }), "{engine:?}");
        app.engine(EngineState::Ready).await;
        // Closing the app during a job would interrupt it, which is not what this is about.
        let idle = |jobs: &[Job]| jobs.iter().all(|job| job.status != JobStatus::Running);
        let store = Store::open(&project.paths.database_file()).unwrap();
        until("a break", || idle(&store.jobs().unwrap())).await;
        app.send(Command::HandOver);
        app.ended().await;
    }
    let mut ids = vec![];
    for agent in agents {
        ids.extend(timeout(PATIENCE * 3, agent).await.expect("the agents finish").unwrap());
    }
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 20);
    let all = Store::open(&project.paths.database_file()).unwrap().jobs().unwrap();
    assert_eq!(all.len(), 20);
    assert!(is_free(&project));
}

/// A backend that knows neither handing over nor agents, and that takes its time to end.
#[tokio::test]
async fn a_simulated_backend_can_be_used() {
    let project = Project::new();
    let running = Arc::new(AtomicUsize::new(0));
    let count = running.clone();
    let agent = Library::with_backend(project.paths.clone(), fast_options(), move |mut link| {
        let count = count.clone();
        async move {
            count.fetch_add(1, Ordering::SeqCst);
            let snapshot = lp_core::api::Snapshot {
                engine: EngineState::NotInstalled,
                setup: lp_core::api::SetupState::Idle,
                jobs: vec![],
                models: vec![],
                settings: Settings::default(),
                vram: None,
                addons: vec![],
                hosts: vec![],
                trainings: vec![],
                tools: false,
            };
            link.events.send(Event::Snapshot(Box::new(snapshot))).unwrap();
            while link.commands.recv().await.is_some() {}
            sleep(Duration::from_millis(300)).await;
            count.fetch_sub(1, Ordering::SeqCst);
        }
    });
    let about = overview(&agent).await;
    assert!(!about.engine_installed && about.models.is_empty());
    let error = agent.ask(Ask::Submit(vec![spec("a")])).await.unwrap_err();
    assert!(error.contains("several times"), "{error}");
    assert_eq!(running.load(Ordering::SeqCst), 1);
    let mut app = Backend::start(&project);
    app.snapshot().await;
    assert_eq!(running.load(Ordering::SeqCst), 0, "the library is only free after the end");
    app.shutdown().await;

    overview(&agent).await;
    assert_eq!(running.load(Ordering::SeqCst), 1);
    let closing = tokio::spawn(agent.close());
    until("closing", || is_free(&project)).await;
    assert_eq!(running.load(Ordering::SeqCst), 0);
    closing.await.unwrap();
}
