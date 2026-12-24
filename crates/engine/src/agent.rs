//! The library for the MCP server: asks the program that has it open, or opens it itself.

use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use lp_core::ProjectPaths;
use lp_core::agent::{Answer, Ask, Question};
use lp_core::api::{BackendLink, Reply};
use tokio::net::UnixStream;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep, timeout};

use crate::Options;
use crate::backend::{self, Launch};
use crate::host::{Host, RETRY};
use crate::lock::Lock;
use crate::socket::{self, Door, Incoming};

/// A question is asked this often if every program goes away without an answer.
const ATTEMPTS: u32 = 5;
const CLOSED: &str = "The connection to localpipe is already closed.";

type Backend = Pin<Box<dyn Future<Output = ()> + Send>>;

/// The library as an MCP server sees it. Clones share everything.
///
/// Whoever has the library open answers: the app, another MCP server, or this program itself, which
/// opens it if nobody else has it. It closes it again when it is idle or when the app wants it. All
/// of that happens inside [`ask`](Self::ask), which only takes longer then.
#[derive(Clone)]
pub struct Library(Arc<Shared>);

struct Shared {
    paths: ProjectPaths,
    options: Options,
    /// None if this program never opens the library.
    start: Option<Arc<dyn Fn(BackendLink) -> Backend + Send + Sync>>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    is_closed: bool,
    /// Set if this program had the library open at some time, and maybe still has.
    host: Option<Hosting>,
}

struct Hosting {
    questions: mpsc::UnboundedSender<Incoming>,
    stop: watch::Sender<bool>,
    task: JoinHandle<()>,
}

enum Way {
    /// This program has the library open.
    Here(mpsc::UnboundedSender<Incoming>),
    Socket(UnixStream),
}

impl Library {
    /// Opens nothing yet. The first question does.
    pub fn new(paths: ProjectPaths, options: Options) -> Self {
        let (of_backend, with) = (paths.clone(), options.clone());
        Self::with_backend(paths, options, move |link| {
            backend::run(of_backend.clone(), link, with.clone(), Launch::Agents)
        })
    }

    /// Only asks others, and never opens the library. For the program that has it open already.
    pub fn guest(paths: ProjectPaths, options: Options) -> Self {
        Self(Arc::new(Shared { paths, options, start: None, state: Mutex::default() }))
    }

    /// Runs `start` instead of the real backend whenever this program has the library open. Lock
    /// and socket are the real ones.
    pub fn with_backend<F>(
        paths: ProjectPaths,
        options: Options,
        start: impl Fn(BackendLink) -> F + Send + Sync + 'static,
    ) -> Self
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let start = Arc::new(move |link| Box::pin(start(link)) as Backend);
        Self(Arc::new(Shared { paths, options, start: Some(start), state: Mutex::default() }))
    }

    /// The error is a sentence for the user. A question that the host refuses is an error too, so
    /// [`Answer::Refused`] never comes back.
    pub async fn ask(&self, ask: Ask) -> Result<Answer, String> {
        let limit = self.0.options.answer_limit;
        let question = Question { ticket: new_ticket(), ask };
        let mut waiting_since = Instant::now();
        let mut attempts = 0;
        while attempts < ATTEMPTS {
            let Some(way) = self.find().await? else {
                // Somebody is opening or closing the library at the moment.
                if waiting_since.elapsed() > limit {
                    return Err("localpipe is open, but it does not answer. Close it, then ask \
                                again."
                        .into());
                }
                sleep(RETRY).await;
                continue;
            };
            // Writing the files of a large export takes a while.
            let limit = match question.ask {
                Ask::Export { .. } => Duration::MAX,
                _ => limit,
            };
            match timeout(limit, way.ask(&question)).await {
                Ok(Some(Answer::Refused(message))) => return Err(message),
                Ok(Some(answer)) => return Ok(answer),
                // Asking again is safe, see `Question::ticket`.
                Ok(None) => attempts += 1,
                Err(_) => return Err(too_late(&question.ask)),
            }
            waiting_since = Instant::now();
        }
        Err("localpipe has closed several times without an answer. Open localpipe to see what is \
             wrong."
            .into())
    }

    /// Lets go of the library. No process of the engine is left when it returns. A running job goes
    /// back to the front of the queue. Questions that are asked later get an error.
    pub async fn close(self) {
        let host = {
            let mut state = self.0.state();
            state.is_closed = true;
            state.host.take()
        };
        if let Some(host) = host {
            host.stop.send_replace(true);
            if let Err(e) = host.task.await {
                tracing::error!("the library was not closed properly: {e}");
            }
        }
    }

    /// None if somebody has the library but does not answer.
    async fn find(&self) -> Result<Option<Way>, String> {
        if let Some(way) = self.0.state().here()? {
            return Ok(Some(way));
        }
        if let Ok(stream) = socket::connect(&self.0.paths).await {
            return Ok(Some(Way::Socket(stream)));
        }
        let mut state = self.0.state();
        // Another question may have opened it in the meantime.
        if let Some(way) = state.here()? {
            return Ok(Some(way));
        }
        state.host = match self.0.open()? {
            Some(host) => Some(host),
            None => return Ok(None),
        };
        state.here()
    }
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Opens the library. None if somebody else has it or is about to take it.
    fn open(&self) -> Result<Option<Hosting>, String> {
        let Some(start) = self.start.clone() else { return Ok(None) };
        let Some(_turn) = Lock::turn(&self.paths)? else { return Ok(None) };
        let Some(lock) = Lock::library(&self.paths)? else { return Ok(None) };
        // Without it, the app could not ask for the library.
        let door = Door::open(&self.paths).map_err(|e| {
            let folder = self.paths.runtime();
            format!(
                "Agents cannot use localpipe, no socket can be made in {}: {e}",
                folder.display()
            )
        })?;
        let (questions, incoming) = mpsc::unbounded_channel();
        let (stop, stopped) = watch::channel(false);
        let host = Host {
            lock,
            door: Some(door),
            ui: None,
            questions: questions.clone(),
            incoming,
            stop: stopped,
            idle_limit: self.options.agents_idle,
        };
        let task = tokio::spawn(host.run(vec![], move |link| start(link)));
        Ok(Some(Hosting { questions, stop, task }))
    }
}

impl State {
    fn here(&self) -> Result<Option<Way>, String> {
        if self.is_closed {
            return Err(CLOSED.into());
        }
        // A host that is closing takes no more questions.
        let open = self.host.as_ref().filter(|host| !host.questions.is_closed());
        Ok(open.map(|host| Way::Here(host.questions.clone())))
    }
}

impl Way {
    /// None if the host went away before it answered.
    async fn ask(self, question: &Question) -> Option<Answer> {
        match self {
            Self::Here(questions) => {
                let (reply, answer) = Reply::new();
                questions.send(Incoming { question: question.clone(), reply }).ok()?;
                answer.await.ok()
            }
            Self::Socket(stream) => socket::ask(stream, question).await,
        }
    }
}

fn too_late(ask: &Ask) -> String {
    let text = "localpipe does not answer.";
    match ask {
        Ask::Submit(_) => format!("{text} The jobs may be in its queue, so look there first."),
        _ => format!("{text} Try again in a moment."),
    }
}

/// Different for every question on this computer.
pub fn new_ticket() -> String {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let time = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_nanos());
    format!("{}-{time}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed))
}
