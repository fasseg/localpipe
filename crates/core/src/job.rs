use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::training::TrainingId;

pub type JobId = i64;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ParamValue {
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LoraUse {
    /// File name relative to `models/loras`.
    pub file: String,
    pub strength: f32,
}

/// Everything needed to reproduce a job.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobSpec {
    /// Template name in `workflows/`, without `.json`.
    pub workflow: String,
    pub title: String,
    /// Keys are the template's `params`.
    pub params: BTreeMap<String, ParamValue>,
    #[serde(default)]
    pub loras: Vec<LoraUse>,
    /// Slower, but needs less VRAM. Set when retrying after running out of memory.
    #[serde(default)]
    pub low_memory: bool,
    /// What the user typed, if a preset added more to the prompt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub written_prompt: Option<String>,
    /// Id of the preset that was used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    /// The agent that asked for it through the MCP server, for example "Claude Code".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// The training that it belongs to. Its pictures are not part of the library.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub training: Option<TrainingId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    Queued,
    Running,
    Succeeded,
    Failed,
    Cancelled,
    /// The app stopped while this job was running. Not restarted automatically.
    Interrupted,
}

impl JobStatus {
    pub fn is_finished(self) -> bool {
        !matches!(self, Self::Queued | Self::Running)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    OutOfMemory,
    EngineCrashed,
    ModelMissing,
    InvalidWorkflow,
    Other,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobError {
    pub kind: ErrorKind,
    /// One or two plain sentences for the user, saying what to do next.
    pub message: String,
    /// Technical detail such as a traceback.
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Job {
    pub id: JobId,
    pub spec: JobSpec,
    pub status: JobStatus,
    /// Unix seconds.
    pub created_at: i64,
    pub started_at: Option<i64>,
    pub finished_at: Option<i64>,
    pub error: Option<JobError>,
    /// Relative to the library folder.
    pub outputs: Vec<PathBuf>,
    pub favourite: bool,
    /// False once the user cleared it from the queue. Its images stay in the library.
    pub in_queue: bool,
}
