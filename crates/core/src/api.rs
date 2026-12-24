//! The only interface between the UI and the engine side.
//!
//! The UI sends [`Command`]s and never waits for a reply. The backend answers with [`Event`]s,
//! starting with exactly one [`Event::Snapshot`]. The backend owns the database.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, Weak};

use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, oneshot};

use crate::agent::Answer;
use crate::online::{OnlineCursor, OnlinePage, OnlineQuery};
use crate::training::Stage;
use crate::{
    Addon, AddonKind, AddonSource, ExportProfile, HostInfo, Job, JobId, JobSpec, OnlineModel,
    Secret, Settings, Training, TrainingId,
};

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Enqueue(JobSpec),
    /// Cancels a queued or running job.
    Cancel(JobId),
    /// Puts a job that did not succeed back at the end of the queue.
    Retry {
        job: JobId,
        low_memory: bool,
    },
    /// Takes a finished job out of the queue. If it has images, they stay in the library.
    Remove(JobId),
    ClearFinished,
    SetFavourite {
        job: JobId,
        favourite: bool,
    },
    /// Deletes finished jobs together with their images.
    DeleteResults(Vec<JobId>),
    /// Writes the result of one of the [`TOOL_JOBS`](crate::asset::TOOL_JOBS) in the form that a
    /// game engine expects, into a new folder below `folder`. Answered with [`Event::Exported`].
    Export {
        job: JobId,
        profile: ExportProfile,
        folder: PathBuf,
        /// Ids of [`Movement`](crate::Movement)s that a character gets. Others ignore them.
        movements: Vec<String>,
        /// Replace the files of an earlier export.
        replace: bool,
    },
    /// Puts the jobs of an agent into the queue, all or none. Answered with [`Answer::Submitted`],
    /// after the events of the new jobs. A ticket that was used before adds nothing and gets the
    /// same answer again.
    Submit {
        ticket: String,
        specs: Vec<JobSpec>,
        reply: Reply,
    },
    /// Like `Export`, but for an agent: answered with [`Answer::Exported`] instead of an event, and
    /// the user's own choice of folder and game engine stays as it is.
    ExportForAgent {
        job: JobId,
        profile: ExportProfile,
        folder: PathBuf,
        movements: Vec<String>,
        replace: bool,
        reply: Reply,
    },

    StartEngine,
    StopEngine,
    RestartEngine,
    /// Unloads models from VRAM without stopping the engine.
    FreeVram,

    /// Runs `scripts/setup.sh`.
    RunSetup,
    CancelSetup,

    DownloadModel(String),
    /// Keeps the partial file, so a later download resumes.
    PauseDownload(String),
    /// Deletes the model's files, except those shared with another installed model.
    DeleteModel(String),

    /// Looks for files that were added or removed by hand.
    RescanAddons,
    /// Copies a `.safetensors` file into the models folder, then identifies it.
    ImportAddon {
        kind: AddonKind,
        source: PathBuf,
    },
    /// Looks the file up by its SHA-256 on the enabled hosts.
    IdentifyAddon {
        kind: AddonKind,
        file: String,
    },
    /// Saves the fields a user can change: name, family, trigger words, tags, favourite, strength.
    UpdateAddon(Addon),
    DeleteAddon {
        kind: AddonKind,
        file: String,
    },

    /// Adds a training, if its id is 0, or takes over what the user has changed. Which stages there
    /// are and which were kept is decided by the backend. Answered with [`Event::Training`].
    ///
    /// Everything else about a training is done with jobs: see [`Training::describe`],
    /// [`Training::train`] and [`Training::test`]. A run is paused with `Cancel` and continued with
    /// `Retry`. Test pictures of a finished run are ordered by the backend.
    SaveTraining(Training),
    /// Deletes it with its runs, stages and test pictures. LoRAs that were kept stay.
    DeleteTraining(TrainingId),
    /// Copies a stage into the user's LoRAs, with the name and trigger word of the training.
    /// `preview` is a test picture, relative to the library.
    KeepStage {
        training: TrainingId,
        stage: Stage,
        preview: Option<PathBuf>,
    },

    /// Answered with [`Event::Online`] and the same number. A newer search replaces an older one.
    SearchOnline {
        request: u64,
        query: OnlineQuery,
        /// Continues an earlier page.
        cursor: Option<OnlineCursor>,
    },
    /// Finds the model behind a link that the user pasted. Answered like a search.
    OpenLink {
        request: u64,
        link: String,
    },
    /// Loads a preview picture from an [`OnlinePage`]. Answered with [`Event::OnlineImage`].
    LoadOnlineImage(String),
    /// Downloads one version of a model from a search result, or continues a paused download.
    DownloadAddon {
        model: Box<OnlineModel>,
        version: u64,
    },
    /// Keeps the partial file.
    PauseAddon(AddonSource),
    /// Deletes the partial file.
    CancelAddon(AddonSource),

    /// Checks that the host answers like Civitai before adding it. Answered with
    /// [`Event::HostChecked`].
    AddHost {
        host: String,
        key: Option<Secret>,
    },
    RemoveHost(String),
    /// `None` deletes the key.
    SetHostKey {
        host: String,
        key: Option<Secret>,
    },

    /// Hosts can only be switched on and off here, not added or removed.
    UpdateSettings(Settings),
    /// Stops all work and child processes, then closes the event channel.
    Shutdown,
    /// Like `Shutdown`, but a running job goes back to the front of the queue, for the next program
    /// that opens the library.
    HandOver,
}

/// Takes the answer to one question of an agent. The agent asks again if it is dropped unused.
#[derive(Debug, Clone)]
pub struct Reply(Arc<Mutex<Option<oneshot::Sender<Answer>>>>);

impl Reply {
    pub fn new() -> (Self, oneshot::Receiver<Answer>) {
        let (sender, answer) = oneshot::channel();
        (Self(Arc::new(Mutex::new(Some(sender)))), answer)
    }

    /// Only the first answer counts.
    pub fn send(&self, answer: Answer) {
        let sender = self.0.lock().ok().and_then(|mut sender| sender.take());
        if let Some(sender) = sender {
            // The agent may be gone.
            let _ = sender.send(answer);
        }
    }

    pub fn pending(&self) -> Pending {
        Pending(Arc::downgrade(&self.0))
    }
}

/// Tells whether a question is still open, without keeping it open.
#[derive(Debug)]
pub struct Pending(Weak<Mutex<Option<oneshot::Sender<Answer>>>>);

impl Pending {
    pub fn is_open(&self) -> bool {
        let is_waiting = |sender: &Option<oneshot::Sender<Answer>>| {
            sender.as_ref().is_some_and(|sender| !sender.is_closed())
        };
        self.0.upgrade().is_some_and(|reply| reply.lock().is_ok_and(|s| is_waiting(&s)))
    }
}

/// Two are equal if they answer the same question.
impl PartialEq for Reply {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Snapshot(Box<Snapshot>),
    Engine(EngineState),
    Setup(SetupState),
    /// One line of setup output.
    SetupLog(String),
    /// Added or changed.
    Job(Job),
    JobRemoved(JobId),
    Progress(Progress),
    /// Encoded JPEG or PNG of the unfinished image.
    Preview {
        job: JobId,
        image: Arc<[u8]>,
    },
    Model {
        id: String,
        state: ModelState,
    },
    Vram(VramUsage),
    /// Whether the tools for 3D models are installed. Sent after a setup.
    Tools(bool),
    Exported {
        job: JobId,
        profile: ExportProfile,
        result: Export,
    },
    Settings(Settings),
    /// Added or changed.
    Addon(Addon),
    AddonRemoved {
        kind: AddonKind,
        file: String,
    },
    /// Added or changed.
    Training(Training),
    TrainingRemoved(TrainingId),
    /// The state of a download from a search result. [`ModelState::Missing`] after a cancel.
    AddonDownload {
        source: AddonSource,
        state: ModelState,
    },
    Online {
        request: u64,
        /// The error is a sentence for the user.
        result: Result<OnlinePage, String>,
    },
    OnlineImage {
        url: String,
        /// Encoded picture, or `None` if it could not be loaded.
        image: Option<Arc<[u8]>>,
    },
    Hosts(Vec<HostInfo>),
    HostChecked {
        host: String,
        /// The error is a sentence for the user.
        result: Result<(), String>,
    },
    Notice(Notice),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    pub engine: EngineState,
    pub setup: SetupState,
    /// Queue order: running, queued, then finished with the newest first. Includes the library.
    pub jobs: Vec<Job>,
    /// Catalogue order.
    pub models: Vec<(String, ModelState)>,
    pub settings: Settings,
    pub vram: Option<VramUsage>,
    pub addons: Vec<Addon>,
    pub hosts: Vec<HostInfo>,
    /// Newest first.
    pub trainings: Vec<Training>,
    /// Whether the tools for 3D models are installed. The setup installs them.
    pub tools: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Export {
    /// The files, all in this folder or below it.
    Done { folder: PathBuf, files: Vec<PathBuf> },
    /// There is an earlier export in this folder. Nothing was changed.
    Exists(PathBuf),
    /// A sentence for the user.
    Failed(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum EngineState {
    /// Setup has not completed yet.
    NotInstalled,
    Stopped,
    Starting,
    Ready,
    /// Crashed and is being restarted.
    Restarting {
        attempt: u32,
    },
    Stopping,
    /// Gave up. `log_tail` holds the last engine output.
    Failed {
        message: String,
        log_tail: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum SetupState {
    Idle,
    Running { step: String },
    Failed { message: String },
}

#[derive(Debug, Clone, PartialEq)]
pub enum ModelState {
    Missing,
    /// Partly downloaded, not active.
    Paused {
        done: u64,
        total: u64,
    },
    /// Waiting for another download.
    Waiting,
    Downloading {
        done: u64,
        total: u64,
        bytes_per_second: u64,
    },
    Verifying,
    Installed,
    Failed {
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Progress {
    pub job: JobId,
    /// Title of the running workflow node or tool step, for example "Refine shape".
    pub stage: String,
    /// Step within the stage, if the stage reports steps.
    pub step: Option<(u32, u32)>,
    /// Nodes or tool steps finished, and how many there are.
    pub nodes: (u32, u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VramUsage {
    pub used: u64,
    pub total: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Notice {
    pub level: NoticeLevel,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeLevel {
    Info,
    Warning,
    Error,
}

/// The UI's end.
#[derive(Debug)]
pub struct UiLink {
    pub commands: mpsc::UnboundedSender<Command>,
    pub events: mpsc::UnboundedReceiver<Event>,
}

/// The backend's end.
#[derive(Debug)]
pub struct BackendLink {
    pub commands: mpsc::UnboundedReceiver<Command>,
    pub events: mpsc::UnboundedSender<Event>,
}

pub fn link() -> (UiLink, BackendLink) {
    let (command_tx, command_rx) = mpsc::unbounded_channel();
    let (event_tx, event_rx) = mpsc::unbounded_channel();
    (
        UiLink { commands: command_tx, events: event_rx },
        BackendLink { commands: command_rx, events: event_tx },
    )
}
