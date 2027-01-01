//! What can be seen and done with the process from outside. The web
//! interface and the MCP server call it and add only their own side.

use std::rc::Rc;
use std::time::{Duration, SystemTime};

use openrunner_protocol::github::Secret;
use openrunner_protocol::timestamp::millisecond_utc;
use serde::Serialize;
use tokio::sync::{Notify, oneshot};

use crate::app_connect::{Created, Form, Pending};
use crate::app_sync::{LastRead, SeenAccounts};
use crate::center::Center;
use crate::command::ServerKind;
use crate::gate::{Gate, Hold};
use crate::github_app::{Account, ConnectedApp};
use crate::history::History;
use crate::history_reader::{
    Choices, Cursor, JobDetail, JobFilter, JobPage, LogPart, ReadError, SummaryPart,
};
use crate::list::{NONE, columns};
use crate::listener::Host;
use crate::live::{Link, Live, Seen};
use crate::member::{Attached, CenterView};
use crate::operation::{
    Addition, Operation, OperationError, Operations, Outcome, ProductLabel, Removal, State,
};
use crate::registrations::Registrations;
use crate::restart::{RestartError, Restarter};
use crate::serve::one_line;
use crate::settings::{SettingsChange, SettingsError, SettingsStore, SettingsView};

/// How often the end of a connection with a GitHub App is looked for.
const CONNECT_CHECK: Duration = Duration::from_millis(100);

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RegistrationStatus {
    pub name: String,
    pub link: Link,
    /// Whether a job runs.
    pub busy: bool,
    /// The running job in the history.
    pub job: Option<String>,
    /// The kind of server it is on.
    pub server_type: ServerKind,
    /// Its address on that server; a registration made for one job has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The error line of its failure, until it is connected again. The server
    /// can have written a part of it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure: Option<String>,
}

/// An account at GitHub that the server is connected with.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AccountView {
    /// Names it in a request; empty when the accounts cannot be read.
    pub id: String,
    #[serde(flatten)]
    pub app: AppLink,
}

/// A GitHub App of the server.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum AppLink {
    /// The server has no App.
    None,
    Connected {
        slug: String,
        owner: String,
        /// Where the owner picks the repositories of the App.
        install: String,
        /// The last time the process read those repositories; none before
        /// the first time and in a process that does not read them.
        #[serde(skip_serializing_if = "Option::is_none")]
        read: Option<LastRead>,
    },
    /// The file of the App cannot be used.
    Broken { reason: String },
}

impl AppLink {
    fn of(app: ConnectedApp, read: Option<LastRead>) -> Self {
        Self::Connected {
            install: app.install(),
            slug: app.slug,
            owner: app.owner,
            read,
        }
    }

    /// The lines of the status about the App; none without an App.
    fn text(&self) -> Option<String> {
        match self {
            Self::None => None,
            Self::Connected {
                slug,
                owner,
                install,
                read,
            } => Some(format!(
                "The GitHub App {} of {} is connected.\n{}",
                one_line(slug),
                one_line(owner),
                read.as_ref()
                    .map_or_default(|read| read_text(read, install))
            )),
            Self::Broken { reason } => Some(format!(
                "The GitHub App cannot be used: {}.\n",
                one_line(reason)
            )),
        }
    }
}

/// The line of the status about the last read of the repositories, which the
/// owner chooses at `install`.
fn read_text(read: &LastRead, install: &str) -> String {
    let at = one_line(&read.at);
    match (&read.failure, read.repositories) {
        (Some(failure), _) => format!(
            "Its repositories were not read at {at}: {}.\n",
            one_line(failure)
        ),
        (None, Some(count)) => format!("It may see {count} repositories, read at {at}.\n"),
        (None, None) => format!("One step is left: choose its repositories at {install}\n"),
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Status {
    /// The version of this program.
    pub version: &'static str,
    pub machine: String,
    pub os: String,
    pub architecture: String,
    pub started_at: String,
    /// Whether the process can restart itself.
    pub can_restart: bool,
    /// Whether the process takes no new job and restarts after the running
    /// ones.
    pub restarting: bool,
    /// Why the process takes no new job, if a limit keeps it from that.
    pub hold: Option<Hold>,
    /// The version that is newer than this program, if one is known.
    pub new_version: Option<String>,
    /// Whether the process can install a new version and restart on it.
    pub can_update: bool,
    /// The App of the first account, for a reader that knows only one.
    pub github_app: AppLink,
    pub accounts: Vec<AccountView>,
    pub center: CenterView,
    pub registrations: Vec<RegistrationStatus>,
}

impl Status {
    /// The status as lines for a terminal.
    #[must_use]
    pub fn text(&self) -> String {
        let mut text = format!(
            "OpenRunner {} serves since {}.\n",
            self.version, self.started_at
        );
        if self.restarting {
            text.push_str("No new job is taken; the restart waits for the running jobs.\n");
        }
        if let Some(hold) = &self.hold {
            let hold = one_line(&hold.to_string());
            text.push_str(&["No new job is taken: ", &hold, ".\n"].concat());
        }
        if let Some(version) = &self.new_version {
            text.push_str(&["Version ", &one_line(version), " is available.\n"].concat());
        }
        for account in &self.accounts {
            text.push_str(&account.app.text().unwrap_or_default());
        }
        text.push_str(&self.center.text().unwrap_or_default());
        if self.registrations.is_empty() {
            text.push_str(NONE);
        }
        let rows: Vec<_> = self.registrations.iter().map(row).collect();
        text.push_str(&columns(&rows));
        text
    }
}

/// The name, the link and, where it can run jobs, whether one runs.
fn row(registration: &RegistrationStatus) -> Vec<String> {
    let mut row = vec![
        registration.name.clone(),
        registration.link.name().to_owned(),
    ];
    if registration.busy {
        row.push("busy".to_owned());
    } else if registration.link == Link::Connected {
        row.push("idle".to_owned());
    }
    row
}

pub struct Manager {
    machine: String,
    os: String,
    architecture: String,
    started_at: String,
    live: Rc<Live>,
    gate: Rc<Gate>,
    history: History,
    restarter: Restarter,
    settings: Rc<SettingsStore>,
    operations: Operations,
    connecting: Pending,
    /// The last read of the repositories of each account.
    app_read: SeenAccounts,
    /// Tells the one that reads them to read at once.
    app_asked: Rc<Notify>,
    center: Rc<Center>,
    attached: Rc<Attached>,
}

impl Manager {
    /// The manager of the process that serves with `host` since `now`.
    #[must_use]
    pub fn new(
        host: &Host,
        now: SystemTime,
        restarter: Restarter,
        settings: Rc<SettingsStore>,
        operations: Operations,
    ) -> Self {
        let jobs = host.jobs.get();
        let root = operations.store().root();
        let data_dir = root.parent().unwrap_or(root);
        Self {
            center: Rc::new(Center::new(data_dir, &jobs.machine_name)),
            attached: Rc::new(Attached::new(data_dir)),
            machine: jobs.machine_name.clone(),
            os: host.identity.os.clone(),
            architecture: host.identity.architecture.clone(),
            started_at: millisecond_utc(now),
            live: Rc::clone(&jobs.live),
            gate: Rc::clone(&jobs.gate),
            history: jobs.history.clone(),
            restarter,
            settings,
            operations,
            connecting: Pending::default(),
            app_read: SeenAccounts::default(),
            app_asked: Rc::default(),
        }
    }

    /// What tells the one that reads the repositories of the GitHub App to
    /// read at once.
    #[must_use]
    pub fn app_asked(&self) -> Rc<Notify> {
        Rc::clone(&self.app_asked)
    }

    /// Asks for a read of the repositories of the GitHub App. Requests that
    /// come before it starts lead to one read.
    pub fn read_app(&self) {
        self.app_asked.notify_one();
    }

    /// Where the one that reads the repositories of the accounts tells of
    /// its last reads.
    #[must_use]
    pub fn app_read(&self) -> SeenAccounts {
        Rc::clone(&self.app_read)
    }

    /// The other servers that this one manages.
    #[must_use]
    pub fn center(&self) -> &Rc<Center> {
        &self.center
    }

    /// The center of this server.
    #[must_use]
    pub fn attached(&self) -> &Rc<Attached> {
        &self.attached
    }

    /// The name of this machine.
    #[must_use]
    pub fn machine(&self) -> &str {
        &self.machine
    }

    /// The registrations of this machine.
    #[must_use]
    pub fn registrations(&self) -> &Registrations {
        self.operations.store()
    }

    /// Starts to add the registration `name` for `url` with a registration
    /// `token`, without telling the admin of it. It takes over the
    /// registration of that name that GitHub still lists only when that one
    /// has the number `replace`.
    ///
    /// # Errors
    ///
    /// Fails when the process waits for its restart or another operation
    /// runs.
    pub fn add_quietly(
        &self,
        url: &str,
        name: &str,
        token: Secret,
        replace: Option<u64>,
        label: ProductLabel,
    ) -> Result<oneshot::Receiver<Outcome>, OperationError> {
        self.check_not_restarting()?;
        self.operations
            .add_quietly(url, name, token, replace, label)
    }

    /// Starts to delete the files of the registration `name`, without
    /// telling the admin of it.
    ///
    /// # Errors
    ///
    /// Fails when the process waits for its restart or another operation
    /// runs.
    pub fn close_quietly(&self, name: &str) -> Result<oneshot::Receiver<Outcome>, OperationError> {
        self.check_not_restarting()?;
        self.operations.close_quietly(name)
    }

    /// The form that registers a GitHub App for this server, for the page
    /// at `origin`: in `organization`, or in the account of the admin.
    ///
    /// # Errors
    ///
    /// Fails when the process waits for its restart, `organization` is no
    /// name of one or is connected already, or the server has as many
    /// accounts as it may have.
    pub fn start_connect(
        &self,
        origin: &str,
        organization: Option<&str>,
    ) -> Result<Form, OperationError> {
        let organization = named(organization);
        self.check_can_connect(organization)?;
        let redirect = format!("{origin}/");
        let form = self.connecting.open(&self.machine, &redirect, organization);
        Ok(form?)
    }

    /// The address of the page of this server that registers a GitHub App,
    /// for a browser that reaches the server at `origin` and has no open
    /// page of it. GitHub sends that browser back to the server, where
    /// [`Self::finish_connect`] takes its answer.
    ///
    /// # Errors
    ///
    /// Fails as [`Self::start_connect`] does.
    pub fn start_connect_page(
        &self,
        origin: &str,
        organization: Option<&str>,
    ) -> Result<String, OperationError> {
        let organization = named(organization);
        self.check_can_connect(organization)?;
        let address = self
            .connecting
            .open_page(&self.machine, origin, organization);
        Ok(address?)
    }

    /// Ends what a sign-in opened and what needs none after it: the form that
    /// connects an account of GitHub, and the code for another server. The
    /// one who opened them may be the reason why the sign-in changes.
    pub fn end_open_ways(&self) {
        self.connecting.end();
        self.center.end_code();
    }

    /// The form of the page whose address ends with `secret`.
    #[must_use]
    pub fn connect_page(&self, secret: &str) -> Option<Form> {
        self.connecting.page(secret)
    }

    fn check_can_connect(&self, organization: Option<&str>) -> Result<(), OperationError> {
        self.check_not_restarting()?;
        Ok(self.operations.apps().check_new(organization)?)
    }

    /// Ends the connection with the account `id`. The registrations that
    /// were opened for it close after their running jobs, here and on the
    /// servers of this center.
    ///
    /// # Errors
    ///
    /// Fails when there is no such account or its files cannot be changed.
    pub fn remove_account(&self, id: &str) -> Result<(), OperationError> {
        self.operations.apps().remove(id)?;
        self.app_asked.notify_one();
        self.center.tell_members();
        Ok(())
    }

    /// Starts to take the App that GitHub `created` from the form of this
    /// server. The form is good for one answer that starts the operation:
    /// GitHub takes the code for an hour, so an answer that came while
    /// nothing could start is good again later.
    ///
    /// # Errors
    ///
    /// Fails when the answer does not belong to the form that is out, the
    /// process waits for its restart or the operation cannot start.
    pub fn finish_connect(&self, created: Created) -> Result<Operation, OperationError> {
        if !self.connecting.holds(&created.state) {
            return Err(OperationError::State);
        }
        self.check_not_restarting()?;
        let started = self.operations.connect(created.code)?;
        self.connecting.end();
        Ok(started)
    }

    /// Waits until the connection with the number `id` that
    /// [`Self::finish_connect`] started has ended, and gives the App; none
    /// when the server did not get it.
    pub async fn connected(&self, id: u64) -> Option<ConnectedApp> {
        let runs = |it: Operation| it.id == id && it.state == State::Running;
        while self.operation().is_some_and(runs) {
            tokio::time::sleep(CONNECT_CHECK).await;
        }
        let ended = self
            .operation()
            .filter(|it| it.id == id && it.state == State::Done)?;
        self.operations.apps().of_owner(&ended.name).ok().flatten()
    }

    fn accounts(&self) -> Vec<AccountView> {
        match self.operations.apps().accounts() {
            Ok(accounts) => accounts.into_iter().map(|it| self.account(it)).collect(),
            Err(error) => vec![AccountView {
                id: String::new(),
                app: AppLink::Broken {
                    reason: error.to_string(),
                },
            }],
        }
    }

    fn account(&self, account: Account) -> AccountView {
        let app = match account.store.app() {
            Ok(None) => AppLink::None,
            Ok(Some(app)) => AppLink::of(app, self.app_read.borrow().get(&account.id).cloned()),
            Err(error) => AppLink::Broken {
                reason: error.to_string(),
            },
        };
        AccountView {
            id: account.id,
            app,
        }
    }

    /// The running operation or the last one.
    #[must_use]
    pub fn operation(&self) -> Option<Operation> {
        self.operations.current()
    }

    /// Starts to add a registration.
    ///
    /// # Errors
    ///
    /// Fails when the process waits for its restart or the operation cannot
    /// start.
    pub fn add_registration(&self, addition: Addition) -> Result<Operation, OperationError> {
        self.check_not_restarting()?;
        self.operations.add(addition)
    }

    /// Starts to remove a registration.
    ///
    /// # Errors
    ///
    /// Fails when the process waits for its restart or the operation cannot
    /// start.
    pub fn remove_registration(&self, removal: Removal) -> Result<Operation, OperationError> {
        self.check_not_restarting()?;
        self.operations.remove(removal)
    }

    /// Starts to install the new version that was found. The process
    /// restarts on it by itself after the running jobs.
    ///
    /// # Errors
    ///
    /// Fails when the process waits for its restart already or could not
    /// restart, or the operation cannot start.
    pub fn update(&self) -> Result<Operation, OperationError> {
        self.check_not_restarting()?;
        self.restarter.check()?;
        self.operations.update()
    }

    /// Whether the process takes no new job and restarts after the running
    /// ones.
    #[must_use]
    pub fn is_restarting(&self) -> bool {
        self.restarter.is_restarting()
    }

    fn check_not_restarting(&self) -> Result<(), OperationError> {
        if self.is_restarting() {
            return Err(OperationError::Restarting);
        }
        Ok(())
    }

    /// The settings of the config file and of each registration.
    ///
    /// # Errors
    ///
    /// Fails when the file cannot be read or holds a wrong value.
    pub fn settings(&self) -> Result<SettingsView, SettingsError> {
        let served = self.live.registrations().into_iter();
        self.settings.view(served.map(|seen| seen.name).collect())
    }

    /// Writes `change` to the config file, puts it in use and returns the
    /// settings after it.
    ///
    /// # Errors
    ///
    /// Fails when the change is refused or cannot be written; the file is
    /// unchanged then.
    pub async fn change_settings(
        &self,
        change: &SettingsChange,
    ) -> Result<SettingsView, SettingsError> {
        self.settings.change(change).await?;
        self.settings()
    }

    /// Sets the values of the login of the web interface and of MCP, which
    /// [`Self::change_settings`] refuses. Only the web interface calls it,
    /// after the user confirmed the change.
    ///
    /// # Errors
    ///
    /// Fails as [`Self::change_settings`] does.
    pub(crate) async fn set_access(
        &self,
        values: &[(&'static str, Option<String>)],
    ) -> Result<(), SettingsError> {
        self.settings.set_hidden(values).await
    }

    /// Whether an environment variable sets the setting `key`.
    pub(crate) fn is_locked(&self, key: &str) -> bool {
        self.settings.is_locked(key)
    }

    #[must_use]
    pub fn status(&self) -> Status {
        let running = self.history.running();
        let job_of = |name: &str| {
            let job = running
                .iter()
                .find(|(_, registration)| *registration == name);
            job.map(|(id, _)| id.clone())
        };
        let hold = self.gate.hold();
        let link_of = |seen: &Seen| match seen.link {
            Link::Connected if hold.is_some() && !seen.busy => Link::Waiting,
            link => link,
        };
        let registrations = self
            .live
            .registrations()
            .into_iter()
            .map(|seen| RegistrationStatus {
                job: job_of(&seen.name),
                link: link_of(&seen),
                name: seen.name,
                busy: seen.busy,
                server_type: seen.server,
                url: seen.url,
                failure: seen.failure,
            })
            .collect();
        let accounts = self.accounts();
        let first = accounts.first().map(|account| account.app.clone());
        Status {
            version: env!("CARGO_PKG_VERSION"),
            machine: self.machine.clone(),
            os: self.os.clone(),
            architecture: self.architecture.clone(),
            started_at: self.started_at.clone(),
            can_restart: self.restarter.is_possible(),
            restarting: self.is_restarting(),
            hold,
            new_version: self.operations.updates().new_version(),
            can_update: self.operations.updates().can_install(),
            github_app: first.unwrap_or(AppLink::None),
            accounts,
            center: self.attached.view(),
            registrations,
        }
    }

    /// The jobs of page `page`, counted from 1, that `filter` takes.
    ///
    /// # Errors
    ///
    /// Fails when the history cannot be read.
    pub async fn jobs(&self, page: usize, filter: JobFilter) -> Result<JobPage, ReadError> {
        self.history.page(page, filter).await
    }

    /// Keeps the jobs that start from now on in the history, also without a
    /// web interface of this server.
    pub fn record_jobs(&self) {
        self.history.turn_on();
    }

    /// The repositories and the registrations of the jobs in the history.
    ///
    /// # Errors
    ///
    /// Fails when the history cannot be read.
    pub async fn job_choices(&self) -> Result<Choices, ReadError> {
        self.history.choices().await
    }

    /// The job `id` with its steps.
    ///
    /// # Errors
    ///
    /// Fails when the history has no such job or cannot be read.
    pub async fn job(&self, id: String) -> Result<JobDetail, ReadError> {
        self.history.job(id).await
    }

    /// The log of the step `step` of the job `id` from `from` on, at most
    /// `limit` bytes of it.
    ///
    /// # Errors
    ///
    /// Fails when the history has no such job or cannot be read.
    pub async fn log(
        &self,
        id: String,
        step: String,
        from: Cursor,
        limit: u64,
    ) -> Result<LogPart, ReadError> {
        self.history.log(id, step, from, limit).await
    }

    /// The summary of the step `step` of the job `id`, in Markdown, from the
    /// byte `offset` on, at most `limit` bytes of it.
    ///
    /// # Errors
    ///
    /// Fails when the step has no summary or it cannot be read.
    pub async fn summary(
        &self,
        id: String,
        step: String,
        offset: u64,
        limit: u64,
    ) -> Result<SummaryPart, ReadError> {
        self.history.summary(id, step, offset, limit).await
    }

    /// Asks the job `id` to stop as cancelled; returns false when it does
    /// not run. The job gets the shortest time a cancelled job may take.
    #[must_use]
    pub fn cancel(&self, id: &str) -> bool {
        self.history.cancel(id, Duration::ZERO)
    }

    /// Lets the process take no new job and restart after the running ones.
    ///
    /// # Errors
    ///
    /// Fails when the process cannot restart itself, or could not start with
    /// the settings on disk.
    pub fn restart(&self) -> Result<(), RestartError> {
        self.restarter.restart()
    }
}

/// The name of `organization` without the space around it, unless nothing is
/// left.
fn named(organization: Option<&str>) -> Option<&str> {
    organization.map(str::trim).filter(|name| !name.is_empty())
}

#[cfg(test)]
#[path = "manage_tests.rs"]
mod tests;
