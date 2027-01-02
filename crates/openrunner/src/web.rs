//! The HTTP server of the web interface and of MCP. It listens on a loopback
//! address; HTTPS and the address outside of the host come from a proxy in
//! front of it.
//!
//! A request is answered only under a name the server knows, so that a page
//! whose name was pointed at this host cannot use it, and a request that
//! changes something must come from a page of the server itself or from an
//! MCP client with the token. The web interface is there only with a login,
//! and MCP only with a token.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::convert::Infallible;
use std::error::Error;
use std::fmt;
use std::io;
use std::net::SocketAddr;
use std::num::{NonZeroU32, NonZeroUsize};
use std::rc::Rc;
use std::str::FromStr;
use std::time::Duration;

use http_body_util::{BodyExt, Full, LengthLimitError, Limited};
use hyper::body::{Body, Bytes, Incoming};
use hyper::header::{self, HeaderMap, HeaderName, HeaderValue};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::upgrade::OnUpgrade;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use openrunner_protocol::link::{CallError, Caller, Pace};
use openrunner_protocol::websocket;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, watch};
use tokio::task::{AbortHandle, JoinError, JoinSet};
use tokio::time::Instant;

use crate::access::{Access, SESSION_LIFE, User};
use crate::app_connect::{self, Created};
use crate::app_page::{self, Told};
use crate::center::{self, Center, CenterError, Join, Known};
use crate::command::Terminal;
use crate::config::LogLevel;
use crate::distribution::Rule;
use crate::github_app::AppStoreError;
use crate::history_reader::{Cursor, JobFilter, ReadError};
use crate::manage::Manager;
use crate::mcp;
use crate::member;
use crate::operation::{Operation, OperationError};
use crate::password::PasswordError;
use crate::restart::RestartError;
use crate::serve::{one_line, turned};
use crate::settings::{EXTRA_ENV, SettingsChange, SettingsError};
use crate::sso;
use crate::web_page::{
    self, Asset, LANGUAGE_COOKIE, Language, Preferences, THEME_COOKIE, Theme, asset,
};

#[path = "web_access.rs"]
mod paths;

use paths::AccessPath;

const LOGIN: &str = "/api/login";
const LOGOUT: &str = "/api/logout";
const PREFERENCES: &str = "/api/preferences";

/// The prefix binds the cookie to this one host name and to HTTPS.
const COOKIE: &str = "__Host-openrunner";

/// How long the browser keeps the theme and the language.
const PREFERENCE_LIFE: Duration = Duration::from_hours(365 * 24);

/// The connections at once. When all places are taken, a new one gets the place
/// of the oldest one that has shown no session and no token.
const MAX_CONNECTIONS: usize = 64;
const MAX_BODY: usize = 64 * 1024;
/// The most a connection keeps of a request that is read, headers included.
pub(crate) const MAX_BUFFER: usize = 16 * 1024;
/// The most bytes of a log or a summary in one answer to the page.
const TEXT_PART: u64 = 256 * 1024;
/// How long a client may take to send the headers of its next request.
pub(crate) const HEADER_LIMIT: Duration = Duration::from_secs(10);
/// How long a request may take from its headers to its answer.
const REQUEST_LIMIT: Duration = Duration::from_secs(30);
/// How long the browser waits for the App that GitHub registered.
const TAKING_LIMIT: Duration = Duration::from_secs(5);
/// The wait after a connection could not be taken, since the next one may
/// fail at once too.
pub(crate) const ACCEPT_WAIT: Duration = Duration::from_secs(1);

/// The headers of every answer. A file of the page has another
/// `Cache-Control`.
pub(crate) const HEADERS: [(HeaderName, &str); 5] = [
    (
        header::CONTENT_SECURITY_POLICY,
        "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; \
         img-src 'self'; font-src 'self'; frame-ancestors 'none'; base-uri 'none'; \
         form-action https://github.com",
    ),
    (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
    (header::X_FRAME_OPTIONS, "DENY"),
    (header::REFERRER_POLICY, "no-referrer"),
    (header::CACHE_CONTROL, "no-store"),
];

pub(crate) type Answer = Response<Full<Bytes>>;

/// A request that is not carried out. The code names the reason for the
/// page, which has the text in the language of the reader, and for an MCP
/// client.
pub(crate) struct Refusal {
    status: StatusCode,
    code: &'static str,
    /// The setting the reason is about.
    key: Option<&'static str>,
    /// A header that tells how the path is used.
    header: Option<(HeaderName, &'static str)>,
    /// What failed in the server, for its log and not for the client.
    pub(crate) failure: Option<String>,
}

impl Refusal {
    const fn new(status: StatusCode, code: &'static str) -> Self {
        Self {
            status,
            code,
            key: None,
            header: None,
            failure: None,
        }
    }

    pub(crate) fn internal(failure: &impl fmt::Display) -> Self {
        Self {
            failure: Some(failure.to_string()),
            ..Self::new(StatusCode::INTERNAL_SERVER_ERROR, "internal")
        }
    }

    /// What the client is told.
    pub(crate) fn shown(&self) -> Value {
        match self.key {
            Some(key) => json!({ "error": self.code, "key": key }),
            None => json!({ "error": self.code }),
        }
    }
}

impl From<ReadError> for Refusal {
    fn from(error: ReadError) -> Self {
        match error {
            ReadError::NotFound => NOT_FOUND,
            error => Self::internal(&error),
        }
    }
}

impl From<RestartError> for Refusal {
    fn from(error: RestartError) -> Self {
        match error {
            RestartError::NoLink => NO_RESTART,
            RestartError::Settings(reason) => Self {
                key: reason.key(),
                failure: Some(reason.to_string()),
                ..CANNOT_START
            },
        }
    }
}

impl From<SettingsError> for Refusal {
    fn from(error: SettingsError) -> Self {
        let reason = Some(error.to_string());
        let of = |key, refusal| Self { key, ..refusal };
        let logged = |key, refusal| Self {
            key,
            failure: reason,
            ..refusal
        };
        match error {
            SettingsError::Unusable(error) => logged(error.key(), BROKEN_FILE),
            SettingsError::Start(error) => logged(error.key(), CANNOT_SERVE),
            SettingsError::File(error) => Self::internal(&error),
            SettingsError::Locked(key) => of(Some(key), LOCKED),
            SettingsError::Type(key) => of(Some(key), INVALID_SETTING),
            SettingsError::Invalid(error) => of(error.key(), INVALID_SETTING),
            SettingsError::Changed => FILE_CHANGED,
            SettingsError::ReadOnly => READ_ONLY,
            SettingsError::Unknown => BAD_REQUEST,
            SettingsError::TooLarge => TOO_LARGE,
        }
    }
}

impl From<AppStoreError> for Refusal {
    fn from(error: AppStoreError) -> Self {
        match error {
            AppStoreError::Connected => APP_CONNECTED,
            AppStoreError::Full => TOO_MANY_ACCOUNTS,
            AppStoreError::Unknown => UNKNOWN_ACCOUNT,
            AppStoreError::Organization => INVALID_ORGANIZATION,
            error => Self::internal(&error),
        }
    }
}

impl From<OperationError> for Refusal {
    fn from(error: OperationError) -> Self {
        match error {
            OperationError::Busy => OPERATION_RUNS,
            OperationError::Restarting => RESTARTING,
            OperationError::Unknown => UNKNOWN_REGISTRATION,
            OperationError::Token => ONE_TOKEN,
            OperationError::Label => LONG_LABEL,
            OperationError::NoNewVersion => NO_NEW_VERSION,
            OperationError::CannotInstall => CANNOT_INSTALL,
            OperationError::App(error) => error.into(),
            OperationError::State => WRONG_STATE,
            OperationError::Restart(error) => error.into(),
            error @ (OperationError::Store(_)
            | OperationError::Random(_)
            | OperationError::Ended) => Self::internal(&error),
        }
    }
}

impl From<CenterError> for Refusal {
    fn from(error: CenterError) -> Self {
        match error {
            CenterError::Code => WRONG_CODE,
            CenterError::Name => INVALID_NAME,
            CenterError::Taken => NAME_TAKEN,
            CenterError::Full => TOO_MANY_SERVERS,
            CenterError::IsMember => IS_MEMBER,
            CenterError::Rule => BAD_REQUEST,
            CenterError::Gone => UNKNOWN_SERVER,
            error @ (CenterError::File(_) | CenterError::Broken(_) | CenterError::Random(_)) => {
                Self::internal(&error)
            }
        }
    }
}

const WRONG_PASSWORD: Refusal = Refusal::new(StatusCode::FORBIDDEN, "wrong_password");
pub(crate) const UNKNOWN_SERVER: Refusal = Refusal::new(StatusCode::NOT_FOUND, "unknown_server");
pub(crate) const SERVER_OFFLINE: Refusal =
    Refusal::new(StatusCode::SERVICE_UNAVAILABLE, "server_offline");
const SERVER_TIMEOUT: Refusal = Refusal::new(StatusCode::GATEWAY_TIMEOUT, "server_timeout");
const SERVER_TOO_OLD: Refusal = Refusal::new(StatusCode::CONFLICT, "server_too_old");
pub(crate) const BAD_SERVER: Refusal = Refusal::new(StatusCode::BAD_GATEWAY, "bad_server");
/// Tells that a center may not change this on a member.
pub(crate) const LOCAL_ONLY: Refusal = Refusal {
    status: StatusCode::CONFLICT,
    code: "local_only",
    key: Some(EXTRA_ENV),
    header: None,
    failure: None,
};
const WRONG_CODE: Refusal = Refusal::new(StatusCode::UNAUTHORIZED, "wrong_code");
const INVALID_NAME: Refusal = Refusal::new(StatusCode::UNPROCESSABLE_ENTITY, "invalid_name");
const NAME_TAKEN: Refusal = Refusal::new(StatusCode::CONFLICT, "name_taken");
const IS_MEMBER: Refusal = Refusal::new(StatusCode::CONFLICT, "is_member");
const TOO_MANY_SERVERS: Refusal = Refusal::new(StatusCode::CONFLICT, "too_many_servers");
/// Tells a member that it was removed, so that it closes what it opened.
const REMOVED_MEMBER: Refusal = Refusal::new(StatusCode::UNAUTHORIZED, member::REMOVED);
/// Tells a server that the center does not know its token.
const NO_MEMBER: Refusal = Refusal::new(StatusCode::UNAUTHORIZED, "no_member");
pub(crate) const BAD_REQUEST: Refusal = Refusal::new(StatusCode::BAD_REQUEST, "bad_request");
const WRONG_LOGIN: Refusal = Refusal::new(StatusCode::UNAUTHORIZED, "wrong_login");
const SIGNED_OUT: Refusal = Refusal::new(StatusCode::UNAUTHORIZED, "signed_out");
const UNKNOWN_HOST: Refusal = Refusal::new(StatusCode::FORBIDDEN, "unknown_host");
const WRONG_ORIGIN: Refusal = Refusal::new(StatusCode::FORBIDDEN, "wrong_origin");
const NOT_FOUND: Refusal = Refusal::new(StatusCode::NOT_FOUND, "not_found");
pub(crate) const NOT_RUNNING: Refusal = Refusal::new(StatusCode::CONFLICT, "not_running");
const NO_RESTART: Refusal = Refusal::new(StatusCode::CONFLICT, "no_restart");
const CANNOT_START: Refusal = Refusal::new(StatusCode::CONFLICT, "cannot_start");
const BROKEN_FILE: Refusal = Refusal::new(StatusCode::CONFLICT, "broken_file");
const CANNOT_SERVE: Refusal = Refusal::new(StatusCode::CONFLICT, "cannot_serve");
const LOCKED: Refusal = Refusal::new(StatusCode::CONFLICT, "locked");
const FILE_CHANGED: Refusal = Refusal::new(StatusCode::CONFLICT, "file_changed");
const READ_ONLY: Refusal = Refusal::new(StatusCode::CONFLICT, "read_only");
const INVALID_SETTING: Refusal = Refusal::new(StatusCode::UNPROCESSABLE_ENTITY, "invalid_setting");
const OPERATION_RUNS: Refusal = Refusal::new(StatusCode::CONFLICT, "operation_runs");
const RESTARTING: Refusal = Refusal::new(StatusCode::CONFLICT, "restarting");
const UNKNOWN_REGISTRATION: Refusal = Refusal::new(StatusCode::NOT_FOUND, "unknown_registration");
const ONE_TOKEN: Refusal = Refusal::new(StatusCode::UNPROCESSABLE_ENTITY, "one_token");
const LONG_LABEL: Refusal = Refusal::new(StatusCode::UNPROCESSABLE_ENTITY, "long_label");
const NO_NEW_VERSION: Refusal = Refusal::new(StatusCode::CONFLICT, "no_new_version");
const CANNOT_INSTALL: Refusal = Refusal::new(StatusCode::CONFLICT, "cannot_install");
const APP_CONNECTED: Refusal = Refusal::new(StatusCode::CONFLICT, "app_connected");
const TOO_MANY_ACCOUNTS: Refusal = Refusal::new(StatusCode::CONFLICT, "too_many_accounts");
const UNKNOWN_ACCOUNT: Refusal = Refusal::new(StatusCode::NOT_FOUND, "unknown_account");
const INVALID_ORGANIZATION: Refusal =
    Refusal::new(StatusCode::UNPROCESSABLE_ENTITY, "invalid_organization");
const WRONG_STATE: Refusal = Refusal::new(StatusCode::FORBIDDEN, "wrong_state");
const TIMEOUT: Refusal = Refusal::new(StatusCode::REQUEST_TIMEOUT, "timeout");
const TOO_LARGE: Refusal = Refusal::new(StatusCode::PAYLOAD_TOO_LARGE, "too_large");
const NOT_JSON: Refusal = Refusal::new(StatusCode::UNSUPPORTED_MEDIA_TYPE, "not_json");

#[derive(Deserialize)]
struct Login {
    user: String,
    password: String,
}

/// What each connection needs of the server.
struct Site {
    access: Rc<Access>,
    manager: Rc<Manager>,
    /// The `host:port` names of the listener.
    names: [String; 2],
    /// Lines for the log of the service.
    log_lines: mpsc::UnboundedSender<(LogLevel, String)>,
    links: mpsc::UnboundedSender<MemberLink>,
    strangers: RefCell<BTreeMap<Place, AbortHandle>>,
}

/// The number of a connection, a later one for a newer connection.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Place(u64);

/// The connection of a member that is about to change to a websocket.
struct MemberLink {
    member: String,
    upgrade: OnUpgrade,
}

/// The longest text of one failure in the log.
const LINE_LIMIT: usize = 1_000;

/// `text` as one line of the log. It can hold the whole page that another
/// server answered with.
fn as_line(text: &str) -> String {
    match text.char_indices().nth(LINE_LIMIT) {
        Some((end, _)) => one_line(&text[..end]) + "...",
        None => one_line(text),
    }
}

impl Site {
    fn log(&self, level: LogLevel, line: &str) {
        // The receiver is gone only when the server ends.
        self.log_lines.send((level, as_line(line))).ok();
    }

    /// Keeps the connection of `request`, which has shown a session or a
    /// token, until it ends.
    fn keep<B>(&self, request: &Request<B>) {
        if let Some(place) = request.extensions().get::<Place>() {
            self.strangers.borrow_mut().remove(place);
        }
    }

    /// Ends the oldest connection that has shown neither.
    fn end_stranger(&self) {
        if let Some((_, stranger)) = self.strangers.borrow_mut().pop_first() {
            stranger.abort();
        }
    }

    /// Tells that the server had an error.
    fn fail(&self, failure: &str) {
        self.log(LogLevel::Error, &told_as_error(failure));
    }

    fn is_host(&self, host: &str) -> bool {
        let url = self.access.url();
        let outside = url.as_deref().and_then(|url| url.strip_prefix("https://"));
        self.names
            .iter()
            .map(String::as_str)
            .chain(outside)
            .any(|name| name.eq_ignore_ascii_case(host))
    }

    /// The port counts: another server of this host is another origin.
    fn is_origin(&self, origin: &str) -> bool {
        let local = origin.strip_prefix("http://");
        self.names.iter().any(|name| local == Some(name))
            || self.access.url().as_deref() == Some(origin)
    }

    /// The origin of the pages for a client that names the server `host`,
    /// which is a name of the server. A proxy may send its own name, so the
    /// public address goes first.
    fn origin_of(&self, host: &str) -> String {
        let public = self.access.url();
        public.unwrap_or_else(|| format!("http://{}", host.to_ascii_lowercase()))
    }
}

fn told_as_error(failure: &str) -> String {
    format!("The web server had an error: {failure}")
}

/// The names a browser on this host has for the server at `address`; it
/// leaves the default port out.
pub(crate) fn local_names(address: SocketAddr) -> [String; 2] {
    let ip = match address {
        SocketAddr::V4(address) => address.ip().to_string(),
        SocketAddr::V6(address) => format!("[{}]", address.ip()),
    };
    let port = match address.port() {
        80 => String::new(),
        port => format!(":{port}"),
    };
    [format!("{ip}{port}"), format!("localhost{port}")]
}

/// Serves until `shutdown` turns true, which also cuts the open
/// connections. It runs in a `LocalSet`. What fails is written to
/// `terminal`, and the server goes on.
///
/// # Errors
///
/// Fails when the listener has no address or a line cannot be written.
pub async fn serve<T: Terminal>(
    listener: TcpListener,
    access: Rc<Access>,
    manager: Rc<Manager>,
    mut shutdown: watch::Receiver<bool>,
    terminal: &Rc<RefCell<T>>,
) -> io::Result<()> {
    let (log_lines, mut told) = mpsc::unbounded_channel();
    let (links, mut linked) = mpsc::unbounded_channel();
    let center = Rc::clone(manager.center());
    // The access lives longer than the operations of the manager may.
    let ways = Rc::downgrade(&manager);
    access.on_change(move || {
        ways.upgrade().inspect(|manager| manager.end_open_ways());
    });
    // They count apart from the connections of browsers. There are at most
    // as many as members, since a new one of a member ends its old one.
    let mut members = JoinSet::new();
    let site = Rc::new(Site {
        links,
        access,
        manager,
        names: local_names(listener.local_addr()?),
        log_lines,
        strangers: RefCell::default(),
    });
    let mut connections = JoinSet::new();
    let mut accept_from = Instant::now();
    let mut next = Place(0);
    loop {
        let can_accept = can_accept(&connections, &site);
        let failure = tokio::select! {
            () = turned(&mut shutdown) => return Ok(()),
            Some(ended) = connections.join_next() => broken(ended),
            Some((level, line)) = told.recv() => {
                terminal.borrow_mut().log(level, &line)?;
                None
            }
            Some(link) = linked.recv() => {
                members.spawn_local(keep_member(link, Rc::clone(&center), Rc::clone(&site)));
                None
            }
            Some(ended) = members.join_next() => match ended {
                Ok(Some(line)) => {
                    // The member connects again by itself.
                    terminal.borrow_mut().log(LogLevel::Warn, &line)?;
                    None
                }
                Ok(None) => None,
                Err(error) => Some(error.to_string()),
            },
            stream = accept(&listener, accept_from), if can_accept => {
                match stream {
                    Ok(stream) => {
                        take(stream, next, &mut connections, &site);
                        next = Place(next.0 + 1);
                        None
                    }
                    Err(error) => {
                        accept_from = Instant::now() + ACCEPT_WAIT;
                        Some(error.to_string())
                    }
                }
            }
        };
        if let Some(failure) = failure {
            terminal
                .borrow_mut()
                .write_error(&told_as_error(&failure))?;
        }
    }
}

/// Whether a new connection finds a place, its own or the one of a stranger.
fn can_accept(connections: &JoinSet<()>, site: &Site) -> bool {
    connections.len() < MAX_CONNECTIONS || !site.strangers.borrow().is_empty()
}

/// Serves `stream` as a stranger.
fn take(stream: TcpStream, place: Place, connections: &mut JoinSet<()>, site: &Rc<Site>) {
    if connections.len() >= MAX_CONNECTIONS {
        site.end_stranger();
    }
    let task = connections.spawn_local(serve_connection(stream, Rc::clone(site), place));
    site.strangers.borrow_mut().insert(place, task);
}

/// Why a connection broke; none for one that ended or lost its place.
fn broken(ended: Result<(), JoinError>) -> Option<String> {
    let failure = ended.err().filter(|error| !error.is_cancelled());
    failure.map(|error| error.to_string())
}

async fn accept(listener: &TcpListener, from: Instant) -> io::Result<TcpStream> {
    tokio::time::sleep_until(from).await;
    listener.accept().await.map(|(stream, _)| stream)
}

/// Keeps the connection of a member until it ends, and gives why it broke.
async fn keep_member(link: MemberLink, center: Rc<Center>, site: Rc<Site>) -> Option<String> {
    let tell = |error| {
        let name = center.name_of(&link.member);
        let failure = format!("The state of the server {name} was not written: {error}");
        site.log(LogLevel::Warn, &failure);
    };
    let kept = match link.upgrade.await {
        Ok(stream) => {
            let stream = TokioIo::new(stream);
            let kept = center.keep(&link.member, stream, Pace::USUAL, &tell).await;
            kept.map_err(|error| member::reason(&error))
        }
        Err(error) => Err(member::reason(&error)),
    };
    let failure = kept.err()?;
    let name = center.name_of(&link.member);
    Some(format!(
        "The connection of the server {name} ended: {failure}"
    ))
}

async fn serve_connection(stream: TcpStream, site: Rc<Site>, place: Place) {
    let service = service_fn(|mut request: Request<Incoming>| {
        request.extensions_mut().insert(place);
        let site = Rc::clone(&site);
        async move { Ok::<_, Infallible>(answer(request, &site).await) }
    });
    let connection = http1::Builder::new()
        .timer(TokioTimer::new())
        .header_read_timeout(HEADER_LIMIT)
        .max_buf_size(MAX_BUFFER)
        .serve_connection(TokioIo::new(stream), service)
        .with_upgrades();
    // It fails when the client goes away or sends no request, and then
    // nobody is left to answer.
    connection.await.ok();
    site.strangers.borrow_mut().remove(&place);
}

async fn answer(request: Request<Incoming>, site: &Site) -> Answer {
    let routed = tokio::time::timeout(REQUEST_LIMIT, route(request, site)).await;
    let mut answer = match routed.unwrap_or(Err(TIMEOUT)) {
        Ok(answer) => answer,
        Err(refusal) => {
            let answer = refused(&refusal);
            if let Some(failure) = refusal.failure {
                site.fail(&failure);
            }
            answer
        }
    };
    for (name, value) in HEADERS {
        // Only a file of the page sets one of them itself.
        answer
            .headers_mut()
            .entry(name)
            .or_insert(HeaderValue::from_static(value));
    }
    answer
}

/// The answer with a file of the page. A browser stores it and asks at each
/// use whether it is still the current one, because a file keeps its name
/// when a new version of the program changes it.
fn file_answer(asset: &'static Asset, headers: &HeaderMap) -> Result<Answer, Refusal> {
    let mut answer = if web_page::is_stored(headers) {
        let mut unchanged = Answer::default();
        *unchanged.status_mut() = StatusCode::NOT_MODIFIED;
        unchanged
    } else {
        let packed = asset
            .gzip(headers)
            .map_err(|error| Refusal::internal(&error))?;
        let mut whole = text_answer(asset.kind, packed.unwrap_or(asset.content));
        if packed.is_some() {
            let gzip = HeaderValue::from_static("gzip");
            whole.headers_mut().insert(header::CONTENT_ENCODING, gzip);
        }
        whole
    };
    let tag = HeaderValue::from_str(web_page::tag()).map_err(|error| Refusal::internal(&error))?;
    let headers = answer.headers_mut();
    headers.insert(header::ETAG, tag);
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    headers.insert(header::VARY, HeaderValue::from_static("accept-encoding"));
    Ok(answer)
}

/// The answer to a refused request. It closes the connection, which gives
/// its place to the next client.
fn refused(refusal: &Refusal) -> Answer {
    let mut answer = json_answer(&refusal.shown());
    *answer.status_mut() = refusal.status;
    let headers = answer.headers_mut();
    headers.insert(header::CONNECTION, HeaderValue::from_static("close"));
    if let Some((name, value)) = &refusal.header {
        headers.insert(name, HeaderValue::from_static(value));
    }
    answer
}

fn json_answer(value: &Value) -> Answer {
    text_answer("application/json", value.to_string())
}

fn serialized(read: Result<impl Serialize, ReadError>) -> Result<Answer, Refusal> {
    let text = serde_json::to_string(&read?).map_err(|error| Refusal::internal(&error))?;
    Ok(text_answer("application/json", text))
}

pub(crate) fn text_answer(kind: &'static str, text: impl Into<Bytes>) -> Answer {
    let mut answer = Response::new(Full::new(text.into()));
    answer
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(kind));
    answer
}

/// The body of a request, from a client or from the center.
trait Sent: Body<Error: Into<Box<dyn Error + Send + Sync>>> {}

impl<B: Body<Error: Into<Box<dyn Error + Send + Sync>>>> Sent for B {}

/// What a path stands for.
enum Target {
    /// It is there for everyone.
    Open(Open),
    /// It needs an open session.
    Guarded(Guarded),
}

enum Open {
    Page,
    Asset(&'static Asset),
    Login,
    Logout,
    Preferences,
    /// Whether the login page offers the way through a provider.
    Sso,
    SsoStart,
    SsoCallback,
}

enum Guarded {
    Session,
    /// The login of the web interface itself.
    Access(AccessPath),
    Status,
    Jobs,
    JobChoices,
    Job(String),
    Log(String, String),
    Summary(String, String),
    Cancel(String),
    Restart,
    Settings,
    Operation,
    Start(Start),
    ConnectApp,
    /// Ends the connection with an account at GitHub.
    RemoveAccount,
    /// Reads the repositories of the GitHub Apps at once.
    ReadApp,
    /// The servers that this one manages.
    Servers,
    /// Makes the code with which a server joins.
    ServerCode,
    RemoveServer,
    /// Changes which repositories a server may have.
    ServerRule,
    /// A path of the server with this id.
    OfServer(String, Box<Self>),
}

/// A path that starts an operation.
enum Start {
    AddRegistration,
    RemoveRegistration,
    Update,
    /// Takes the GitHub App that was registered.
    App,
}

impl Target {
    fn of(path: &str) -> Option<Self> {
        let open = match path {
            "/" => Some(Open::Page),
            LOGIN => Some(Open::Login),
            LOGOUT => Some(Open::Logout),
            PREFERENCES => Some(Open::Preferences),
            "/api/sso" => Some(Open::Sso),
            "/api/sso/start" => Some(Open::SsoStart),
            sso::CALLBACK => Some(Open::SsoCallback),
            _ => asset(path).map(Open::Asset),
        };
        open.map(Self::Open)
            .or_else(|| Guarded::of(path).map(Self::Guarded))
    }

    /// The methods it takes, as the `Allow` header names them.
    fn methods(&self) -> &'static str {
        match self {
            Self::Guarded(guarded) => guarded.methods(),
            Self::Open(Open::Login | Open::Logout | Open::Preferences | Open::SsoStart) => "POST",
            Self::Open(Open::Page | Open::Asset(_) | Open::Sso | Open::SsoCallback) => "GET",
        }
    }
}

impl Guarded {
    fn of(path: &str) -> Option<Self> {
        let parts: Vec<&str> = path.strip_prefix("/api/")?.split('/').collect();
        match parts[..] {
            ["session"] => Some(Self::Session),
            ["access", ref rest @ ..] => AccessPath::of(rest).map(Self::Access),
            ["status"] => Some(Self::Status),
            ["restart"] => Some(Self::Restart),
            ["settings"] => Some(Self::Settings),
            ["operation"] => Some(Self::Operation),
            ["update"] => Some(Self::Start(Start::Update)),
            ["registrations", "add"] => Some(Self::Start(Start::AddRegistration)),
            ["registrations", "remove"] => Some(Self::Start(Start::RemoveRegistration)),
            ["github-app", "connect"] => Some(Self::ConnectApp),
            ["github-app", "created"] => Some(Self::Start(Start::App)),
            ["github-app", "read"] => Some(Self::ReadApp),
            ["accounts", "remove"] => Some(Self::RemoveAccount),
            ["jobs"] => Some(Self::Jobs),
            ["job-choices"] => Some(Self::JobChoices),
            ["jobs", id] => Some(Self::Job(id.to_owned())),
            ["jobs", id, "cancel"] => Some(Self::Cancel(id.to_owned())),
            ["jobs", id, "logs", step] => Some(Self::Log(id.to_owned(), step.to_owned())),
            ["jobs", id, "summaries", step] => Some(Self::Summary(id.to_owned(), step.to_owned())),
            ["servers"] => Some(Self::Servers),
            ["servers", "code"] => Some(Self::ServerCode),
            ["servers", "remove"] => Some(Self::RemoveServer),
            ["servers", "rule"] => Some(Self::ServerRule),
            // Looked at before the rest is read, since everybody can send a
            // long address with one server inside the other.
            ["servers", _, "servers", ..] => None,
            ["servers", id, ref rest @ ..] => {
                let path = ["/api/", &rest.join("/")].concat();
                let asked = Self::of(&path).filter(Self::is_for_center)?;
                Some(Self::OfServer(id.to_owned(), Box::new(asked)))
            }
            _ => None,
        }
    }

    /// Whether a center may ask a member for it.
    fn is_for_center(&self) -> bool {
        match self {
            Self::Status
            | Self::Jobs
            | Self::JobChoices
            | Self::Job(_)
            | Self::Log(..)
            | Self::Summary(..)
            | Self::Cancel(_)
            | Self::Restart
            | Self::Settings
            | Self::Operation
            | Self::Start(Start::AddRegistration | Start::RemoveRegistration | Start::Update) => {
                true
            }
            // A member has no user, no App and no members of its own there.
            Self::Session
            | Self::Access(_)
            | Self::Start(Start::App)
            | Self::ConnectApp
            | Self::RemoveAccount
            | Self::ReadApp
            | Self::Servers
            | Self::ServerCode
            | Self::RemoveServer
            | Self::ServerRule
            | Self::OfServer(..) => false,
        }
    }

    /// The methods it takes, as the `Allow` header names them.
    fn methods(&self) -> &'static str {
        match self {
            Self::OfServer(_, asked) => asked.methods(),
            Self::Access(path) => path.methods(),
            Self::Settings => "GET, PUT",
            Self::Cancel(_)
            | Self::Restart
            | Self::Start(_)
            | Self::ConnectApp
            | Self::RemoveAccount
            | Self::ReadApp
            | Self::ServerCode
            | Self::RemoveServer
            | Self::ServerRule => "POST",
            Self::Session
            | Self::Status
            | Self::Jobs
            | Self::JobChoices
            | Self::Job(_)
            | Self::Log(..)
            | Self::Summary(..)
            | Self::Operation
            | Self::Servers => "GET",
        }
    }
}

/// Refuses a request that does not come from an MCP client with the token. A
/// client that is no browser has no origin to name. The body is not read
/// before.
fn check_client<B>(request: &Request<B>, site: &Site) -> Result<(), Refusal> {
    let headers = request.headers();
    check_host(headers, site)?;
    if headers.contains_key(header::ORIGIN) {
        check_origin(headers, site)?;
    }
    if !site.access.has_mcp_token() {
        return Err(NOT_FOUND);
    }
    check_method(request, "POST")?;
    if bearer(headers).is_some_and(|token| site.access.is_mcp_token(token)) {
        return Ok(());
    }
    Err(Refusal {
        header: Some((header::WWW_AUTHENTICATE, "Bearer")),
        ..Refusal::new(StatusCode::UNAUTHORIZED, "wrong_token")
    })
}

fn bearer(headers: &HeaderMap) -> Option<&str> {
    let (scheme, token) = only_value(headers, &header::AUTHORIZATION)?.split_once(' ')?;
    scheme.eq_ignore_ascii_case("bearer").then_some(token)
}

/// Answers an MCP client.
async fn answer_mcp(request: Request<Incoming>, site: &Site) -> Result<Answer, Refusal> {
    check_client(&request, site)?;
    site.keep(&request);
    let headers = request.headers().clone();
    // The client reaches the server under this name, which was checked.
    let host = only_value(&headers, &header::HOST).unwrap_or_default();
    let origin = site.origin_of(host);
    let body = read_json(request).await?;
    let reply = mcp::answer(&headers, &body, &site.manager, &origin).await;
    if let Some(failure) = reply.failure {
        site.fail(&failure);
    }
    let mut answer = match reply.body {
        Some(body) => json_answer(&body),
        None => Response::new(Full::default()),
    };
    *answer.status_mut() = reply.status;
    Ok(answer)
}

/// Refuses what a page sends to a path of other servers: a server is no
/// browser and names no origin.
fn check_server<B>(request: &Request<B>, site: &Site) -> Result<(), Refusal> {
    check_host(request.headers(), site)?;
    // Without a login no server has anything to do here.
    if !site.access.has_login() {
        return Err(NOT_FOUND);
    }
    if request.headers().contains_key(header::ORIGIN) {
        return Err(WRONG_ORIGIN);
    }
    Ok(())
}

/// Takes a server that brings a code of this center as a member.
async fn join(request: Request<Incoming>, site: &Site) -> Result<Answer, Refusal> {
    check_server(&request, site)?;
    check_method(&request, "POST")?;
    let join: Join = read_as(request).await?;
    serialized(Ok(site.manager.center().join(&join)?))
}

/// Lets the member with the token of the request leave.
fn leave(request: &Request<Incoming>, site: &Site) -> Result<Answer, Refusal> {
    check_server(request, site)?;
    check_method(request, "POST")?;
    let token = bearer(request.headers()).ok_or(NO_MEMBER)?;
    let center = site.manager.center();
    match center.known(token)? {
        Known::Member(member) => center.remove(&member)?,
        Known::Removed => return Err(REMOVED_MEMBER),
        Known::Nobody => return Err(NO_MEMBER),
    };
    Ok(json_answer(&json!({})))
}

/// Changes the connection of a member with its token to a websocket.
fn link(mut request: Request<Incoming>, site: &Site) -> Result<Answer, Refusal> {
    check_server(&request, site)?;
    check_method(&request, "GET")?;
    let token = bearer(request.headers()).ok_or(NO_MEMBER)?;
    let member = match site.manager.center().known(token)? {
        Known::Member(member) => member,
        Known::Removed => return Err(REMOVED_MEMBER),
        Known::Nobody => return Err(NO_MEMBER),
    };
    let accept = websocket::accept(request.headers()).ok_or(BAD_REQUEST)?;
    let accept = HeaderValue::from_str(&accept).map_err(|error| Refusal::internal(&error))?;
    let upgrade = hyper::upgrade::on(&mut request);
    // The receiver is gone only when the server ends.
    site.links.send(MemberLink { member, upgrade }).ok();
    let mut answer = Response::new(Full::default());
    *answer.status_mut() = StatusCode::SWITCHING_PROTOCOLS;
    let headers = answer.headers_mut();
    headers.insert(header::CONNECTION, HeaderValue::from_static("Upgrade"));
    headers.insert(header::UPGRADE, HeaderValue::from_static("websocket"));
    headers.insert(header::SEC_WEBSOCKET_ACCEPT, accept);
    Ok(answer)
}

async fn route(request: Request<Incoming>, site: &Site) -> Result<Answer, Refusal> {
    match request.uri().path() {
        mcp::PATH => return answer_mcp(request, site).await,
        center::JOIN_PATH => return join(request, site).await,
        center::LINK_PATH => return link(request, site),
        center::LEAVE_PATH => return leave(&request, site),
        sso::NOTICE => return paths::hear(request, site).await,
        _ => {}
    }
    check_source(&request, site)?;
    if let Some(answer) = app_page(&request, site).await? {
        return Ok(answer);
    }
    if !site.access.has_login() {
        return Err(NOT_FOUND);
    }
    let target = Target::of(request.uri().path()).ok_or(NOT_FOUND)?;
    check_method(&request, target.methods())?;
    match target {
        Target::Open(open) => answer_open(open, request, site).await,
        Target::Guarded(guarded) => answer_guarded(guarded, request, site).await,
    }
}

/// Answers a page that connects a GitHub App for an admin without an open
/// session; none for another path. A secret of the address stands for the
/// session: the one of the page that sends the form, and the one of the
/// form in the answer of GitHub. Without a form that is out, no address
/// leads to a page.
async fn app_page<B>(request: &Request<B>, site: &Site) -> Result<Option<Answer>, Refusal> {
    const UNKNOWN: (StatusCode, Told) = (StatusCode::NOT_FOUND, Told::Unknown);
    let path = request.uri().path();
    let start = path.strip_prefix(app_connect::START);
    if start.is_none() && path != app_connect::CREATED && path != app_page::STYLE_PATH {
        return Ok(None);
    }
    check_method(request, "GET")?;
    if path == app_page::STYLE_PATH {
        return Ok(Some(app_page::style()));
    }
    let (status, told) = if let Some(secret) = start {
        let form = site.manager.connect_page(secret);
        form.map_or(UNKNOWN, |form| (StatusCode::OK, Told::Start(form)))
    } else {
        let created = request.uri().query().and_then(Created::of_query);
        match created {
            Some(created) => taken(created, site).await,
            None => UNKNOWN,
        }
    };
    Ok(Some(told.answer(status, request.headers())))
}

/// Takes the App that GitHub `created`, and tells the browser how that went.
/// A GitHub that is slow keeps the browser only for [`TAKING_LIMIT`].
async fn taken(created: Created, site: &Site) -> (StatusCode, Told) {
    match site.manager.finish_connect(created) {
        Ok(started) => {
            let ended = site.manager.connected(started.id);
            match tokio::time::timeout(TAKING_LIMIT, ended).await {
                Ok(Some(app)) => (StatusCode::OK, Told::Connected(app)),
                Ok(None) => (StatusCode::BAD_GATEWAY, Told::Failed),
                Err(_) => (StatusCode::OK, Told::Taking),
            }
        }
        Err(OperationError::State) => (StatusCode::NOT_FOUND, Told::Unknown),
        // The form stays out, so the same address is good again.
        Err(OperationError::Busy) => (StatusCode::SERVICE_UNAVAILABLE, Told::Busy),
        Err(error) => {
            let failure = format!("the GitHub App was not connected: {error}");
            site.fail(&failure);
            (StatusCode::CONFLICT, Told::Failed)
        }
    }
}

async fn answer_open(
    open: Open,
    request: Request<Incoming>,
    site: &Site,
) -> Result<Answer, Refusal> {
    let access = &site.access;
    match open {
        Open::Page => Ok(text_answer(
            "text/html; charset=utf-8",
            web_page::page(request.headers()),
        )),
        Open::Asset(asset) => file_answer(asset, request.headers()),
        Open::Login => login(request, access).await,
        Open::Logout => paths::sign_out(&request, site).await,
        Open::Preferences => preferences(request).await,
        Open::Sso => Ok(paths::state(access)),
        Open::SsoStart => paths::start(request, access).await,
        Open::SsoCallback => paths::finish(&request, site).await,
    }
}

/// Answers a request that has an open session, and only that. The cookie is
/// set again, so that it lasts as long as the session does.
async fn answer_guarded(
    guarded: Guarded,
    request: Request<Incoming>,
    site: &Site,
) -> Result<Answer, Refusal> {
    let token = cookie(request.headers(), COOKIE).ok_or(SIGNED_OUT)?;
    let token = token.to_owned();
    let user = site.access.user(&token).ok_or(SIGNED_OUT)?;
    site.keep(&request);
    let mut answer = match guarded {
        Guarded::Servers
        | Guarded::ServerCode
        | Guarded::RemoveServer
        | Guarded::ServerRule
        | Guarded::OfServer(..) => of_servers(guarded, request, (&token, &user), site).await?,
        Guarded::Access(path) => paths::answer(path, request, (&token, &user), site).await?,
        guarded => carry_out(guarded, request, &user.name, &site.manager).await?,
    };
    set_cookie(&mut answer, COOKIE, &token, user.left)?;
    Ok(answer)
}

/// Shows the settings, after a change with `PUT`.
async fn settings<B: Sent>(request: Request<B>, manager: &Manager) -> Result<Answer, Refusal> {
    if request.method() != Method::PUT {
        return serialized(Ok(manager.settings()?));
    }
    let change = read_as(request).await?;
    serialized(Ok(manager.change_settings(&change).await?))
}

async fn carry_out<B: Sent>(
    guarded: Guarded,
    request: Request<B>,
    user: &str,
    manager: &Manager,
) -> Result<Answer, Refusal> {
    let query = request.uri().query().unwrap_or_default();
    match guarded {
        Guarded::Settings => settings(request, manager).await,
        Guarded::Operation => operation(manager.operation().as_ref()),
        // The answer comes before the operation ends.
        Guarded::Start(start) => operation(Some(&started(start, request, manager).await?)),
        Guarded::ConnectApp | Guarded::RemoveAccount | Guarded::ReadApp => {
            of_accounts(guarded, request, manager).await
        }
        // They need more than the manager and are answered before.
        Guarded::Access(_)
        | Guarded::Servers
        | Guarded::ServerCode
        | Guarded::RemoveServer
        | Guarded::ServerRule
        | Guarded::OfServer(..) => Err(NOT_FOUND),
        Guarded::Session => Ok(json_answer(&json!({ "user": user }))),
        Guarded::Status => serialized(Ok(manager.status())),
        Guarded::Jobs => {
            let page = parameter(query, "page")?.map_or(1, NonZeroUsize::get);
            let filter = JobFilter {
                state: parameter(query, "state")?,
                repository: parameter(query, "repository")?,
                registration: parameter(query, "registration")?,
            };
            serialized(manager.jobs(page, filter).await)
        }
        Guarded::JobChoices => serialized(manager.job_choices().await),
        Guarded::Job(id) => serialized(manager.job(id).await),
        Guarded::Log(id, step) => {
            serialized(manager.log(id, step, cursor(query)?, TEXT_PART).await)
        }
        Guarded::Summary(id, step) => summary(id, step, query, manager).await,
        Guarded::Cancel(id) => cancel(&id, manager),
        Guarded::Restart => {
            manager.restart()?;
            Ok(json_answer(&json!({})))
        }
    }
}

/// Answers what changes the accounts at GitHub.
async fn of_accounts<B: Sent>(
    guarded: Guarded,
    request: Request<B>,
    manager: &Manager,
) -> Result<Answer, Refusal> {
    match guarded {
        Guarded::ConnectApp => return connect_app(request, manager).await,
        Guarded::RemoveAccount => {
            let Removed { id } = read_as(request).await?;
            manager.remove_account(&id)?;
        }
        _ => manager.read_app(),
    }
    Ok(json_answer(&json!({})))
}

/// Where the GitHub App is registered: in the account of the admin without an
/// organization.
#[derive(Deserialize)]
struct Connected {
    organization: Option<String>,
}

#[derive(Deserialize)]
struct Password {
    /// None from a person of the login provider.
    password: Option<String>,
}

#[derive(Deserialize)]
struct Ruled {
    id: String,
    rule: Rule,
}

#[derive(Deserialize)]
struct Removed {
    id: String,
}

/// Answers what the page asks about the members of this center.
async fn of_servers(
    guarded: Guarded,
    request: Request<Incoming>,
    session: (&str, &User),
    site: &Site,
) -> Result<Answer, Refusal> {
    let center = site.manager.center();
    match guarded {
        Guarded::ServerCode => server_code(request, session, site).await,
        Guarded::RemoveServer => {
            let Removed { id } = read_as(request).await?;
            changed(center.remove(&id)?)
        }
        Guarded::ServerRule => {
            let Ruled { id, rule } = read_as(request).await?;
            changed(center.set_rule(&id, rule)?)
        }
        Guarded::OfServer(id, _) => ask_member(&id, request, center).await,
        _ => serialized(Ok(
            json!({ "name": site.manager.machine(), "servers": center.servers()? }),
        )),
    }
}

/// The code with which another server joins. An open session alone gives out
/// none.
async fn server_code(
    request: Request<Incoming>,
    (token, user): (&str, &User),
    site: &Site,
) -> Result<Answer, Refusal> {
    let Password { password } = read_as(request).await?;
    paths::check_word(&site.access, token, user, password).await?;
    let code = site.manager.center().make_code()?;
    Ok(json_answer(
        &json!({ "code": code, "url": site.access.url() }),
    ))
}

/// The answer to a change of a server that was `found` or not.
fn changed(found: bool) -> Result<Answer, Refusal> {
    found.then(|| json_answer(&json!({}))).ok_or(UNKNOWN_SERVER)
}

/// The call that passes a request of the page on to a member.
pub(crate) const REQUEST: &str = "request";

/// A request of the page that a member answers.
#[derive(Serialize, Deserialize)]
struct Asked {
    method: String,
    /// With its query, as the page of the member would ask for it.
    path: String,
    #[serde(default)]
    body: Value,
}

/// The answer of a member to [`Asked`].
#[derive(Serialize, Deserialize)]
struct Replied {
    status: u16,
    body: Value,
}

/// Passes `request` on to the member `id`. Its answer is not trusted: only
/// JSON and the status go on to the page.
async fn ask_member(
    id: &str,
    request: Request<Incoming>,
    center: &Center,
) -> Result<Answer, Refusal> {
    let prefix = format!("/api/servers/{id}");
    let path = request.uri().path_and_query().map(ToString::to_string);
    let path = path.as_deref().and_then(|path| path.strip_prefix(&prefix));
    let mut asked = Asked {
        method: request.method().to_string(),
        path: ["/api", path.ok_or(NOT_FOUND)?].concat(),
        body: Value::Null,
    };
    let caller = center.caller(id).ok_or(SERVER_OFFLINE)?;
    // A request without a body names no type of one.
    if request.headers().contains_key(header::CONTENT_TYPE) {
        asked.body = read_as(request).await?;
    }
    let asked = serde_json::to_value(asked).map_err(|error| Refusal::internal(&error))?;
    trusted(call_member(&caller, REQUEST, asked).await?)
}

/// The answer of a member to the call `name`.
pub(crate) async fn call_member(
    caller: &Caller,
    name: &'static str,
    body: Value,
) -> Result<Value, Refusal> {
    let replied = caller.call(name, body).await.map_err(|error| match error {
        CallError::Offline => SERVER_OFFLINE,
        CallError::Timeout => SERVER_TIMEOUT,
    })?;
    replied.map_err(|_| SERVER_TOO_OLD)
}

/// The answer of a member as one that the page may get. The session belongs
/// to this server, so no member may end it.
fn trusted(replied: Value) -> Result<Answer, Refusal> {
    let Replied { status, body } = serde_json::from_value(replied).map_err(|_| BAD_SERVER)?;
    let is_allowed = matches!(status, 200 | 400 | 402..=599) && body["error"] != SIGNED_OUT.code;
    let status = StatusCode::from_u16(status).ok().filter(|_| is_allowed);
    let mut answer = json_answer(&body);
    *answer.status_mut() = status.ok_or(BAD_SERVER)?;
    Ok(answer)
}

/// Answers a request that the center passed on, and gives what failed in
/// this server for its log.
pub(crate) async fn answer_center(asked: Value, manager: &Manager) -> (Value, Option<String>) {
    let answered = match for_center(asked, manager).await {
        Ok(body) => (StatusCode::OK, body, None),
        Err(refusal) => (refusal.status, refusal.shown(), refusal.failure),
    };
    let (status, body, failure) = answered;
    (json!({ "status": status.as_u16(), "body": body }), failure)
}

async fn for_center(asked: Value, manager: &Manager) -> Result<Value, Refusal> {
    let asked: Asked = serde_json::from_value(asked).map_err(|_| BAD_REQUEST)?;
    let request = Request::builder()
        .method(asked.method.as_str())
        .uri(asked.path.as_str())
        .header(header::CONTENT_TYPE, "application/json")
        .body(Full::<Bytes>::from(asked.body.to_string()))
        .map_err(|_| BAD_REQUEST)?;
    let guarded = Guarded::of(request.uri().path()).filter(Guarded::is_for_center);
    let guarded = guarded.ok_or(NOT_FOUND)?;
    check_method(&request, guarded.methods())?;
    if matches!(guarded, Guarded::Settings) && changes_programs(&asked.body) {
        return Err(LOCAL_ONLY);
    }
    let answer = carry_out(guarded, request, "", manager).await?;
    let Ok(body) = answer.into_body().collect().await;
    serde_json::from_slice(&body.to_bytes()).map_err(|error| Refusal::internal(&error))
}

/// Whether the change of settings `change` names the environment of the
/// jobs. That can start any program on the host, also through a hook, so
/// only this server itself may change it. What is no change is refused when it
/// is carried out.
pub(crate) fn changes_programs(change: &Value) -> bool {
    SettingsChange::deserialize(change).is_ok_and(|change| change.names_environment())
}

/// The operation that `start` starts with the body of `request`.
async fn started<B: Sent>(
    start: Start,
    request: Request<B>,
    manager: &Manager,
) -> Result<Operation, Refusal> {
    Ok(match start {
        Start::AddRegistration => manager.add_registration(read_as(request).await?)?,
        Start::RemoveRegistration => manager.remove_registration(read_as(request).await?)?,
        Start::Update => manager.update()?,
        Start::App => manager.finish_connect(read_as(request).await?)?,
    })
}

/// The form that registers a GitHub App. GitHub sends the browser back to
/// the page that asks, which the checked `Origin` names.
async fn connect_app<B: Sent>(request: Request<B>, manager: &Manager) -> Result<Answer, Refusal> {
    let origin = only_value(request.headers(), &header::ORIGIN).ok_or(WRONG_ORIGIN)?;
    let origin = origin.to_owned();
    let Connected { organization } = read_as(request).await?;
    serialized(Ok(manager.start_connect(&origin, organization.as_deref())?))
}

fn operation(operation: Option<&Operation>) -> Result<Answer, Refusal> {
    serialized(Ok(json!({ "operation": operation })))
}

/// The part of a summary from the byte that `query` names on.
async fn summary(
    id: String,
    step: String,
    query: &str,
    manager: &Manager,
) -> Result<Answer, Refusal> {
    let offset = parameter(query, "offset")?.unwrap_or(0);
    serialized(manager.summary(id, step, offset, TEXT_PART).await)
}

/// The answer says that the job was asked to stop; its steps end after it.
fn cancel(id: &str, manager: &Manager) -> Result<Answer, Refusal> {
    if manager.cancel(id) {
        Ok(json_answer(&json!({})))
    } else {
        Err(NOT_RUNNING)
    }
}

/// The place in a log that `query` names; the start of the log without one.
fn cursor(query: &str) -> Result<Cursor, Refusal> {
    let block: Option<NonZeroU32> = parameter(query, "block")?;
    Ok(Cursor {
        block: block.map_or(Cursor::START.block, NonZeroU32::get),
        offset: parameter(query, "offset")?.unwrap_or(Cursor::START.offset),
    })
}

/// The value `name` of `query`; none when it is left out.
fn parameter<T: FromStr>(query: &str, name: &str) -> Result<Option<T>, Refusal> {
    url::form_urlencoded::parse(query.as_bytes())
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.parse().map_err(|_| BAD_REQUEST))
        .transpose()
}

fn check_method<B>(request: &Request<B>, allow: &'static str) -> Result<(), Refusal> {
    let method = request.method().as_str();
    if allow.split(", ").any(|allowed| allowed == method) {
        return Ok(());
    }
    Err(Refusal {
        header: Some((header::ALLOW, allow)),
        ..Refusal::new(StatusCode::METHOD_NOT_ALLOWED, "wrong_method")
    })
}

/// Refuses a request under another name than the server has, and one that
/// may change something and was not sent by a page of the server.
fn check_source<B>(request: &Request<B>, site: &Site) -> Result<(), Refusal> {
    check_host(request.headers(), site)?;
    if matches!(*request.method(), Method::GET | Method::HEAD) {
        return Ok(());
    }
    check_origin(request.headers(), site)
}

fn check_host(headers: &HeaderMap, site: &Site) -> Result<(), Refusal> {
    let host = only_value(headers, &header::HOST);
    host.filter(|host| site.is_host(host))
        .map(|_| ())
        .ok_or(UNKNOWN_HOST)
}

fn check_origin(headers: &HeaderMap, site: &Site) -> Result<(), Refusal> {
    let origin = only_value(headers, &header::ORIGIN);
    origin
        .filter(|origin| site.is_origin(origin))
        .map(|_| ())
        .ok_or(WRONG_ORIGIN)
}

/// The value of a header that is there once.
pub(crate) fn only_value<'a>(headers: &'a HeaderMap, name: &HeaderName) -> Option<&'a str> {
    let mut values = headers.get_all(name).iter();
    match (values.next(), values.next()) {
        (Some(value), None) => value.to_str().ok(),
        _ => None,
    }
}

async fn login(request: Request<Incoming>, access: &Access) -> Result<Answer, Refusal> {
    let login: Login = read_as(request).await?;
    let token = access
        .login(&login.user, login.password)
        .await
        .map_err(|error| match error {
            PasswordError::Busy => TIMEOUT,
            error => Refusal::internal(&error),
        })?
        .ok_or(WRONG_LOGIN)?;
    let mut answer = json_answer(&json!({ "user": login.user }));
    set_cookie(&mut answer, COOKIE, &token, SESSION_LIFE)?;
    Ok(answer)
}

/// Keeps the theme and the language in cookies, also before a login.
async fn preferences(request: Request<Incoming>) -> Result<Answer, Refusal> {
    let chosen: Preferences = read_as(request).await?;
    let mut answer = json_answer(&json!({}));
    for (name, value) in [
        (THEME_COOKIE, chosen.theme.map(Theme::name)),
        (LANGUAGE_COOKIE, chosen.language.map(Language::name)),
    ] {
        if let Some(value) = value {
            set_cookie(&mut answer, name, value, PREFERENCE_LIFE)?;
        }
    }
    Ok(answer)
}

fn set_cookie(answer: &mut Answer, name: &str, value: &str, life: Duration) -> Result<(), Refusal> {
    set_cookie_for(answer, name, value, life, "Strict")
}

/// Sets a cookie that the browser sends as `same_site` tells when another
/// site leads it here.
fn set_cookie_for(
    answer: &mut Answer,
    name: &str,
    value: &str,
    life: Duration,
    same_site: &str,
) -> Result<(), Refusal> {
    let cookie = format!(
        "{name}={value}; Path=/; Max-Age={}; HttpOnly; Secure; SameSite={same_site}",
        // A started second counts, so that a full life is written as such.
        life.as_millis().div_ceil(1000)
    );
    let cookie = HeaderValue::from_str(&cookie).map_err(|error| Refusal::internal(&error))?;
    answer.headers_mut().append(header::SET_COOKIE, cookie);
    Ok(())
}

/// The value of the cookie `name` of the request.
pub(crate) fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(known, _)| *known == name)
        .map(|(_, value)| value)
}

/// The JSON body of `request`. What is wrong with it is not told, since the
/// body may hold a secret.
async fn read_as<T: DeserializeOwned>(request: Request<impl Sent>) -> Result<T, Refusal> {
    let body = read_json(request).await?;
    serde_json::from_slice(&body).map_err(|_| BAD_REQUEST)
}

async fn read_json(request: Request<impl Sent>) -> Result<Bytes, Refusal> {
    read_kind(request, "application/json", NOT_JSON).await
}

/// The body of a request that is an HTML form.
async fn read_form(request: Request<impl Sent>) -> Result<Bytes, Refusal> {
    read_kind(request, "application/x-www-form-urlencoded", BAD_REQUEST).await
}

/// The body of `request`, which `other` refuses when it is not of `kind`.
async fn read_kind(
    request: Request<impl Sent>,
    kind: &str,
    other: Refusal,
) -> Result<Bytes, Refusal> {
    let named = only_value(request.headers(), &header::CONTENT_TYPE).unwrap_or_default();
    let named = named.split(';').next().unwrap_or_default().trim();
    if !named.eq_ignore_ascii_case(kind) {
        return Err(other);
    }
    match Limited::new(request.into_body(), MAX_BODY).collect().await {
        Ok(body) => Ok(body.to_bytes()),
        Err(error) if error.is::<LengthLimitError>() => Err(TOO_LARGE),
        Err(_) => Err(BAD_REQUEST),
    }
}

#[cfg(test)]
#[path = "web_tests.rs"]
mod tests;
