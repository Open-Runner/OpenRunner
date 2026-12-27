//! The serving of a registration on a Gitea server: it tells the server its
//! version and its labels, then asks for one task after the other and runs
//! it.
//!
//! The server gives a task away with the answer to the question for it. So a
//! place for the job is kept before the question, the question is never cut
//! off, and a task that came is run in every case.

use std::convert::Infallible;
use std::future::pending;
use std::io;
use std::ops::ControlFlow;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use openrunner_protocol::gitea::{Gitea, GiteaError, ServerType, Task};
use openrunner_protocol::guid::{RandomError, new_guid};
use openrunner_protocol::retry::random_millis;
use reqwest::Client;
use tokio::sync::watch;

use crate::config::LogLevel;
use crate::configure_gitea::UNENCRYPTED;
use crate::files::{FileId, file_id};
use crate::gate::{Reservation, Slot};
use crate::gitea_labels;
use crate::gitea_registration::GiteaRegistration;
use crate::gitea_run::{self, GivenTask, SHUTDOWN_LIMIT};
use crate::job::{Canceller, JobInputs, Stop};
use crate::listener::{Host, Output};
use crate::live::Link;
use crate::own_server::OwnServer;
use crate::serve::{
    Exit, Listened, SUCCESS, Signals, TERMINATED_ERROR, clean_up, refuse, turned, unless_ended,
};
use crate::setup::JobSettings;

/// The wait after a declaration that can work later.
const RETRY: Duration = Duration::from_secs(30);

/// The wait before the next question for a task: the first one after an
/// answer without a task or a failure, twice as long after each further one,
/// up to the longest.
const FIRST_WAIT_MS: u64 = 2_000;
const LONGEST_WAIT_MS: u64 = 5_000;

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Tells the server the version of this program and the labels of
/// `registration`, and returns what the server can do. The server keeps both,
/// so every caller sends the same.
///
/// # Errors
///
/// Fails when the call fails.
pub async fn declare(
    client: &Client,
    registration: &GiteaRegistration,
) -> Result<Option<String>, GiteaError> {
    let server = registration.server()?;
    let labels = gitea_labels::names(&registration.labels);
    let identity = &registration.identity;
    let declared = server.declare(client, identity, VERSION, &labels).await?;
    Ok(declared.capabilities)
}

/// Why the serving failed.
#[derive(Debug, thiserror::Error)]
enum Failure {
    #[error(transparent)]
    Server(#[from] GiteaError),
    #[error(transparent)]
    Output(#[from] io::Error),
    #[error(transparent)]
    Random(#[from] RandomError),
}

/// How the serving ended without a failure.
#[derive(Debug, PartialEq, Eq)]
enum Served {
    /// A signal ended it.
    Told(Listened),
    /// The registration was for one job, which ran.
    Spent,
}

/// What the answers to the questions for one task were.
#[derive(Default)]
struct Questions {
    /// The last version of the tasks that the server told. It looks for a
    /// task only when it has another one, so the first question names none:
    /// there can be a second task of the same version.
    version: i64,
    /// The answers without a task and the failures, each in a row.
    empty: u32,
    failed: u32,
    /// The key of a question whose answer may be lost. The next question has
    /// it again, because the server can have given a task with that answer.
    unanswered: Option<String>,
}

impl Questions {
    /// Keeps `version`, which came without a task.
    fn answered(&mut self, version: i64) {
        self.version = self.version.max(version);
        self.failed = 0;
        self.empty = self.empty.saturating_add(1);
    }

    /// The wait before the next question. The questions of many
    /// registrations spread, since each wait is up to a fifth longer or
    /// shorter.
    fn wait(&self) -> Duration {
        let doublings = self.empty.max(self.failed).saturating_sub(1).min(8);
        let wait = (FIRST_WAIT_MS << doublings).min(LONGEST_WAIT_MS);
        Duration::from_millis(random_millis(wait * 4 / 5..wait * 6 / 5))
    }
}

/// The clients of a registration.
pub struct Clients {
    /// For the server of the registration and no other address.
    pub own: Client,
    /// For every other address.
    pub common: Client,
}

/// A registration on a Gitea server that is served.
pub struct GiteaRunner<O, P> {
    clients: Clients,
    registration: GiteaRegistration,
    dir: PathBuf,
    /// The directory at the start. Another one at the same path belongs to a
    /// registration that replaced this one.
    directory: Option<FileId>,
    name: String,
    host: Host,
    /// Whether a job runs, for the web interface.
    busy: watch::Sender<bool>,
    link: Link,
    /// What the server can do.
    capabilities: Option<String>,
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
        clients: Clients,
        registration: GiteaRegistration,
        (name, dir): (String, PathBuf),
        host: Host,
        output: O,
        pause: P,
    ) -> Self {
        let busy = watch::Sender::new(false);
        host.jobs.get().live.follow(&name, busy.subscribe());
        Self {
            clients,
            registration,
            directory: file_id(&dir).ok(),
            dir,
            name,
            host,
            busy,
            link: Link::default(),
            capabilities: None,
            output,
            pause,
        }
    }

    /// Serves until `signals` end it, the server refuses the registration, or
    /// the job of a registration for one job ended.
    pub async fn serve(mut self, mut signals: Signals) -> Exit {
        let outcome = self.listen(&mut signals).await;
        if self.link == Link::Connected {
            self.host.jobs.get().metrics.dec_connected();
        }
        if matches!(outcome, Ok(Served::Spent)) && self.owns_directory() {
            let is_done = clean_up(&mut self.output, &self.dir);
            let code = if is_done { SUCCESS } else { TERMINATED_ERROR };
            return Exit {
                spent: is_done,
                ..Exit::with(code)
            };
        }
        let code = match &outcome {
            Ok(_) => SUCCESS,
            Err(failure) => self.failed(failure),
        };
        Exit {
            drained: matches!(outcome, Ok(Served::Told(Listened::Drained))),
            removed: !self.owns_directory(),
            ..Exit::with(code)
        }
    }

    async fn listen(&mut self, signals: &mut Signals) -> Result<Served, Failure> {
        if let Some(ended) = self.connect(signals).await? {
            return Ok(Served::Told(ended));
        }
        self.set_link(Link::Connected);
        self.tell_connected()?;
        let gitea = self.registration.server()?;
        // A job can no longer be refused when the file of the authorities
        // fails, so it is written before the first question.
        let own = self.own_server()?;
        loop {
            let (task, slot) = match self.next_task(&gitea, signals).await? {
                ControlFlow::Continue(given) => given,
                ControlFlow::Break(ended) => return Ok(Served::Told(ended)),
            };
            self.busy.send_replace(true);
            let ran = Box::pin(self.run((&gitea, &own), task, signals)).await;
            self.busy.send_replace(false);
            drop(slot);
            ran?;
            if self.registration.ephemeral {
                return Ok(Served::Spent);
            }
        }
    }

    fn tell_connected(&mut self) -> io::Result<()> {
        self.output
            .line(&format!("Current runner version: '{VERSION}'"))?;
        let url = self.registration.url();
        self.output.line(&format!("Connected to {url}"))?;
        if self.registration.access.allow_http {
            self.output.log(LogLevel::Warn, UNENCRYPTED)?;
        }
        Ok(())
    }

    /// Declares the registration, again and again while the server cannot be
    /// reached; `Some` when `signals` end it first.
    async fn connect(&mut self, signals: &mut Signals) -> Result<Option<Listened>, Failure> {
        loop {
            let declared = declare(&self.clients.own, &self.registration);
            let error = match unless_ended(signals, declared).await {
                Err(ended) => return Ok(Some(ended)),
                Ok(Ok(capabilities)) => {
                    self.capabilities = capabilities;
                    return Ok(None);
                }
                Ok(Err(error)) if error.is_transient() => error,
                Ok(Err(error)) => return Err(error.into()),
            };
            self.set_link(Link::Reconnecting);
            let text = format!("{error}. It is tried again in {} seconds.", RETRY.as_secs());
            self.output.log(LogLevel::Warn, &text)?;
            let wait = tokio::time::sleep((self.pause)(RETRY));
            if let Err(ended) = unless_ended(signals, wait).await {
                return Ok(Some(ended));
            }
        }
    }

    /// Asks for tasks until one comes, with a place for its job, or `signals`
    /// end it.
    async fn next_task(
        &mut self,
        gitea: &Gitea,
        signals: &mut Signals,
    ) -> Result<ControlFlow<Listened, (Task, Slot)>, Failure> {
        let mut questions = Questions::default();
        loop {
            let gate = Rc::clone(&self.host.jobs.get().gate);
            if gate.hold().is_some() {
                self.set_link(Link::Waiting);
            }
            if let Err(ended) = unless_ended(signals, gate.opened()).await {
                return Ok(ControlFlow::Break(ended));
            }
            if let Some(place) = gate.reserve()
                && let Some(given) = self.ask(gitea, &mut questions, place).await?
            {
                return Ok(ControlFlow::Continue(given));
            }
            let wait = tokio::time::sleep((self.pause)(questions.wait()));
            if let Err(ended) = unless_ended(signals, wait).await {
                return Ok(ControlFlow::Break(ended));
            }
        }
    }

    /// Asks once for a task, whose job gets `place`. No signal ends the
    /// question: the server can have given the task already.
    async fn ask(
        &mut self,
        gitea: &Gitea,
        questions: &mut Questions,
        place: Reservation,
    ) -> Result<Option<(Task, Slot)>, Failure> {
        let registration = &self.registration;
        let key = match (registration.server_type, questions.unanswered.take()) {
            (ServerType::Gitea, _) => None,
            (ServerType::Forgejo, Some(key)) => Some(key),
            (ServerType::Forgejo, None) => Some(new_guid()?),
        };
        let (client, identity) = (&self.clients.own, &registration.identity);
        let asked = gitea.fetch_task(client, identity, questions.version, key.as_deref());
        match asked.await {
            Ok(fetched) => {
                questions.answered(fetched.tasks_version);
                if self.link == Link::Reconnecting {
                    self.host.jobs.get().metrics.inc_reconnects();
                    self.output.line("Runner reconnected.")?;
                }
                self.set_link(Link::Connected);
                Ok(fetched.task.map(|task| (task, place.fill())))
            }
            Err(error) if is_gone(&error) => Err(error.into()),
            Err(error) => {
                questions.failed = questions.failed.saturating_add(1);
                questions.unanswered = key.filter(|_| error.is_transient());
                let is_first = questions.failed == 1;
                self.set_link(Link::Reconnecting);
                let level = if is_first {
                    LogLevel::Warn
                } else {
                    LogLevel::Debug
                };
                let text = format!("The server was not asked for a job: {error}");
                self.output.log(level, &text)?;
                Ok(None)
            }
        }
    }

    /// Runs `task` to its end. A drain and a retirement wait for it, and a
    /// shutdown stops it.
    async fn run(
        &mut self,
        (gitea, own): (&Gitea, &OwnServer),
        task: Task,
        signals: &mut Signals,
    ) -> io::Result<()> {
        let settings = JobSettings::for_registration(self.host.jobs.get(), &self.name);
        let mut settings = JobSettings::clone(&settings);
        settings.own_server = Some(own.clone());
        let canceller = Canceller::new(settings.cancel_timeout);
        let inputs = JobInputs {
            output: self.output.clone(),
            client: self.clients.common.clone(),
            settings: Rc::new(settings),
            version: VERSION.to_owned(),
            agent_name: self.registration.name.clone(),
            os: self.host.identity.os.clone(),
            architecture: self.host.identity.architecture.clone(),
            work_name: self.name.clone(),
            label: Ok(self.registration.instance_label()),
            canceller: canceller.clone(),
        };
        let given = GivenTask {
            gitea: gitea.clone(),
            server_type: self.registration.server_type,
            server_url: self.registration.server_url.clone(),
            identity: self.registration.identity.clone(),
            labels: self.registration.labels.clone(),
            capabilities: self.capabilities.clone(),
            task,
        };
        let stopping = async {
            turned(&mut signals.shutdown).await;
            canceller.tell(Stop::Shutdown);
            canceller.shorten(SHUTDOWN_LIMIT).await;
            pending::<Infallible>().await
        };
        let job = gitea_run::run(inputs, &given, canceller.subscribe());
        tokio::select! {
            biased;
            never = stopping => match never {},
            ended = job => ended,
        }
    }

    fn own_server(&self) -> io::Result<OwnServer> {
        let externals = &self.host.jobs.get().externals;
        let client = self.clients.own.clone();
        OwnServer::new(client, &self.registration, &self.name, externals)
    }

    fn set_link(&mut self, link: Link) {
        let settings = self.host.jobs.get();
        match (self.link == Link::Connected, link == Link::Connected) {
            (false, true) => settings.metrics.inc_connected(),
            (true, false) => settings.metrics.dec_connected(),
            _ => {}
        }
        self.link = link;
        settings.live.set(&self.name, link);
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

/// Whether the server does not know the registration any more. Every other
/// error can pass.
fn is_gone(error: &GiteaError) -> bool {
    match error {
        GiteaError::Unregistered { .. } => true,
        GiteaError::Refused { code, .. } => code == "unauthenticated",
        _ => false,
    }
}

#[cfg(test)]
#[path = "gitea_serve_tests.rs"]
mod tests;
