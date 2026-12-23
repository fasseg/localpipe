//! Runs the Python programs in `python/tools`, which work on 3D models and materials without the
//! engine.
//!
//! A tool reads its request from a file. It writes one JSON object per line: one for each step that
//! it starts, and finally its files or an error.

use std::io;
use std::path::PathBuf;
use std::time::Duration;

use lp_core::{JobError, ProjectPaths};
use serde::{Deserialize, Serialize};
use tokio::process::Command;
use tokio::sync::{mpsc, watch};
use tokio::time::{Instant, sleep_until};

use crate::Options;
use crate::errors::other;
use crate::outputs;
use crate::process::{self, Log};

/// Keeps the desktop smooth while a tool uses all processor cores.
const NICENESS: &str = "10";

#[derive(Debug, Clone)]
pub struct Tools {
    paths: ProjectPaths,
    stop_grace: Duration,
    silence: Duration,
}

#[derive(Debug, Deserialize)]
pub struct Step {
    pub stage: String,
    /// Counts from 1.
    pub step: u32,
    pub steps: u32,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum Line {
    Step(Step),
    Files { files: Vec<PathBuf> },
    Failed { error: String, detail: Option<String> },
}

impl Tools {
    pub fn new(paths: &ProjectPaths, options: &Options) -> Self {
        Self { paths: paths.clone(), stop_grace: options.stop_grace, silence: options.tool_silence }
    }

    pub fn are_installed(paths: &ProjectPaths) -> bool {
        paths.tools_marker().is_file() && paths.tools_python().is_file()
    }

    /// Runs a tool to its end. Returns its files relative to the output folder of the workspace, or
    /// None if it was stopped.
    pub async fn run(
        &self,
        tool: &str,
        request: &impl Serialize,
        workspace: &Workspace,
        stop: &mut watch::Receiver<bool>,
        mut on_step: impl FnMut(Step),
    ) -> Result<Option<Vec<PathBuf>>, JobError> {
        if !Self::are_installed(&self.paths) {
            let message = "The tools for 3D models and materials are not installed. Run the \
                           setup again in Settings.";
            return Err(other(message, self.paths.tools_marker().display()));
        }
        let not_started = |e| other("The tool could not be started. Try again.", e);
        let command = self.command(tool, request, workspace).map_err(not_started)?;
        let mut child = process::spawn(command).await.map_err(not_started)?;
        let leader = child.id();
        let _watcher_pipe = child.stdin.take();
        let (output_sender, mut output) = mpsc::unbounded_channel();
        let (chatter_sender, mut chatter) = mpsc::unbounded_channel();
        let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
        tokio::spawn(process::send_lines(stdout.expect("stdout is piped"), output_sender));
        tokio::spawn(process::send_lines(stderr.expect("stderr is piped"), chatter_sender));

        let log = Log::create(&self.paths.logs(), tool);
        let write_log = |line: String| log.write(format!("{line}\n").as_bytes());
        let mut answer = None;
        let mut read_output = |line: String| match serde_json::from_str(&line) {
            Ok(Line::Step(step)) => on_step(step),
            Ok(last) => answer = Some(last),
            // A library that ignores the rules must not spoil the result.
            Err(_) => write_log(line),
        };
        let mut heard = Instant::now();
        let status = loop {
            tokio::select! {
                biased;
                () = process::stop_requested(stop) => {
                    process::stop_group(&mut child, self.stop_grace).await;
                    return Ok(None);
                }
                Some(line) = output.recv() => {
                    heard = Instant::now();
                    read_output(line);
                }
                Some(line) = chatter.recv() => {
                    heard = Instant::now();
                    write_log(line);
                }
                status = child.wait() => break status,
                () = sleep_until(heard + self.silence) => {
                    process::stop_group(&mut child, self.stop_grace).await;
                    let message = format!(
                        "The tool stopped responding and was ended. Try again{}.",
                        advice(tool).0
                    );
                    return Err(other(message, log.tail()));
                }
            }
        };
        // Ends the watcher and closes the pipes that the remaining lines come from.
        if let Some(leader) = leader {
            process::kill_group(leader);
        }
        while let Some(line) = output.recv().await {
            read_output(line);
        }
        while let Some(line) = chatter.recv().await {
            write_log(line);
        }

        let succeeded = status.as_ref().is_ok_and(|status| status.success());
        match answer {
            Some(Line::Files { files }) if succeeded => {
                for file in &files {
                    outputs::file_inside(&workspace.output(), file)
                        .map_err(|e| other("The tool gave an unusable result. Try again.", e))?;
                }
                Ok(Some(files))
            }
            Some(Line::Failed { error, detail }) => {
                Err(other(error, detail.unwrap_or_else(|| log.tail())))
            }
            _ => {
                let status = status.map_or_else(|e| e.to_string(), |status| status.to_string());
                let message = format!(
                    "The tool stopped unexpectedly. Try again; if it happens every time, {}.",
                    advice(tool).1
                );
                Err(other(message, format!("{status}\n{}", log.tail()).trim_end()))
            }
        }
    }

    fn command(
        &self,
        tool: &str,
        request: &impl Serialize,
        workspace: &Workspace,
    ) -> io::Result<Command> {
        let request_file = workspace.folder.join("request.json");
        std::fs::write(&request_file, serde_json::to_vec(request)?)?;
        let mut command = process::watched("nice");
        command
            .args(["-n", NICENESS])
            .arg(self.paths.tools_python())
            .arg("-I")
            .arg(self.paths.tools().join(format!("{tool}.py")))
            .arg(request_file)
            // Blender keeps settings and temporary files. They stay inside the project.
            .env("BLENDER_USER_RESOURCES", self.paths.cache().join("blender"))
            .env("TMPDIR", &workspace.folder)
            .current_dir(&workspace.folder);
        Ok(command)
    }
}

/// What may make a tool that hangs faster, and what to repeat for one that keeps failing.
fn advice(tool: &str) -> (&'static str, &'static str) {
    match tool {
        "prepare" => (" with fewer triangles or simpler collision shapes", "make the model again"),
        "export_character" => ("", "make the skeleton again"),
        "finish_material" | "export_material" => ("", "make the maps again"),
        "make_pieces" | "export_pieces" => ("", "finish the materials again"),
        _ => ("", "make the model ready for games again"),
    }
}

/// The working folder of one run. Removed when dropped.
#[derive(Debug)]
pub struct Workspace {
    folder: PathBuf,
}

impl Workspace {
    pub fn create(paths: &ProjectPaths, name: &str) -> Result<Self, JobError> {
        let workspace = Self { folder: paths.tools_base().join(name) };
        let _ = std::fs::remove_dir_all(&workspace.folder);
        std::fs::create_dir_all(workspace.output()).map_err(|e| {
            other("The project folder could not be used. Check that the disk is not full.", e)
        })?;
        Ok(workspace)
    }

    /// Where the tool puts its files.
    pub fn output(&self) -> PathBuf {
        self.folder.join("output")
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

/// Removes the working folders of an app that was killed.
pub fn remove_leftovers(paths: &ProjectPaths) {
    let _ = std::fs::remove_dir_all(paths.tools_base());
}
