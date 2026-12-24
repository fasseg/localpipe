//! Agents on other computers. They speak the same protocol over HTTP, on an address that the user
//! has chosen: with `localpipe mcp --listen`, or in the settings of the app.
//!
//! Every request needs the key of this computer. Nothing is encrypted, so this is for networks that
//! the user trusts.

use std::convert::Infallible;
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::header::{AUTHORIZATION, WWW_AUTHENTICATE};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{HeaderMap, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use iced::futures::{SinkExt, Stream};
use lp_core::{ProjectPaths, Secret};
use lp_engine::agent::Library;
use rmcp::transport::streamable_http_server::session::local::{LocalSessionManager, SessionConfig};
use rmcp::transport::{StreamableHttpServerConfig, StreamableHttpService};
use sha2::{Digest, Sha256};
use tokio::net::TcpListener;
use tokio::task::JoinSet;
use tokio::time::{Instant, sleep};

use super::Server;
use super::folders::Folders;
use super::shop::Shop;

/// Where the protocol is served.
const PATH: &str = "/mcp";
/// Connections at the same time. An agent needs two or three.
const MOST: usize = 64;
/// Someone who connects has this long to say what they want.
const GREETING: Duration = Duration::from_secs(10);
/// A session ends when nothing was asked for this long. Agents can sit idle for hours, and not all
/// of them start a new session by themselves.
const SESSION: Duration = Duration::from_secs(12 * 60 * 60);
/// How long the address may still be taken by a listener that is just ending.
const LETTING_GO: Duration = Duration::from_secs(3);
/// Shorter keys could be guessed.
const SHORTEST_KEY: usize = 32;

type Answer = Response<BoxBody<Bytes, Infallible>>;

/// What an agent needs to connect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Door {
    pub url: String,
    pub key: Secret,
}

impl Door {
    fn new(address: SocketAddr, key: Secret) -> Self {
        let address = SocketAddr::new(reachable(address.ip()), address.port());
        Self { url: format!("http://{address}{PATH}"), key }
    }

    /// Connects Claude Code on the other computer.
    pub fn command(&self) -> String {
        self.command_with(&self.key.0)
    }

    /// The same for the screen, where nobody should read the key.
    pub fn command_without_key(&self) -> String {
        self.command_with("••••••••")
    }

    fn command_with(&self, key: &str) -> String {
        let url = &self.url;
        format!(
            "claude mcp add --scope user --transport http localpipe {url} --header \
             \"Authorization: Bearer {key}\""
        )
    }
}

/// An address that others can use for a listener that takes all of them.
fn reachable(ip: IpAddr) -> IpAddr {
    if !ip.is_unspecified() {
        return ip;
    }
    // Nothing is sent: this only asks the system which way it would take to the outside.
    let (own, outside): (IpAddr, IpAddr) = match ip {
        IpAddr::V4(_) => (ip, Ipv4Addr::new(192, 0, 2, 1).into()),
        IpAddr::V6(_) => (ip, Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 1).into()),
    };
    let found = UdpSocket::bind((own, 0)).and_then(|socket| {
        socket.connect((outside, 9))?;
        socket.local_addr()
    });
    match found {
        Ok(address) => address.ip(),
        Err(_) if ip.is_ipv6() => reachable(Ipv4Addr::UNSPECIFIED.into()),
        Err(_) => Ipv4Addr::LOCALHOST.into(),
    }
}

/// The key that agents on other computers need. It is made when it is first needed; deleting its
/// file locks everybody out. Errors are sentences for the user.
pub fn key(paths: &ProjectPaths) -> Result<Secret, String> {
    let file = paths.agents_key_file();
    let failed = |e: io::Error| format!("The key in {} cannot be used: {e}", file.display());
    let known = match std::fs::read_to_string(&file) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            new_key(paths).map_err(failed)?;
            // Another program may have been faster.
            std::fs::read_to_string(&file)
        }
        known => known,
    };
    let known = known.map_err(failed)?;
    let known = known.trim();
    if known.len() < SHORTEST_KEY || !known.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err(format!(
            "The key in {} is too short or has special characters. Delete the file, then \
             localpipe makes a new one.",
            file.display()
        ));
    }
    Ok(Secret(known.to_owned()))
}

fn new_key(paths: &ProjectPaths) -> io::Result<()> {
    let mut random = [0; 32];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut random)?;
    let text: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
    std::fs::create_dir_all(paths.runtime())?;
    // Only the user can read a temporary file, and it is complete when it gets its name.
    let mut file = tempfile::NamedTempFile::new_in(paths.runtime())?;
    writeln!(file, "{text}")?;
    match file.persist_noclobber(paths.agents_key_file()) {
        Err(e) if e.error.kind() != io::ErrorKind::AlreadyExists => Err(e.error),
        _ => Ok(()),
    }
}

/// A listener and the key it asks for.
pub struct Listener {
    listener: TcpListener,
    pub door: Door,
}

impl Listener {
    /// Errors are sentences for the user.
    pub async fn open(address: SocketAddr, paths: &ProjectPaths) -> Result<Self, String> {
        let key = key(paths)?;
        let start = Instant::now();
        let listener = loop {
            match TcpListener::bind(address).await {
                Ok(listener) => break listener,
                Err(e) if e.kind() == io::ErrorKind::AddrInUse && start.elapsed() < LETTING_GO => {
                    sleep(Duration::from_millis(200)).await;
                }
                Err(e) => return Err(cannot_listen(address, &e)),
            }
        };
        let address = listener.local_addr().unwrap_or(address);
        Ok(Self { listener, door: Door::new(address, key) })
    }

    /// Serves agents until it is dropped, which also ends all connections.
    pub(super) async fn serve(self, server: Server) -> Infallible {
        let config = StreamableHttpServerConfig::default()
            // These protect servers without a key from web pages. Here a page would need the key,
            // and other computers know this one by names that it does not know itself.
            .disable_allowed_hosts()
            // No agent runs in a web page.
            .enforce_origin_validation();
        let _ends_sessions = config.cancellation_token.clone().drop_guard();
        let mut sessions = SessionConfig::default();
        sessions.keep_alive = Some(SESSION);
        let mut manager = LocalSessionManager::default();
        manager.session_config = sessions;
        let service =
            StreamableHttpService::new(move || Ok(server.clone()), Arc::new(manager), config);
        let expected = digest(&self.door.key.0);

        let mut connections = JoinSet::new();
        loop {
            while connections.len() >= MOST {
                connections.join_next().await;
            }
            let stream = tokio::select! {
                accepted = self.listener.accept() => match accepted {
                    Ok((stream, _)) => stream,
                    Err(e) => {
                        tracing::warn!("a connection failed: {e}");
                        // Too many open files, for example, do not go away at once.
                        sleep(Duration::from_millis(100)).await;
                        continue;
                    }
                },
                Some(_) = connections.join_next() => continue,
            };
            let service = service.clone();
            let answer = service_fn(move |request: Request<Incoming>| {
                let service = service.clone();
                async move {
                    if !is_allowed(request.headers(), &expected) {
                        return Ok::<Answer, Infallible>(refused());
                    }
                    if request.uri().path() != PATH {
                        return Ok(plain(StatusCode::NOT_FOUND, "There is nothing here."));
                    }
                    Ok(service.handle(request).await)
                }
            });
            connections.spawn(async move {
                let connection = http1::Builder::new()
                    .timer(TokioTimer::new())
                    .header_read_timeout(GREETING)
                    .serve_connection(TokioIo::new(stream), answer);
                if let Err(e) = connection.await {
                    tracing::debug!("a connection to an agent ended: {e}");
                }
            });
        }
    }
}

fn cannot_listen(address: SocketAddr, error: &io::Error) -> String {
    match error.kind() {
        io::ErrorKind::AddrInUse => {
            format!("Another program already uses port {}. Choose another one.", address.port())
        }
        io::ErrorKind::AddrNotAvailable => format!(
            "This computer does not have the address {}. Use 0.0.0.0 for all of its addresses.",
            address.ip()
        ),
        io::ErrorKind::PermissionDenied => {
            format!("Port {} is reserved for the system. Use one above 1023.", address.port())
        }
        _ => format!("Nobody can connect to {address}: {error}"),
    }
}

/// Digests are compared, so the time this takes says nothing about the key.
fn is_allowed(headers: &HeaderMap, expected: &[u8; 32]) -> bool {
    let given = headers.get(AUTHORIZATION).and_then(|value| value.to_str().ok());
    let key = given.and_then(|given| given.split_once(' '));
    key.is_some_and(|(kind, key)| {
        kind.eq_ignore_ascii_case("bearer") && digest(key.trim()) == *expected
    })
}

fn digest(key: &str) -> [u8; 32] {
    Sha256::digest(key.as_bytes()).into()
}

fn refused() -> Answer {
    let mut answer = plain(
        StatusCode::UNAUTHORIZED,
        "The key is missing or wrong. The Settings page of localpipe shows how to connect.",
    );
    answer
        .headers_mut()
        .insert(WWW_AUTHENTICATE, hyper::header::HeaderValue::from_static("Bearer"));
    answer
}

fn plain(status: StatusCode, text: &'static str) -> Answer {
    let mut answer = Response::new(Full::new(Bytes::from_static(text.as_bytes())).boxed());
    *answer.status_mut() = status;
    answer
}

/// What the user has chosen for the time that the app is open.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Wanted {
    pub paths: ProjectPaths,
    pub address: SocketAddr,
    /// The project of the agents. Without it, they can only make things and look at them.
    pub folder: Option<PathBuf>,
}

/// How it is going.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Starting,
    Open(Door),
    /// A sentence for the user.
    Failed(String),
}

/// Listens inside of the app until the stream is dropped.
pub fn listen(wanted: Wanted) -> impl Stream<Item = Status> {
    iced::stream::channel(4, async move |mut output| {
        let _ = output.send(Status::Starting).await;
        let problem = match prepare(wanted).await {
            Ok((listener, server)) => {
                let _ = output.send(Status::Open(listener.door.clone())).await;
                match listener.serve(server).await {}
            }
            Err(problem) => problem,
        };
        let _ = output.send(Status::Failed(problem)).await;
    })
}

async fn prepare(wanted: Wanted) -> Result<(Listener, Server), String> {
    let Wanted { paths, address, folder } = wanted;
    let folders = Folders::given(folder.as_slice(), &paths).map_err(sentence)?;
    // The app itself has the library open.
    let library = Library::guest(paths.clone(), lp_engine::Options::default());
    let of_shop = paths.clone();
    let shop = move || Shop::new(of_shop, folders, Arc::new(library));
    let shop = super::shop::slowly(shop).await?.map_err(sentence)?;
    let listener = Listener::open(address, &paths).await?;
    Ok((listener, Server::for_others(shop)))
}

fn sentence(error: anyhow::Error) -> String {
    let text = format!("{error:#}.");
    let mut letters = text.chars();
    letters.next().map_or(text.clone(), |first| first.to_uppercase().chain(letters).collect())
}
