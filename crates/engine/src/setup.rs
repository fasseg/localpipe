//! Runs `scripts/setup.sh`.

use std::time::Duration;

use lp_core::ProjectPaths;
use tokio::sync::{mpsc, watch};

use crate::process::{self, Log, send_lines};

const STEP_MARK: &str = "==> ";

#[derive(Debug, PartialEq)]
pub enum SetupEvent {
    Step(String),
    Line(String),
    Finished(Result<(), String>),
    Cancelled,
}

/// Always ends with exactly one `Finished` or `Cancelled`.
pub async fn run(
    paths: ProjectPaths,
    grace: Duration,
    mut stop: watch::Receiver<bool>,
    report: impl Fn(SetupEvent) + Send + Sync,
) {
    let mut command = process::watched("bash");
    command.arg(paths.setup_script()).current_dir(paths.root()).env("LOCALPIPE_DATA", paths.data());
    let mut child = match process::spawn(command).await {
        Ok(child) => child,
        Err(e) => return report(SetupEvent::Finished(Err(format!("Setup could not start: {e}")))),
    };
    let leader = child.id();
    let _watcher_pipe = child.stdin.take();

    let (line_sender, mut lines) = mpsc::unbounded_channel();
    tokio::spawn(send_lines(child.stdout.take().expect("stdout is piped"), line_sender.clone()));
    tokio::spawn(send_lines(child.stderr.take().expect("stderr is piped"), line_sender));

    let log = Log::create(&paths.logs(), "setup");
    let mut step = String::from("Starting");
    let mut last_line = String::new();
    let mut handle_line = |line: String| {
        log.write(format!("{line}\n").as_bytes());
        if let Some(name) = line.strip_prefix(STEP_MARK) {
            step = name.to_owned();
            report(SetupEvent::Step(step.clone()));
        } else if !line.is_empty() {
            last_line.clone_from(&line);
        }
        report(SetupEvent::Line(line));
    };

    let status = loop {
        tokio::select! {
            Some(line) = lines.recv() => handle_line(line),
            status = child.wait() => break status,
            () = process::stop_requested(&mut stop) => {
                process::stop_group(&mut child, grace).await;
                return report(SetupEvent::Cancelled);
            }
        }
    };
    // Ends the watcher, which also closes the pipes that the remaining lines come from.
    if let Some(leader) = leader {
        process::kill_group(leader);
    }
    while let Some(line) = lines.recv().await {
        handle_line(line);
    }
    report(SetupEvent::Finished(match status {
        Ok(status) if status.success() => Ok(()),
        _ => Err(format!("Setup failed during \"{step}\": {last_line}")),
    }));
}
