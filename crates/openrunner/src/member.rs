//! This server as a member of a center: another server of the owner that
//! shows and manages it. The command `join` makes it one. A serving process
//! then opens a connection to the center and keeps it open; this server
//! needs no open port. Jobs never go through the center, so they run on
//! while it cannot be reached.

use std::cell::RefCell;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use openrunner_protocol::github::Secret;
use openrunner_protocol::link::{self, Answer, LinkError, Pace, Serve, UNKNOWN_CALL};
use reqwest::header::CONTENT_TYPE;
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::time::Instant;
use url::Url;

use crate::center::{self, Join, Joined};
use crate::command::Terminal;
use crate::config::{LogLevel, https_origin};
use crate::files::{self, FileError};
use crate::manage::Manager;
use crate::serve::one_line;
use crate::web;

const FILE: &str = "center.json";

/// The number of the calls that both sides know. A side with a lower number
/// knows fewer of them.
pub const PROTOCOL: u32 = 1;

/// The call that asks a member what it is.
pub const HELLO: &str = "hello";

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

    fn save(&self, url: &str, name: &str, token: String) -> Result<(), MemberError> {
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
    let mut response = sent.map_err(MemberError::Unreached)?;
    let status = response.status();
    let mut answer = Vec::new();
    while let Some(part) = response.chunk().await.map_err(MemberError::Unreached)? {
        if answer.len() + part.len() > ANSWER_BYTES {
            return Err(MemberError::Answer);
        }
        answer.extend_from_slice(&part);
    }
    if status == StatusCode::OK {
        return serde_json::from_slice(&answer).map_err(|_| MemberError::Answer);
    }
    let refusal: Value = serde_json::from_slice(&answer).unwrap_or_default();
    Err(match refusal["error"].as_str() {
        Some("wrong_code") => MemberError::Code,
        Some("invalid_name") => MemberError::Name(join.name.clone()),
        Some("name_taken") => MemberError::Taken(join.name.clone()),
        // An OpenRunner without these paths or without a login.
        Some("not_found" | "wrong_origin") => MemberError::Answer,
        _ => MemberError::Refused(status),
    })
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

/// Keeps the connection to the center.
pub struct Following<S> {
    pub membership: Membership,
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
        loop {
            let (failure, held) = match self.membership.read() {
                Ok(None) => {
                    (wait, told) = (self.waits.first, None);
                    tokio::time::sleep(self.waits.look).await;
                    continue;
                }
                Ok(Some(center)) => self.connection(&center, terminal).await?,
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
            Err(error) => return Ok((reason(&error), Duration::ZERO)),
        };
        let started = Instant::now();
        let line = format!("Connected to the center {}", center.url);
        terminal.borrow_mut().log(LogLevel::Info, &line)?;
        // The caller lives as long as the connection.
        let (_caller, calls) = link::caller();
        let ended = opened.run(&self.served, calls, Pace::USUAL).await;
        let reason = ended.map_or_else(
            |error: LinkError| reason(&error),
            |()| "the center closed it".to_owned(),
        );
        Ok((reason, started.elapsed()))
    }
}

/// `error` with its causes.
fn reason(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut cause = error.source();
    while let Some(error) = cause {
        text.push_str(&[": ", &error.to_string()].concat());
        cause = error.source();
    }
    text
}

/// What the center may ask of this server.
pub struct OfCenter<T> {
    pub manager: Rc<Manager>,
    pub terminal: Rc<RefCell<T>>,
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
            web::REQUEST => {
                let (answer, failure) = web::answer_center(body, &self.manager).await;
                if let Some(failure) = failure {
                    let line = format!("A request of the center failed: {failure}");
                    let logged = self.terminal.borrow_mut().log(LogLevel::Error, &line);
                    logged.map_err(|_| "internal".to_owned())?;
                }
                Ok(answer)
            }
            _ => Err(UNKNOWN_CALL.to_owned()),
        }
    }
}

#[cfg(test)]
#[path = "member_tests.rs"]
mod tests;
