//! Runs ComfyUI as a child process, works through the job queue, and manages models.
//!
//! [`backend`] holds all state and makes every decision in one event loop. Slow work runs in
//! tasks that report back to it: the engine process ([`supervisor`]), one job for it at a time
//! ([`job`]), one job for the tools next to it ([`tool_job`]), exports ([`export`]), setup
//! ([`setup`]), downloads ([`download`]), online searches ([`online`]) and the VRAM meter ([`gpu`]).
//!
//! [`host`] sits between the backend and the app. It answers the questions of MCP servers ([`desk`]),
//! which come through a [`socket`]. [`agent`] is their side of it, and can host without an app.

mod addons;
pub mod agent;
mod backend;
mod civitai;
mod client;
mod desk;
mod download;
mod errors;
mod export;
mod files;
mod gpu;
mod host;
mod hosts;
mod job;
mod lock;
mod online;
mod outputs;
mod process;
mod progress;
mod requests;
mod safetensors;
mod setup;
mod socket;
mod supervisor;
mod tool_job;
mod tools;
mod upright;
mod web;
mod workflow;

use std::time::Duration;

use lp_core::ProjectPaths;
use lp_core::api::BackendLink;

/// Timing and addresses. The defaults are right for the app; tests shorten them.
#[derive(Debug, Clone)]
pub struct Options {
    pub hub_url: String,
    pub startup_timeout: Duration,
    /// Time between SIGTERM and SIGKILL.
    pub stop_grace: Duration,
    /// Delay before the first restart after a crash. Doubles with each further crash.
    pub restart_delay: Duration,
    /// The engine is given up after three crashes within this time.
    pub crash_window: Duration,
    /// How long a lost connection may be explained by the engine process ending.
    pub connection_grace: Duration,
    /// A tool that says nothing for this long is ended.
    pub tool_silence: Duration,
    /// Delay before the first download retry. Doubles with each further attempt.
    pub download_retry_delay: Duration,
    /// Unit of `Settings::unload_after_minutes`.
    pub idle_minute: Duration,
    /// An MCP server closes the library after this time without a job and without a question.
    pub agents_idle: Duration,
    /// How long the app waits for an MCP server that has the library open to close it.
    pub hand_over_limit: Duration,
    /// How long a question of an agent waits for a program that has the library open but does not
    /// answer.
    pub answer_limit: Duration,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            hub_url: "https://huggingface.co".into(),
            startup_timeout: Duration::from_secs(180),
            stop_grace: Duration::from_secs(10),
            restart_delay: Duration::from_secs(1),
            crash_window: Duration::from_secs(600),
            connection_grace: Duration::from_secs(5),
            tool_silence: Duration::from_secs(300),
            download_retry_delay: Duration::from_secs(2),
            idle_minute: Duration::from_secs(60),
            agents_idle: Duration::from_secs(600),
            hand_over_limit: Duration::from_secs(20),
            answer_limit: Duration::from_secs(30),
        }
    }
}

/// Opens the library for the app, also if an MCP server has it open, and answers MCP servers.
///
/// Runs until `Command::Shutdown` or until the UI drops its link. All child processes are gone
/// when it returns.
pub async fn run(paths: ProjectPaths, link: BackendLink) {
    run_with(paths, link, Options::default()).await;
}

pub async fn run_with(paths: ProjectPaths, link: BackendLink, options: Options) {
    host::run_app(paths, link, options).await;
}
