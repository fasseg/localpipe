//! localpipe: generates images on the local graphics card.
//!
//! `--demo` runs the same UI against a simulated engine and writes only to a temporary folder.
//! `mcp` serves the user's agents instead of opening a window.

mod app;
mod backend;
mod demo;
mod effects;
mod format;
mod mcp;
mod state;
mod theme;
mod view;
mod widgets;

#[cfg(test)]
mod tests;

use std::cell::RefCell;
use std::ffi::OsString;
use std::time::Duration;

use anyhow::{Context, bail};
use iced::{Settings, Size, window};
use lp_core::{Catalog, Preset, ProjectPaths};
use tracing_subscriber::EnvFilter;

use app::App;
use backend::{Backend, Inbox};
use state::State;
use state::workflow::Templates;

const USAGE: &str = "Usage: localpipe [--demo]
       localpipe mcp [--folder PATH]... [--listen ADDRESS:PORT]

  --demo    Try the app with a simulated engine. Nothing is downloaded or installed.
  mcp       Let agents such as Claude Code make assets. They start this program themselves:
            claude mcp add --scope user localpipe -- localpipe mcp
  --folder  A folder that agents may read pictures from and export into. Can be given several
            times. Without it, this is the project that the agent works on.
  --listen  Serve agents on other computers over the network, for example on 0.0.0.0:7420, until
            it is stopped. They need a key, which is shown at the start.";

fn main() -> anyhow::Result<()> {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("warn,localpipe=info,lp_engine=info,lp_core=info"));
    tracing_subscriber::fmt().with_env_filter(filter).with_writer(std::io::stderr).init();

    let demo = match std::env::args().nth(1).as_deref() {
        None => false,
        Some("mcp") => return mcp::run(mcp_options(std::env::args_os().skip(2))?),
        Some("--demo") => true,
        Some("--help" | "-h") => {
            println!("{USAGE}");
            return Ok(());
        }
        Some(other) => bail!("unknown option {other}\n\n{USAGE}"),
    };

    // Deleted when it goes out of scope, after the backend has stopped.
    let demo_folder = demo.then(demo::create_project).transpose()?;
    let demo_paths = demo_folder.as_ref().map(|folder| ProjectPaths::new(folder.path()));
    let (app, backend) = match start(demo_paths) {
        Ok((app, backend)) => (app, Some(backend)),
        // Someone who started the app from a launcher never sees the terminal.
        Err(error) => {
            tracing::error!("{error:#}");
            (App::failed(format!("localpipe could not start: {error:#}")), None)
        }
    };
    let result = run(app, demo);
    if let Some(backend) = backend {
        backend.wait(Duration::from_secs(5));
    }
    result.context("the window could not be opened")
}

/// What follows `localpipe mcp`.
fn mcp_options(mut words: impl Iterator<Item = OsString>) -> anyhow::Result<mcp::Options> {
    let mut options = mcp::Options::default();
    while let Some(word) = words.next() {
        match word.to_str() {
            Some("--folder") => {
                let folder = words.next().context("--folder needs the path of a folder")?;
                options.folders.push(folder.into());
            }
            Some("--listen") => {
                let address = words.next().and_then(|word| word.to_str()?.parse().ok());
                let help = "--listen needs an address and a port, for example 0.0.0.0:7420";
                options.listen = Some(address.context(help)?);
            }
            _ => bail!("unknown option {}\n\n{USAGE}", word.display()),
        }
    }
    Ok(options)
}

fn start(demo_paths: Option<ProjectPaths>) -> anyhow::Result<(App, Backend)> {
    let demo = demo_paths.is_some();
    let paths = demo_paths.map_or_else(ProjectPaths::discover, Ok)?;
    let catalog = Catalog::load(&paths.catalog_file())?;
    let templates = Templates::load(&paths.workflows())?;
    let presets = Preset::load_all(&paths.presets_file());
    let state = State::new(paths.clone(), catalog.clone(), templates, presets);
    let (backend, link) = if demo {
        Backend::spawn(move |link| demo::run(paths, catalog, link))?
    } else {
        Backend::spawn(move |link| lp_engine::run(paths, link))?
    };
    let (commands, inbox) = Inbox::split(link);
    Ok((App::new(state, commands, inbox).in_demo(demo), backend))
}

fn run(app: App, demo: bool) -> iced::Result {
    // iced takes a function that could be called repeatedly, but calls it once.
    let app = RefCell::new(Some(app));
    let title = if demo { "localpipe (demo)" } else { "localpipe" };
    iced::application(move || app.take().expect("the app is started once"), App::update, App::view)
        .title(move |_: &App| title.to_owned())
        .theme(|_: &App| theme::theme())
        .subscription(App::subscription)
        .settings(settings())
        .window(window::Settings {
            size: Size::new(1440.0, 900.0),
            min_size: Some(Size::new(1024.0, 700.0)),
            exit_on_close_request: false,
            platform_specific: window::settings::PlatformSpecific {
                application_id: "localpipe".into(),
                ..Default::default()
            },
            ..Default::default()
        })
        .run()
}

fn settings() -> Settings {
    Settings {
        fonts: vec![lucide_icons::LUCIDE_FONT_BYTES.into()],
        default_font: theme::FONT,
        default_text_size: theme::size::BODY.into(),
        antialiasing: true,
        ..Default::default()
    }
}
