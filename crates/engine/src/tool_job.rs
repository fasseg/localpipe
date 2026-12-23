//! Runs one of the [`TOOL_JOBS`](lp_core::asset::TOOL_JOBS) with its Python tool.

use std::path::{Path, PathBuf};

use lp_core::api::{Event, Progress};
use lp_core::{Job, JobError, ProjectPaths};
use tokio::sync::{mpsc, watch};

use crate::errors::{self, other};
use crate::outputs;
use crate::requests::Request;
use crate::tools::{Step, Tools, Workspace};

pub struct ToolRunner {
    pub paths: ProjectPaths,
    pub tools: Tools,
    pub events: mpsc::UnboundedSender<Event>,
    pub job: Job,
    /// Becomes true when the user cancels or the app closes. Ends the tool.
    pub cancelled: watch::Receiver<bool>,
}

impl ToolRunner {
    /// Returns the outputs relative to the library, or nothing if the job was cancelled.
    pub async fn run(mut self) -> Result<Vec<PathBuf>, JobError> {
        let library = self.paths.library();
        let workspace = Workspace::create(&self.paths, &format!("job-{}", self.job.id))?;
        let spec = &self.job.spec;
        let request = Request::read(&spec.workflow, &spec.params, &library, workspace.output())?;
        let (events, job, is_cancelled) = (self.events, self.job.id, self.cancelled.clone());
        let report = |step: Step| {
            if !*is_cancelled.borrow() {
                let _ = events.send(Event::Progress(progress(job, step)));
            }
        };
        let tool = request.tool();
        let files = self.tools.run(tool, &request, &workspace, &mut self.cancelled, report).await?;
        let Some(files) = files else { return Ok(vec![]) };
        let (output, wanted) = (workspace.output(), request.outputs());
        tokio::task::spawn_blocking(move || collect(&library, job, &output, &files, wanted))
            .await
            .map_err(|e| other("The result could not be saved.", e))?
    }
}

fn progress(job: i64, step: Step) -> Progress {
    let finished = step.step.saturating_sub(1).min(step.steps);
    Progress { job, stage: step.stage, step: None, nodes: (finished, step.steps) }
}

/// Copies the files of the tool into the library, in the order that it names them. Each is called
/// like its output, so `material::output` finds it.
fn collect(
    library: &Path,
    job: i64,
    output: &Path,
    files: &[PathBuf],
    wanted: &[&str],
) -> Result<Vec<PathBuf>, JobError> {
    let named: Vec<(&str, PathBuf)> = files
        .iter()
        .map(|file| {
            let name = file.file_stem().and_then(|name| name.to_str()).unwrap_or_default();
            (name, output.join(file))
        })
        .collect();
    if !wanted.iter().all(|wanted| named.iter().any(|(name, _)| name == wanted)) {
        let detail = format!("expected {wanted:?}, got {files:?}");
        return Err(other("The tool finished without a result. Try again.", detail));
    }
    outputs::add_all_to_library(library, job, named).map_err(errors::not_saved)
}
