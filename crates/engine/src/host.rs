//! Has the library open: holds its lock, runs the backend and answers MCP servers.
//!
//! The app and an MCP server do this in the same way. The differences are that an app has a UI and
//! keeps the library, while an MCP server closes it when it is idle or when the app wants it.

use std::future::pending;
use std::pin::pin;
use std::time::Duration;

use lp_core::ProjectPaths;
use lp_core::agent::{Answer, Ask, Question};
use lp_core::api::{BackendLink, Command, Event, Reply, link};
use tokio::net::UnixStream;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinSet;
use tokio::time::{Instant, sleep, sleep_until, timeout, timeout_at};

use crate::backend::{self, Launch};
use crate::desk::{ALREADY_RUNNING, Desk};
use crate::lock::Lock;
use crate::process::stop_requested;
use crate::socket::{self, Door, Incoming};
use crate::{Options, agent};

/// Time between two attempts to get the lock.
pub const RETRY: Duration = Duration::from_millis(50);
/// For the last answers, after the library is closed.
const DELIVERY: Duration = Duration::from_secs(1);

pub struct Host {
    pub lock: Lock,
    pub door: Option<Door>,
    /// The UI's end of the app. None in an MCP server.
    pub ui: Option<BackendLink>,
    pub questions: mpsc::UnboundedSender<Incoming>,
    pub incoming: mpsc::UnboundedReceiver<Incoming>,
    /// Closes the library, also when the sender is gone.
    pub stop: watch::Receiver<bool>,
    pub idle_limit: Duration,
}

/// Opens the library for the app and runs until the UI ends.
pub async fn run_app(paths: ProjectPaths, mut link: BackendLink, options: Options) {
    let mut early = vec![];
    let opened = tokio::select! {
        // A free library is opened in any case, which also ends what a crash left behind.
        biased;
        opened = take_library(&paths, options.hand_over_limit) => opened,
        () = collect(&mut link.commands, &mut early) => return,
    };
    let (lock, launch) = match opened {
        Ok(opened) => opened,
        Err(message) => return backend::fail(link, message).await,
    };
    let door = Door::open(&paths)
        .inspect_err(|e| tracing::warn!("agents cannot use localpipe, no socket: {e}"))
        .ok();
    let (questions, incoming) = mpsc::unbounded_channel();
    let (_stop, stop) = watch::channel(false);
    let idle_limit = options.agents_idle;
    let host = Host { lock, door, ui: Some(link), questions, incoming, stop, idle_limit };
    host.run(early, |link| backend::run(paths, link, options, launch)).await;
}

/// Keeps the commands that come before the library is open. Returns when the UI ends.
async fn collect(commands: &mut mpsc::UnboundedReceiver<Command>, early: &mut Vec<Command>) {
    while let Some(command) = commands.recv().await {
        if command == Command::Shutdown {
            return;
        }
        early.push(command);
    }
}

/// Takes the library for the app. An MCP server that has it is asked to close it.
async fn take_library(paths: &ProjectPaths, limit: Duration) -> Result<(Lock, Launch), String> {
    let end = Instant::now() + limit;
    let mut launch = Launch::App;
    let mut turn = None;
    loop {
        if turn.is_none() {
            turn = Lock::turn(paths)?;
        }
        if turn.is_some() {
            if let Some(lock) = Lock::library(paths)? {
                return Ok((lock, launch));
            }
            if let Ok(stream) = socket::connect(paths).await {
                let question = Question { ticket: agent::new_ticket(), ask: Ask::GiveWay };
                match timeout_at(end, socket::ask(stream, &question)).await {
                    Ok(Some(Answer::Refused(_))) => return Err(ALREADY_RUNNING.into()),
                    // Also if it went away without an answer.
                    _ => launch = Launch::AppContinues,
                }
            }
        }
        if Instant::now() >= end {
            return Err(ALREADY_RUNNING.into());
        }
        sleep(RETRY).await;
    }
}

impl Host {
    /// Returns when the library is closed and no process is left.
    pub async fn run<F: Future<Output = ()>>(
        self,
        early: Vec<Command>,
        start: impl FnOnce(BackendLink) -> F,
    ) {
        let Self { lock, door, mut ui, questions, mut incoming, mut stop, idle_limit } = self;
        let (inner, backend_link) = link();
        let mut events = inner.events;
        let mut backend = pin!(start(backend_link));
        let mut desk = Desk::new(inner.commands, ui.is_some());
        for command in early {
            let _ = desk.commands.send(command);
        }
        let mut connections = JoinSet::new();
        let (closing, is_closing) = watch::channel(false);
        let mut wants_library: Option<Reply> = None;
        let mut used = Instant::now();
        let mut was_asked = false;
        let mut has_ended = false;
        let is_app = ui.is_some();
        let forward = |ui: &Option<BackendLink>, event: Event| {
            if let Some(ui) = ui {
                let _ = ui.events.send(event);
            }
        };

        loop {
            // Whoever is refused everything does not need the library to stay open.
            let is_useless = was_asked && desk.is_useless();
            let idle_at = if is_useless { used } else { used + idle_limit };
            tokio::select! {
                () = &mut backend => {
                    has_ended = true;
                    break;
                }
                Some(event) = events.recv() => {
                    desk.event(&event);
                    forward(&ui, event);
                    if desk.is_busy() {
                        used = Instant::now();
                    }
                }
                command = next_command(&mut ui) => match command {
                    Some(command) => {
                        let is_last = matches!(command, Command::Shutdown | Command::HandOver);
                        let _ = desk.commands.send(command);
                        if is_last {
                            break;
                        }
                    }
                    None => break,
                },
                Some(question) = incoming.recv() => {
                    // What an earlier answer has promised is already here.
                    while let Ok(event) = events.try_recv() {
                        desk.event(&event);
                        forward(&ui, event);
                    }
                    if question.question.ask == Ask::GiveWay {
                        if is_app {
                            question.reply.send(Answer::Refused(ALREADY_RUNNING.into()));
                            continue;
                        }
                        wants_library = Some(question.reply);
                        break;
                    }
                    desk.ask(question);
                    (used, was_asked) = (Instant::now(), true);
                }
                stream = next_connection(door.as_ref()) => {
                    let serve = socket::serve(stream, questions.clone(), is_closing.clone());
                    connections.spawn(serve);
                }
                Some(_) = connections.join_next() => {}
                () = sleep_until(idle_at), if !is_app => {
                    if !desk.is_busy() {
                        break;
                    }
                    used = Instant::now();
                }
                () = stop_requested(&mut stop), if !is_app => break,
            }
        }

        // From here on, nobody gets an answer except from the backend. They ask the next program.
        drop(door);
        drop(incoming);
        closing.send_replace(true);
        if !is_app {
            let _ = desk.commands.send(Command::HandOver);
        }
        // Ends a backend that does not know the command.
        drop(desk);
        while !has_ended {
            tokio::select! {
                Some(event) = events.recv() => forward(&ui, event),
                () = &mut backend => has_ended = true,
            }
        }
        while let Ok(event) = events.try_recv() {
            forward(&ui, event);
        }
        drop(lock);
        if let Some(reply) = wants_library {
            reply.send(Answer::Done);
        }
        let deliver = async { while connections.join_next().await.is_some() {} };
        let _ = timeout(DELIVERY, deliver).await;
    }
}

async fn next_command(ui: &mut Option<BackendLink>) -> Option<Command> {
    match ui {
        Some(ui) => ui.commands.recv().await,
        None => pending().await,
    }
}

async fn next_connection(door: Option<&Door>) -> UnixStream {
    match door {
        Some(door) => door.accept().await,
        None => pending().await,
    }
}
