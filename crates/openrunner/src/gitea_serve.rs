//! The serving of a registration on a Gitea server: it tells the server its
//! version and its labels, and stays connected until it is ended.

use std::convert::Infallible;
use std::future::pending;
use std::io;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use openrunner_protocol::gitea::{Gitea, GiteaError};
use reqwest::Client;

use crate::config::LogLevel;
use crate::files::{FileId, file_id};
use crate::gitea_labels;
use crate::gitea_registration::GiteaRegistration;
use crate::listener::Output;
use crate::live::{Link, Live};
use crate::serve::{
    Exit, Listened, SUCCESS, Signals, TERMINATED_ERROR, clean_up, refuse, unless_ended,
};

/// The wait after a call that can work later.
const RETRY: Duration = Duration::from_secs(30);

/// Tells the server the version of this program and the labels of
/// `registration`. The server keeps both, so every caller sends the same.
///
/// # Errors
///
/// Fails when the call fails.
pub async fn declare(client: &Client, registration: &GiteaRegistration) -> Result<(), GiteaError> {
    let server = Gitea::new(&registration.server_url)?;
    let labels = gitea_labels::names(&registration.labels);
    let version = env!("CARGO_PKG_VERSION");
    server
        .declare(client, &registration.identity, version, &labels)
        .await?;
    Ok(())
}

/// Why the serving failed.
#[derive(Debug, thiserror::Error)]
enum Failure {
    #[error(transparent)]
    Server(#[from] GiteaError),
    #[error(transparent)]
    Output(#[from] io::Error),
}

/// A registration on a Gitea server that is served.
pub struct GiteaRunner<O, P> {
    client: Client,
    registration: GiteaRegistration,
    dir: PathBuf,
    /// The directory at the start. Another one at the same path belongs to a
    /// registration that replaced this one.
    directory: Option<FileId>,
    name: String,
    live: Rc<Live>,
    output: O,
    pause: P,
}

impl<O, P> GiteaRunner<O, P>
where
    O: Output,
    P: FnMut(Duration) -> Duration,
{
    /// The registration `name`, which was read from `dir`.
    pub fn new(
        client: Client,
        registration: GiteaRegistration,
        (name, dir): (String, PathBuf),
        live: Rc<Live>,
        output: O,
        pause: P,
    ) -> Self {
        Self {
            client,
            registration,
            directory: file_id(&dir).ok(),
            dir,
            name,
            live,
            output,
            pause,
        }
    }

    /// Serves until `signals` end it or the server refuses the registration.
    pub async fn serve(mut self, mut signals: Signals) -> Exit {
        let outcome = self.listen(&mut signals).await;
        let code = match &outcome {
            Ok(_) => SUCCESS,
            Err(failure) => self.failed(failure),
        };
        Exit {
            drained: matches!(outcome, Ok(Listened::Drained)),
            removed: !self.owns_directory(),
            ..Exit::with(code)
        }
    }

    async fn listen(&mut self, signals: &mut Signals) -> Result<Listened, Failure> {
        if let Some(ended) = self.connect(signals).await? {
            return Ok(ended);
        }
        self.live.set(&self.name, Link::Connected);
        let version = env!("CARGO_PKG_VERSION");
        self.output
            .line(&format!("Current runner version: '{version}'"))?;
        let url = self.registration.url();
        self.output.line(&format!("Connected to {url}"))?;
        let Err(ended) = unless_ended(signals, pending::<Infallible>()).await;
        Ok(ended)
    }

    /// Declares the registration, again and again while the server cannot be
    /// reached; `Some` when `signals` end it first.
    async fn connect(&mut self, signals: &mut Signals) -> Result<Option<Listened>, Failure> {
        loop {
            let error = match unless_ended(signals, declare(&self.client, &self.registration)).await
            {
                Err(ended) => return Ok(Some(ended)),
                Ok(Ok(())) => return Ok(None),
                Ok(Err(error)) if error.is_transient() => error,
                Ok(Err(error)) => return Err(error.into()),
            };
            self.live.set(&self.name, Link::Reconnecting);
            let text = format!("{error}. It is tried again in {} seconds.", RETRY.as_secs());
            self.output.log(LogLevel::Warn, &text)?;
            let wait = tokio::time::sleep((self.pause)(RETRY));
            if let Err(ended) = unless_ended(signals, wait).await {
                return Ok(Some(ended));
            }
        }
    }

    /// Writes `failure` and returns the exit code. The server drops a
    /// registration for one job after that job, so its files go too; any
    /// other one keeps them.
    fn failed(&mut self, failure: &Failure) -> u8 {
        let is_unknown = matches!(failure, Failure::Server(GiteaError::Unregistered { .. }));
        if !self.owns_directory() {
            return self
                .output
                .line(&failure.to_string())
                .map_or(TERMINATED_ERROR, |()| SUCCESS);
        }
        if is_unknown && self.registration.ephemeral {
            let is_done = self.output.line(&failure.to_string()).is_ok()
                && clean_up(&mut self.output, &self.dir);
            return if is_done { SUCCESS } else { TERMINATED_ERROR };
        }
        let hint = if is_unknown {
            format!(
                "; 'openrunner remove --local --registration {}' removes it here",
                self.name
            )
        } else {
            String::new()
        };
        refuse(&mut self.output, &format!("{failure}{hint}"))
    }

    /// Whether the directory is still the one of this registration.
    fn owns_directory(&self) -> bool {
        self.directory.is_some() && self.directory == file_id(&self.dir).ok()
    }
}

#[cfg(test)]
#[path = "gitea_serve_tests.rs"]
mod tests;
