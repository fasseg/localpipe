//! `localpipe mcp`: lets the user's agents make assets for their games. It speaks the Model
//! Context Protocol on stdin and stdout, has no window and needs no display. With `--listen` it
//! serves agents on other computers instead, see [`remote`].
//!
//! The library stays with the program that has it open: the app, or this one while the app is
//! closed. See `lp_engine::agent`.

mod answer;
mod folders;
mod look;
mod materials;
mod objects;
mod params;
mod pictures;
pub mod remote;
mod shop;
mod status;
mod tools;
mod work;

#[cfg(test)]
mod tests;

use std::io::IsTerminal;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, anyhow};
use lp_core::ProjectPaths;
use lp_engine::agent::Library;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, ErrorData,
    Implementation, ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig,
    Tool,
};
use rmcp::service::{RequestContext, ServerInitializeError};
use rmcp::{RoleServer, ServerHandler, serve_server};
use tokio::signal::unix::{Signal, SignalKind, signal};

use crate::format::plain;
use folders::Folders;
use remote::Listener;
use shop::Shop;
use work::Caller;

/// The library lets go of the engine in this time, or never.
const CLOSING: Duration = Duration::from_secs(10);

/// What follows `localpipe mcp`.
#[derive(Debug, Default, PartialEq)]
pub struct Options {
    pub folders: Vec<PathBuf>,
    /// Serves agents on other computers there, instead of the one that started this program.
    pub listen: Option<SocketAddr>,
}

pub fn run(options: Options) -> anyhow::Result<()> {
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    let result = runtime.block_on(serve(options));
    // Reading from stdin cannot be stopped, so waiting for it could take forever.
    runtime.shutdown_background();
    result
}

async fn serve(options: Options) -> anyhow::Result<()> {
    let paths = ProjectPaths::discover()?;
    let folders = Folders::find(&options.folders, &paths)?;
    if folders.allowed().is_empty() {
        tracing::warn!("agents can use no folder here; add --folder PATH");
    }
    // Before the first message, so that no signal ends the program without closing the library.
    let mut signals = [SignalKind::interrupt(), SignalKind::terminate(), SignalKind::hangup()]
        .map(signal)
        .into_iter()
        .collect::<Result<Vec<Signal>, _>>()?;
    let listener = match options.listen {
        Some(address) => {
            let listener = Listener::open(address, &paths).await.map_err(|text| anyhow!(text))?;
            announce(&listener, &paths);
            Some(listener)
        }
        None => None,
    };
    let library = Library::new(paths.clone(), lp_engine::Options::default());
    let shop = Shop::new(paths, folders, Arc::new(library.clone()))?;
    let agents = async {
        match listener {
            Some(listener) => match listener.serve(Server::for_others(shop)).await {},
            None => talk(Server::new(shop)).await,
        }
    };
    let result = tokio::select! {
        result = agents => result,
        () = any(&mut signals) => Ok(()),
    };
    if tokio::time::timeout(CLOSING, library.close()).await.is_err() {
        tracing::warn!("the library did not close in time");
    }
    result
}

/// Says how to connect. The key is only shown to a person, and never ends up in a log.
fn announce(listener: &Listener, paths: &ProjectPaths) {
    let door = &listener.door;
    tracing::info!("agents can connect to {}", door.url);
    let key = paths.agents_key_file();
    if std::io::stderr().is_terminal() {
        eprintln!(
            "\nRun this on the other computer to connect Claude Code:\n\n  {}\n\nThe connection is \
             not encrypted, so use it only in a network that you trust.\nTo lock everybody out, \
             delete {} and start this again.\n",
            door.command(),
            key.display()
        );
    } else {
        tracing::info!("their key is in {}", key.display());
    }
}

async fn any(signals: &mut [Signal]) {
    std::future::poll_fn(|context| {
        let came = signals.iter_mut().any(|signal| signal.poll_recv(context).is_ready());
        if came { std::task::Poll::Ready(()) } else { std::task::Poll::Pending }
    })
    .await;
}

/// Until the client closes stdin.
async fn talk(server: Server) -> anyhow::Result<()> {
    match serve_server(server, rmcp::transport::stdio()).await {
        Ok(service) => {
            service.waiting().await.context("the connection to the agent broke")?;
            Ok(())
        }
        // Someone only wanted to know whether the program starts.
        Err(ServerInitializeError::ConnectionClosed(_)) => Ok(()),
        Err(error) => Err(error).context("the agent could not connect"),
    }
}

#[derive(Clone)]
struct Server {
    shop: Arc<Shop>,
    tools: Arc<Vec<Tool>>,
    /// Its agents are on other computers and do not see the files of this one.
    remote: bool,
}

impl Server {
    fn new(shop: Shop) -> Self {
        Self { shop: Arc::new(shop), tools: Arc::new(tools::all()), remote: false }
    }

    fn for_others(shop: Shop) -> Self {
        Self { remote: true, ..Self::new(shop) }
    }
}

impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        let about = Implementation::new("localpipe", env!("CARGO_PKG_VERSION"));
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(about.with_title("localpipe"))
            .with_instructions(if self.remote {
                format!("{}{}", tools::INSTRUCTIONS, tools::FROM_ELSEWHERE)
            } else {
                tools::INSTRUCTIONS.to_owned()
            })
    }

    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(self.tools.to_vec()))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let caller = Caller {
            agent: context.client_info().map(|client| agent(&client)),
            progress: context.meta.get_progress_token().map(|token| (context.peer.clone(), token)),
        };
        let given = request.arguments.unwrap_or_default();
        let answer = tools::call(&self.shop, &request.name, given, &caller).await;
        let Some(answer) = answer else {
            let problem = format!("there is no tool {}", request.name);
            return Err(ErrorData::invalid_params(problem, None));
        };
        let result = answer.map_or_else(
            |problem| CallToolResult::error(vec![ContentBlock::text(problem)]),
            CallToolResult::from,
        );
        Ok(result.into())
    }
}

/// What the user calls the agent.
fn agent(client: &Implementation) -> String {
    let name = client.title.as_ref().unwrap_or(&client.name);
    if name == "claude-code" { "Claude Code".into() } else { plain(name, 40) }
}
