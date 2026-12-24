//! What the MCP server (`localpipe mcp`) can ask of the program that has the library open.
//!
//! Only one program at a time can have the library open: the app, or an MCP server while the app
//! is closed. It answers on a Unix socket, one JSON [`Question`] per line with one JSON [`Answer`]
//! per line. If it goes away before it has answered, it closes the connection, and the same question
//! can be asked again. There is no way to delete results, change settings or read keys here.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::api::{Export, Progress};
use crate::{Addon, ExportProfile, Job, JobId, JobSpec};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Question {
    /// Different for every question, but the same when it is asked again. It keeps jobs from being
    /// submitted twice.
    pub ticket: String,
    pub ask: Ask,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ask {
    /// Answered with [`Answer::Overview`].
    Overview,
    /// Puts jobs into the queue, all or none. Answered with [`Answer::Submitted`].
    Submit(Vec<JobSpec>),
    /// Answered with [`Answer::Jobs`], in the same order and without those that no longer exist.
    Look(Vec<JobId>),
    /// Finished jobs whose results are in the library, newest first. Answered with
    /// [`Answer::Jobs`].
    Results { limit: usize },
    /// Cancels a queued or running job. Answered with [`Answer::Done`], also if it had ended.
    Cancel(JobId),
    /// Like [`Command::Export`](crate::api::Command::Export). Answered with [`Answer::Exported`]
    /// once the files are written.
    Export {
        job: JobId,
        profile: ExportProfile,
        folder: PathBuf,
        #[serde(default)]
        movements: Vec<String>,
        replace: bool,
    },
    /// The app wants to open the library. An MCP server closes it, then answers with
    /// [`Answer::Done`]. Another app refuses.
    GiveWay,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    Overview(Overview),
    Submitted(Vec<JobId>),
    Jobs(Vec<Seen>),
    Exported(Export),
    Done,
    /// A sentence for the user.
    Refused(String),
}

/// A job and how far it is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Seen {
    pub job: Job,
    /// Only while it is running.
    pub progress: Option<Progress>,
    /// Jobs that run before it. Only while it is waiting. Jobs for the engine and jobs for the tools
    /// do not wait for each other.
    pub ahead: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Overview {
    /// The app has the library open, so the user sees every job there.
    pub app_is_open: bool,
    /// The setup has installed the engine.
    pub engine_installed: bool,
    /// The setup has installed the tools for 3D models.
    pub tools_installed: bool,
    /// Why the engine cannot work, as a sentence for the user.
    pub engine_problem: Option<String>,
    /// Ids of the models from the catalogue that are ready to use.
    pub models: Vec<String>,
    /// LoRAs and checkpoints.
    pub addons: Vec<Addon>,
    /// Jobs that are running or waiting, from everyone.
    pub active: Vec<Seen>,
}
