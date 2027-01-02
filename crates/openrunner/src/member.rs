//! This server as a member of a center: another server of the owner that
//! shows and manages it. The command `join` makes it one. A serving process
//! then opens a connection to the center and keeps it open; this server
//! needs no open port. Jobs never go through the center, so they run on
//! while it cannot be reached.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use openrunner_protocol::github::{GitHubUrl, Scope, Secret};
use openrunner_protocol::link::{self, Answer, Caller, LinkError, Pace, Serve, UNKNOWN_CALL};
use openrunner_protocol::websocket::UpgradeError;
use reqwest::header::CONTENT_TYPE;
use reqwest::{Client, Response, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{Notify, oneshot, watch};
use tokio::time::Instant;
use url::Url;

use crate::app_sync::{
    Addition, AppSync, CENTER_LIMIT, Chooser, LastRead, Marks, Seen as AppRead, Selection, Sides,
    Work,
};
use crate::center::{self, Join, Joined};
use crate::command::Terminal;
use crate::config::{LogLevel, https_origin, is_label};
use crate::distribution::{LOOK, PRESENT, RECENT, REPOSITORIES, Share, TOKEN};
use crate::files::{self, FileError};
use crate::manage::Manager;
use crate::mcp_tools;
use crate::operation::{OperationError, Outcome, ProductLabel};
use crate::serve::one_line;
use crate::web;

const FILE: &str = "center.json";

/// The number of the calls that both sides know. A side with a lower number
/// knows fewer of them.
pub const PROTOCOL: u32 = 1;

/// The call that asks a member what it is.
pub const HELLO: &str = "hello";

/// The code with which the center tells a member that it removed it.
pub const REMOVED: &str = "removed";

/// The largest answer of the center to a join.
const ANSWER_BYTES: usize = 16 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum MemberError {
    #[error(transparent)]
    File(#[from] FileError),
    #[error("{0}: not the file of a center")]
    Broken(PathBuf),
    #[error("the address of the center {0}")]
    Address(String),
    #[error("this server has no center")]
    NoCenter,
    #[error("this server has a center already")]
    Joined,
    #[error("this server manages other servers, so it cannot have a center")]
    IsCenter,
    #[error("the input ended before the code was given")]
    NoCode,
    #[error("cannot use the terminal: {0}")]
    Terminal(#[from] io::Error),
    #[error("the center was not reached: {0}")]
    Unreached(#[source] reqwest::Error),
    #[error("the code is wrong, was used or is older than 10 minutes")]
    Code,
    #[error(
        "the center cannot use the name {0:?}; give another one with --name (letters, digits, '-', '_' and '.')"
    )]
    Name(String),
    #[error("the center has a server named {0:?} already; give another name with --name")]
    Taken(String),
    #[error("the center refused this server: {0}")]
    Refused(StatusCode),
    #[error("what answered at the address of the center is not an OpenRunner that takes servers")]
    Answer,
}

/// The center of this server. It has no `Debug`, so that the token reaches
/// no log.
#[derive(Serialize, Deserialize)]
struct Stored {
    /// The origin of its web interface.
    url: String,
    token: String,
    /// The name of this server at the center.
    name: String,
}

/// The center in use.
pub struct Joining {
    pub url: String,
    /// The name of this server at the center, which no other server of it
    /// has.
    pub name: String,
    token: Secret,
}

impl Joining {
    /// Whether `other` is the same membership.
    fn is_same(&self, other: &Self) -> bool {
        self.url == other.url && self.token.expose() == other.token.expose()
    }

    fn link(&self) -> Option<Url> {
        Url::parse(&[&self.url, center::LINK_PATH].concat()).ok()
    }
}

/// Where the center of this server is kept. Each call reads the file, so
/// that a join of another process is found without a signal.
#[derive(Clone, Debug)]
pub struct Membership {
    path: PathBuf,
}

impl Membership {
    #[must_use]
    pub fn new(data_dir: &Path) -> Self {
        Self {
            path: data_dir.join(FILE),
        }
    }

    /// Whether this server has a file of a center, whatever it holds.
    #[must_use]
    pub fn is_taken(&self) -> bool {
        self.path.symlink_metadata().is_ok()
    }

    /// The center; none when this server is no member.
    ///
    /// # Errors
    ///
    /// Fails when the file cannot be read, another account can read it, or
    /// it holds no center.
    pub fn read(&self) -> Result<Option<Joining>, MemberError> {
        let text = match files::read_sealed(&self.path) {
            Ok(text) => text,
            Err(FileError::Io { source, .. }) if source.kind() == io::ErrorKind::NotFound => {
                return Ok(None);
            }
            Err(error) => return Err(error.into()),
        };
        let broken = || MemberError::Broken(self.path.clone());
        let stored: Stored = serde_json::from_str(&text).map_err(|_| broken())?;
        Ok(Some(Joining {
            url: https_origin(&stored.url).map_err(|_| broken())?,
            token: Secret::new(stored.token),
            name: stored.name,
        }))
    }

    /// Ends the membership of this server.
    ///
    /// # Errors
    ///
    /// Fails when the file cannot be removed.
    pub fn remove(&self) -> Result<(), MemberError> {
        match std::fs::remove_file(&self.path) {
            Err(source) if source.kind() != io::ErrorKind::NotFound => {
                let path = self.path.clone();
                Err(FileError::Io { path, source }.into())
            }
            _ => Ok(()),
        }
    }

    pub(crate) fn save(&self, url: &str, name: &str, token: String) -> Result<(), MemberError> {
        let stored = Stored {
            url: url.to_owned(),
            token,
            name: name.to_owned(),
        };
        let text = serde_json::to_string(&stored).map_err(|_| MemberError::Answer)?;
        Ok(files::write_sealed_for_owner(&self.path, text.as_bytes())?)
    }
}

/// The command `join`: makes the server of `data_dir` a member of the center
/// at `address` under `name`. The code is asked for, since a command line
/// stays in the history of the shell.
///
/// # Errors
///
/// Fails when this server cannot be a member or the center does not take it.
/// Nothing is written then.
pub async fn join<T: Terminal>(
    client: &Client,
    data_dir: &Path,
    address: &str,
    name: &str,
    terminal: &mut T,
) -> Result<(), MemberError> {
    let membership = free(data_dir)?;
    let url = https_origin(address.trim()).map_err(MemberError::Address)?;
    terminal.write("The code from the page Servers of the center:\n")?;
    let code = terminal.read_secret()?.ok_or(MemberError::NoCode)?;
    let join = Join {
        code: code.trim().to_owned(),
        name: name.to_owned(),
    };
    let joined = send(client, &[&url, center::JOIN_PATH].concat(), &join).await?;
    membership.save(&url, name, joined.token)?;
    terminal.write(&format!(
        "This server belongs to the center {url} now, under the name {name}. The running service connects to it by itself.\n"
    ))?;
    Ok(())
}

/// The place for the center of the server of `data_dir`, which may have none
/// yet and may not be one itself.
fn free(data_dir: &Path) -> Result<Membership, MemberError> {
    let membership = Membership::new(data_dir);
    if membership.is_taken() {
        return Err(MemberError::Joined);
    }
    if center::has_members(data_dir)? {
        return Err(MemberError::IsCenter);
    }
    Ok(membership)
}

async fn send(client: &Client, url: &str, join: &Join) -> Result<Joined, MemberError> {
    let body = serde_json::to_string(join).map_err(|_| MemberError::Answer)?;
    let sent = client
        .post(url)
        .header(CONTENT_TYPE, "application/json")
        .body(body)
        .send()
        .await;
    let (status, answer) = answered(sent.map_err(MemberError::Unreached)?).await?;
    if status == StatusCode::OK {
        return serde_json::from_slice(&answer).map_err(|_| MemberError::Answer);
    }
    Err(match code(&answer).as_deref() {
        Some("wrong_code") => MemberError::Code,
        Some("invalid_name") => MemberError::Name(join.name.clone()),
        Some("name_taken") => MemberError::Taken(join.name.clone()),
        // An OpenRunner without these paths or without a login.
        Some("not_found" | "wrong_origin") => MemberError::Answer,
        _ => MemberError::Refused(status),
    })
}

/// The status and the body of an answer of the center.
async fn answered(mut response: Response) -> Result<(StatusCode, Vec<u8>), MemberError> {
    let mut answer = Vec::new();
    while let Some(part) = response.chunk().await.map_err(MemberError::Unreached)? {
        if answer.len() + part.len() > ANSWER_BYTES {
            return Err(MemberError::Answer);
        }
        answer.extend_from_slice(&part);
    }
    Ok((response.status(), answer))
}

/// The code of a refusal of the center.
fn code(answer: &[u8]) -> Option<String> {
    let refusal: Value = serde_json::from_slice(answer).ok()?;
    refusal["error"].as_str().map(str::to_owned)
}

/// The command `leave`: ends the membership of the server of `data_dir`. The
/// running service then closes the registrations that it opened for the
/// center. A center that cannot be reached keeps the name of this server.
///
/// # Errors
///
/// Fails when this server has no center or its file cannot be removed.
pub async fn leave<T: Terminal>(
    client: &Client,
    data_dir: &Path,
    terminal: &mut T,
) -> Result<(), MemberError> {
    let membership = Membership::new(data_dir);
    let center = membership.read()?.ok_or(MemberError::NoCenter)?;
    let told = tell_leaving(client, &center).await;
    membership.remove()?;
    terminal.write(&format!(
        "This server does not belong to the center {} any more. The running service closes the registrations that it opened for the center.\n",
        center.url
    ))?;
    if let Err(error) = told {
        terminal.write_error(&format!(
            "The center does not know it yet: {error}. Remove this server on the page Servers of the center."
        ))?;
    }
    Ok(())
}

async fn tell_leaving(client: &Client, center: &Joining) -> Result<(), MemberError> {
    let sent = client
        .post([&center.url, center::LEAVE_PATH].concat())
        .bearer_auth(center.token.expose())
        .send()
        .await;
    let (status, answer) = answered(sent.map_err(MemberError::Unreached)?).await?;
    let is_gone = status == StatusCode::OK || code(&answer).as_deref() == Some(REMOVED);
    is_gone.then_some(()).ok_or(MemberError::Refused(status))
}

/// Whether the center itself says that it removed this server. Another
/// answer can come from a proxy in front of it.
async fn was_removed(client: &Client, center: &Joining) -> bool {
    let sent = client
        .get([&center.url, center::LINK_PATH].concat())
        .bearer_auth(center.token.expose())
        .send()
        .await;
    let Ok(response) = sent else {
        return false;
    };
    let answer = answered(response).await;
    answer.is_ok_and(|(_, answer)| code(&answer).as_deref() == Some(REMOVED))
}

/// When a member connects.
#[derive(Clone, Copy, Debug)]
pub struct Waits {
    /// The wait before the next look at the file while there is no center.
    pub look: Duration,
    /// The first wait after a connection ended; each further one is twice
    /// as long.
    pub first: Duration,
    /// The longest wait. A connection that held for this long starts the
    /// waits anew.
    pub longest: Duration,
}

impl Waits {
    pub const USUAL: Self = Self {
        look: Duration::from_secs(5),
        first: Duration::from_secs(1),
        longest: Duration::from_secs(60),
    };
}

/// The center of a serving process.
pub struct Attached {
    pub membership: Membership,
    /// The connection to the center, while there is one.
    caller: RefCell<Option<Caller>>,
    /// Gets a word when the repositories are to be read at once.
    pub asked: Rc<Notify>,
    pub marks: Marks,
    /// The last read of the repositories.
    read: AppRead,
    /// A switch that stays on.
    always: watch::Sender<bool>,
}

impl Attached {
    #[must_use]
    pub fn new(data_dir: &Path) -> Self {
        Self {
            membership: Membership::new(data_dir),
            caller: RefCell::default(),
            asked: Rc::default(),
            marks: Marks::of_center(data_dir),
            read: AppRead::default(),
            always: watch::Sender::new(true),
        }
    }

    /// Where the one that reads the repositories tells of its last read.
    #[must_use]
    pub fn read(&self) -> AppRead {
        Rc::clone(&self.read)
    }

    /// Puts the connection in use that `caller` calls, or none.
    pub(crate) fn set_caller(&self, caller: Option<Caller>) {
        self.caller.replace(caller);
    }

    fn caller(&self) -> Option<Caller> {
        self.caller.borrow().clone()
    }

    /// The center as the status shows it.
    #[must_use]
    pub fn view(&self) -> CenterView {
        match self.membership.read() {
            Ok(None) => CenterView::None,
            Ok(Some(center)) => CenterView::Joined {
                url: center.url,
                name: center.name,
                connected: self.caller.borrow().is_some(),
                read: self.read.borrow().clone(),
            },
            Err(error) => CenterView::Broken {
                reason: error.to_string(),
            },
        }
    }
}

/// The center of this server for its admin.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum CenterView {
    None,
    Joined {
        url: String,
        /// The name of this server there.
        name: String,
        connected: bool,
        /// The last read of the repositories that it gives.
        #[serde(skip_serializing_if = "Option::is_none")]
        read: Option<LastRead>,
    },
    Broken {
        reason: String,
    },
}

impl CenterView {
    /// The line of the status about it; none without a center.
    #[must_use]
    pub fn text(&self) -> Option<String> {
        match self {
            Self::None => None,
            Self::Joined {
                url,
                name,
                connected,
                ..
            } => {
                let link = if *connected { "is" } else { "is not" };
                let name = one_line(name);
                Some(format!(
                    "This server belongs to the center {url} as {name} and {link} connected to it.\n"
                ))
            }
            Self::Broken { reason } => Some(format!(
                "The center cannot be used: {}.\n",
                one_line(reason)
            )),
        }
    }
}

/// Keeps the connection to the center.
pub struct Following<S> {
    pub attached: Rc<Attached>,
    /// Speaks HTTP/1.1 only.
    pub client: Client,
    /// Carries out what the center asks for.
    pub served: S,
    pub waits: Waits,
}

impl<S: Serve> Following<S> {
    /// Connects to the center whenever there is one and no connection. What
    /// fails is written and tried again.
    ///
    /// # Errors
    ///
    /// Fails when a line cannot be written to `terminal`.
    pub async fn follow<T: Terminal>(self, terminal: &Rc<RefCell<T>>) -> io::Result<()> {
        let mut wait = self.waits.first;
        let mut told: Option<String> = None;
        let mut was_member = false;
        loop {
            let (failure, held) = match self.attached.membership.read() {
                Ok(None) => {
                    (wait, told) = (self.waits.first, None);
                    if std::mem::take(&mut was_member) {
                        // What was opened for the center closes now.
                        self.attached.asked.notify_one();
                    }
                    tokio::time::sleep(self.waits.look).await;
                    continue;
                }
                Ok(Some(center)) => {
                    was_member = true;
                    self.connection(&center, terminal).await?
                }
                Err(error) => (error.to_string(), Duration::ZERO),
            };
            if held >= self.waits.longest {
                (wait, told) = (self.waits.first, None);
            }
            // The same failure again is a detail.
            let level = if told.as_ref() == Some(&failure) {
                LogLevel::Debug
            } else {
                LogLevel::Warn
            };
            let line = format!("No connection to the center: {}", one_line(&failure));
            terminal.borrow_mut().log(level, &line)?;
            told = Some(failure);
            tokio::time::sleep(wait).await;
            wait = (wait * 2).min(self.waits.longest);
        }
    }

    /// Holds one connection to `center` until it ends, and gives the reason
    /// and how long it was open.
    async fn connection<T: Terminal>(
        &self,
        center: &Joining,
        terminal: &Rc<RefCell<T>>,
    ) -> io::Result<(String, Duration)> {
        let Some(url) = center.link() else {
            return Ok(("its address is not one".to_owned(), Duration::ZERO));
        };
        let opened = match link::connect(&self.client, &url, &center.token).await {
            Ok(opened) => opened,
            Err(UpgradeError::Status(StatusCode::UNAUTHORIZED))
                if was_removed(&self.client, center).await =>
            {
                return Ok((self.end(), Duration::ZERO));
            }
            Err(error) => return Ok((reason(&error), Duration::ZERO)),
        };
        let started = Instant::now();
        let line = format!("Connected to the center {}", center.url);
        terminal.borrow_mut().log(LogLevel::Info, &line)?;
        let (caller, calls) = link::caller();
        self.attached.set_caller(Some(caller));
        let reason = tokio::select! {
            ended = opened.run(&self.served, calls, Pace::USUAL) => ended.map_or_else(
                |error: LinkError| reason(&error),
                |()| "the center closed it".to_owned(),
            ),
            () = self.left(center) => "this server left it".to_owned(),
        };
        self.attached.set_caller(None);
        Ok((reason, started.elapsed()))
    }

    /// Ends when another process ended the membership in `center`. The server
    /// can be the member of another one then.
    async fn left(&self, center: &Joining) {
        loop {
            // A file that cannot be read now tells nothing.
            if let Ok(now) = self.attached.membership.read()
                && !now.is_some_and(|now| now.is_same(center))
            {
                return;
            }
            tokio::time::sleep(self.waits.look).await;
        }
    }

    /// Ends the membership that the center ended, and gives the line for
    /// it.
    fn end(&self) -> String {
        match self.attached.membership.remove() {
            Ok(()) => "the center removed this server".to_owned(),
            Err(error) => error.to_string(),
        }
    }
}

/// The repositories that the center gives this server.
pub struct FromCenter {
    pub manager: Rc<Manager>,
    /// The least time between two reads.
    pub(crate) apart: Duration,
    /// When the last read was answered.
    read_at: Cell<Option<Instant>>,
    label: RefCell<ProductLabel>,
}

impl FromCenter {
    #[must_use]
    pub fn new(manager: Rc<Manager>) -> Self {
        Self {
            manager,
            apart: RECENT + Duration::from_secs(1),
            read_at: Cell::default(),
            label: RefCell::default(),
        }
    }

    async fn call(&self, name: &'static str, body: Value) -> Result<Value, String> {
        let caller = self.manager.attached().caller();
        let caller = caller.ok_or("there is no connection to the center")?;
        let answer = caller.call(name, body).await;
        answer.map_err(|error| error.to_string())?
    }

    /// What is left to do without a center: the registrations that were
    /// opened for it close. None when there are none.
    fn left(&self) -> Result<Option<Selection>, String> {
        let marks = self.manager.attached().marks.read()?;
        let has_open = marks.iter().any(|mark| !mark.closed);
        Ok(has_open.then_some(Selection {
            is_installed: true,
            repositories: Vec::new(),
            machine: None,
        }))
    }
}

/// The addresses of `share`. One that is not the address of a repository
/// refuses all of them, because a shorter list closes registrations.
fn repositories(share: &Share) -> Result<Vec<GitHubUrl>, String> {
    if share.repositories.len() > CENTER_LIMIT {
        return Err("the center gives more repositories than this server can keep".to_owned());
    }
    let repositories = share.repositories.iter();
    repositories.map(|text| repository(text)).collect()
}

/// The address of a repository that the center named.
fn repository(text: &str) -> Result<GitHubUrl, String> {
    let url = GitHubUrl::parse(text).ok();
    let url = url.filter(|url| matches!(url.scope(), Scope::Repository { .. }));
    url.ok_or_else(|| "the center named what is no repository".to_owned())
}

/// The label that the registrations get.
fn label(share: &Share) -> Result<ProductLabel, String> {
    match &share.label {
        None => Ok(ProductLabel::Without),
        Some(label) if is_label(label) => Ok(ProductLabel::Named(label.clone())),
        Some(_) => Err("the center named what is no label".to_owned()),
    }
}

/// The present address of a repository in `answer`. A center of an older
/// version does not know the call.
fn present_name(answer: Result<Value, String>) -> Result<Option<GitHubUrl>, String> {
    let answer = match answer {
        Err(refusal) if refusal == UNKNOWN_CALL => return Ok(None),
        answer => answer?,
    };
    match answer.get("url") {
        Some(Value::Null) => Ok(None),
        Some(Value::String(url)) => repository(url).map(Some),
        _ => Err("the center did not answer with a repository".to_owned()),
    }
}

fn given_token(answer: &Value) -> Result<Secret, String> {
    let token = answer["token"].as_str().filter(|token| !token.is_empty());
    let token = token.ok_or("the center gave no token")?;
    Ok(Secret::new(token.to_owned()))
}

/// What keeps the registrations of this server in step with the repositories
/// that its center gives. The setting `github_app_sync` of this server is
/// about its own App, so only leaving the center ends this.
pub(crate) fn sync(
    manager: &Rc<Manager>,
    sides: Rc<Sides>,
    clock: fn() -> SystemTime,
) -> AppSync<FromCenter> {
    let attached = manager.attached();
    AppSync {
        work: FromCenter::new(Rc::clone(manager)),
        chooser: Chooser::Center,
        store: manager.registrations().clone(),
        marks: attached.marks.clone(),
        sides,
        machine: manager.machine().to_owned(),
        is_on: attached.always.subscribe(),
        seen: attached.read(),
        asked: Rc::clone(&attached.asked),
        clock,
        told: BTreeSet::new(),
    }
}

impl Work for FromCenter {
    async fn read(&self) -> Result<Option<Selection>, String> {
        let membership = &self.manager.attached().membership;
        let center = membership.read().map_err(|error| error.to_string())?;
        let Some(center) = center else {
            return self.left();
        };
        // The center gives the same list for a while, and the second read
        // before a close must be another one.
        if let Some(last) = self.read_at.get() {
            tokio::time::sleep_until(last + self.apart).await;
        }
        let answer = self
            .call(REPOSITORIES, json!({ "limit": CENTER_LIMIT }))
            .await;
        self.read_at.set(Some(Instant::now()));
        let share: Share = serde_json::from_value(answer?)
            .map_err(|_| "the center did not answer with repositories")?;
        if !share.has_app {
            return Ok(None);
        }
        self.label.replace(label(&share)?);
        Ok(Some(Selection {
            is_installed: share.is_installed,
            repositories: repositories(&share)?,
            machine: Some(center.name),
        }))
    }

    async fn token(&self, url: &GitHubUrl) -> Result<Secret, String> {
        let answer = self.call(TOKEN, json!({ "url": url.as_str() })).await?;
        given_token(&answer)
    }

    async fn present(&self, url: &GitHubUrl) -> Result<Option<GitHubUrl>, String> {
        // Without a center everything that was opened for it closes.
        if !self.manager.attached().membership.is_taken() {
            return Ok(None);
        }
        present_name(self.call(PRESENT, json!({ "url": url.as_str() })).await)
    }

    fn add(
        &self,
        addition: &Addition,
        token: Secret,
    ) -> Result<oneshot::Receiver<Outcome>, OperationError> {
        let Addition { url, name, replace } = addition;
        let label = self.label.borrow().clone();
        self.manager
            .add_quietly(url.as_str(), name, token, *replace, label)
    }

    fn close(&self, name: &str) -> Result<oneshot::Receiver<Outcome>, OperationError> {
        self.manager.close_quietly(name)
    }
}

/// `error` with its causes. A cause that the text names already is not told
/// again.
pub(crate) fn reason(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut cause = error.source();
    while let Some(error) = cause {
        let more = error.to_string();
        if !text.ends_with(&more) {
            text.push_str(&[": ", &more].concat());
        }
        cause = error.source();
    }
    text
}

/// What the center may ask of this server.
pub struct OfCenter<T> {
    pub manager: Rc<Manager>,
    pub terminal: Rc<RefCell<T>>,
}

impl<T: Terminal> OfCenter<T> {
    /// The answer for the center, after what failed is in the log.
    fn told(&self, (answer, failure): (Value, Option<String>)) -> Answer {
        if let Some(failure) = failure {
            let line = format!("A request of the center failed: {failure}");
            let logged = self.terminal.borrow_mut().log(LogLevel::Error, &line);
            logged.map_err(|_| "internal".to_owned())?;
        }
        Ok(answer)
    }
}

impl<T: Terminal> Serve for OfCenter<T> {
    async fn serve(&self, name: &str, body: Value) -> Answer {
        match name {
            HELLO => {
                // The center shows the jobs of this server.
                self.manager.record_jobs();
                let status = self.manager.status();
                Ok(json!({
                    "protocol": PROTOCOL,
                    "version": status.version,
                    "os": status.os,
                    "architecture": status.architecture,
                }))
            }
            LOOK => {
                self.manager.attached().asked.notify_one();
                Ok(Value::Null)
            }
            web::REQUEST => {
                let answered = web::answer_center(body, &self.manager).await;
                self.told(answered)
            }
            mcp_tools::TOOL => {
                let answered = mcp_tools::answer_center(body, &self.manager).await;
                // A center of a newer version can know more tools.
                self.told(answered.ok_or(UNKNOWN_CALL)?)
            }
            _ => Err(UNKNOWN_CALL.to_owned()),
        }
    }
}

#[cfg(test)]
#[path = "member_tests.rs"]
mod tests;
