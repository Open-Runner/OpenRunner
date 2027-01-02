//! The registrations that the GitHub Apps of the server lead to, one App for
//! each connected account. While the setting `github_app_sync` is on, a
//! serving process reads now and then which repositories the owner chose. A chosen repository
//! without a registration on this machine gets one, and a registration that
//! was opened here in this way is closed when its repository is chosen no
//! more. A registration that somebody else added is never changed, and what an
//! account lists never closes a registration of another one.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use openrunner_protocol::github::{Api, GitHubUrl, Scope, Secret, TokenKind};
use openrunner_protocol::github_app::Repository;
use openrunner_protocol::jwt;
use openrunner_protocol::timestamp::millisecond_utc;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, Notify, oneshot, watch};
use tokio::time::Instant;

use crate::auto_update::turned_on;
use crate::command::Terminal;
use crate::config::LogLevel;
use crate::distribution::Distributor;
use crate::files::{self, Access, FileError};
use crate::gitea_registration;
use crate::github_app::{Account, AppStore, Apps};
use crate::manage::Manager;
use crate::operation::{OperationError, Outcome, ProductLabel, State};
use crate::registration::RegistrationDir;
use crate::registrations::Registrations;
use crate::serve::{one_line, turned};

/// The marks of the registrations that the center of this server asked for.
const CENTER_FILE: &str = "center-registrations.json";

/// The most marks of one App, and the size of the largest file of them.
const OF_APP: (usize, u64) = (1000, 512 * 1024);

/// The same for a center, which gives the repositories of all its accounts.
const OF_CENTER: (usize, u64) = (CENTER_LIMIT, 5 * 1024 * 1024);

/// The most registrations that a member opens for its center.
pub const CENTER_LIMIT: usize = 10_000;

/// The most failures that are kept as written.
const TOLD_LIMIT: usize = 1000;

/// When a serving process reads the repositories of the App.
#[derive(Clone, Copy)]
pub struct Pace {
    /// The wait before the first read.
    pub first: Duration,
    pub interval: Duration,
    /// The wait for the next look while the server has no App, and while no
    /// repository of a new one can be read.
    pub soon: Duration,
    /// How many looks may follow so soon while GitHub is asked.
    pub soon_looks: u32,
    /// The wait between two registrations that are opened, in which the
    /// admin can start an operation, and before another try while one runs.
    pub between: Duration,
    /// How often a start is tried while another operation runs.
    pub tries: u32,
}

impl Pace {
    pub const USUAL: Self = Self {
        first: Duration::from_secs(20),
        interval: Duration::from_mins(5),
        soon: Duration::from_secs(5),
        soon_looks: 120,
        between: Duration::from_secs(2),
        tries: 30,
    };
}

/// The number in the mark of a registration that is about to be opened. GitHub
/// gives none below 1.
const OPENING: u64 = 0;

/// A registration that was opened here for a repository of the App. It is
/// written before the operation, which goes on when the process ends and the
/// look that waits for it is dropped.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mark {
    /// The name of its directory.
    pub name: String,
    pub url: String,
    /// Its number on GitHub, or [`OPENING`]. A registration that was added
    /// later under the same name has another one.
    pub agent_id: u64,
    /// Whether it was closed here or is about to be. GitHub still lists it then, and only
    /// the one with this number may be taken over under the name again.
    #[serde(default)]
    pub closed: bool,
}

/// The marks of `marks` that fit in a file of `limit`: the oldest closed ones
/// go first.
fn fitting(marks: &[Mark], limit: usize) -> Vec<Mark> {
    let mut over = marks.len().saturating_sub(limit);
    let keeps = |mark: &&Mark| {
        let goes = over > 0 && mark.closed;
        over -= usize::from(goes);
        !goes
    };
    marks.iter().filter(keeps).cloned().collect()
}

/// The file of the marks. Without a mark no registration is ever closed,
/// so a file that cannot be read stops the work instead.
#[derive(Clone, Debug)]
pub struct Marks {
    path: PathBuf,
    /// The most marks and bytes that are read.
    limit: (usize, u64),
}

impl Marks {
    /// The marks of an App, in the file `path`.
    #[must_use]
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            limit: OF_APP,
        }
    }

    /// The marks of what the center of this server asked for.
    #[must_use]
    pub fn of_center(data_dir: &Path) -> Self {
        Self {
            path: data_dir.join(CENTER_FILE),
            limit: OF_CENTER,
        }
    }

    /// The marks; none without the file.
    ///
    /// # Errors
    ///
    /// Fails when the file cannot be read, another account can read it, or
    /// it does not hold marks.
    pub fn read(&self) -> Result<Vec<Mark>, String> {
        let text = match files::read_text_within(&self.path, Access::Private, self.limit.1) {
            Ok(text) => text,
            Err(FileError::Io { source, .. }) if source.kind() == io::ErrorKind::NotFound => {
                return Ok(Vec::new());
            }
            Err(error) => return Err(error.to_string()),
        };
        let marks: Vec<Mark> = serde_json::from_str(&text)
            .map_err(|_| format!("{}: not the file of the marks", self.path.display()))?;
        if marks.len() > self.limit.0 {
            return Err(format!("{}: too many marks", self.path.display()));
        }
        Ok(marks)
    }

    /// Whether `owner` may take the marks over: each one is about a repository
    /// of it. A file that cannot be read may hold any mark.
    #[must_use]
    pub fn are_of(&self, owner: &str) -> bool {
        let marks = self.read();
        marks.is_ok_and(|marks| marks.iter().all(|mark| is_of(mark, owner)))
    }

    /// Replaces the marks.
    ///
    /// # Errors
    ///
    /// Fails when the file cannot be written; the old marks stay then.
    pub fn write(&self, marks: &[Mark]) -> Result<(), String> {
        let text = serde_json::to_string(&fitting(marks, self.limit.0))
            .map_err(|error| error.to_string())?;
        files::write_private_for_owner(&self.path, text.as_bytes())
            .map_err(|error| error.to_string())
    }
}

/// The files of the marks of this server: those of its accounts, connected
/// and removed, and the one of its center. Each of them is the work of one
/// look at a time.
pub struct Sides {
    pub apps: Apps,
    pub center: Marks,
    /// Held by the look that runs. It keeps the marks of its file in memory
    /// until its end, so no other look may change the file before.
    turn: Mutex<()>,
}

impl Sides {
    #[must_use]
    pub fn new(apps: Apps, center: Marks) -> Self {
        Self {
            apps,
            center,
            turn: Mutex::new(()),
        }
    }

    /// Every file of marks but `own`.
    fn others(&self, own: &Marks) -> Result<Vec<Marks>, String> {
        let accounts = self.apps.accounts().map_err(|error| error.to_string())?;
        let removed = self.apps.removed().map_err(|error| error.to_string())?;
        let accounts = accounts.into_iter().map(|account| account.marks);
        let mut all: Vec<Marks> = accounts.chain(removed).map(Marks::new).collect();
        all.push(self.center.clone());
        all.retain(|marks| marks.path != own.path);
        Ok(all)
    }
}

/// What a registration of this machine tells about itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Local {
    pub name: String,
    /// The address and the number on GitHub; none when its files cannot be
    /// read.
    pub known: Option<(String, u64)>,
}

/// A registration that a repository gets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Addition {
    pub url: GitHubUrl,
    pub name: String,
    /// The number on GitHub of the registration of this name that is taken
    /// over: the one that was closed here for the same repository. One
    /// with another number is the one of another machine and stays.
    pub replace: Option<u64>,
}

/// The present addresses of repositories that have another one now, each
/// with the old address.
pub type Renamed = Vec<(String, GitHubUrl)>;

/// What one look does.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Plan {
    pub adds: Vec<Addition>,
    /// The registrations that are closed.
    pub closes: Vec<Mark>,
    /// The marks that still hold: of a registration that is still the one
    /// that was opened, and of a closed one whose name nothing else has.
    pub kept: Vec<Mark>,
    /// The names that a chosen repository needs and another registration
    /// has.
    pub taken: Vec<String>,
    /// The registrations that cannot be read. While there is one, no
    /// repository gets a registration.
    pub unread: Vec<String>,
}

/// Whether two addresses name the same repository. GitHub tells no upper
/// from lower case in them.
fn is_same(one: &str, other: &str) -> bool {
    one.trim_end_matches('/')
        .eq_ignore_ascii_case(other.trim_end_matches('/'))
}

/// The name of the registration that `machine` opens for `repo`, with only
/// the characters that the name of a registration may hold.
#[must_use]
pub fn name_for(machine: &str, repo: &str) -> String {
    let allowed = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
    let name: String = [machine, "-", repo]
        .concat()
        .chars()
        .map(|c| if allowed(c) { c } else { '-' })
        .collect();
    // A name that starts with a dot is the name of no registration.
    match name.strip_prefix('.') {
        Some(rest) => ["-", rest].concat(),
        None => name,
    }
}

/// `mark` as the registrations of this machine tell it; none when it leads to
/// its registration no more. The registration shows how an operation ended
/// that no look saw to its end.
fn standing(mark: &Mark, local: &[Local]) -> Option<Mark> {
    let Some(found) = local.iter().find(|local| local.name == mark.name) else {
        // A closed one stays until something else has its name.
        return mark.closed.then(|| mark.clone());
    };
    // One that cannot be read now keeps its mark for later.
    let Some((url, agent_id)) = &found.known else {
        return Some(mark.clone());
    };
    let fits = mark.agent_id == OPENING || mark.agent_id == *agent_id;
    (fits && is_same(url, &mark.url)).then(|| Mark {
        agent_id: *agent_id,
        closed: false,
        ..mark.clone()
    })
}

/// What to do when the App may see `selected`, this machine has `local` and
/// opened `marks` itself. Only a mark whose registration is still the one
/// that was opened leads to a close, and a repository that has any
/// registration here gets no second one. A registration keeps the address
/// that its repository had before one of `renamed`.
#[must_use]
pub fn plan(
    machine: &str,
    selected: &[GitHubUrl],
    local: &[Local],
    marks: &[Mark],
    renamed: &Renamed,
) -> Plan {
    let present = |url: &str| -> String {
        let new = renamed.iter().find(|(old, _)| is_same(old, url));
        new.map_or(url, |(_, new)| new.as_str()).to_owned()
    };
    let is_read = |mark: &Mark| {
        let mut local = local.iter();
        local.any(|local| local.name == mark.name && local.known.is_some())
    };
    let is_selected = |url: &str| selected.iter().any(|one| is_same(one.as_str(), url));
    let mut kept: Vec<Mark> = Vec::new();
    for mark in marks.iter().filter_map(|mark| standing(mark, local)) {
        // One that was closed and is opened again can have both marks.
        if !kept.contains(&mark) {
            kept.push(mark);
        }
    }
    let closes = kept
        .iter()
        .filter(|mark| !mark.closed && is_read(mark) && !is_selected(&present(&mark.url)));
    let unread = local.iter().filter(|local| local.known.is_none());
    let mut plan = Plan {
        closes: closes.cloned().collect(),
        unread: unread.map(|local| local.name.clone()).collect(),
        kept,
        ..Plan::default()
    };
    // A registration that cannot be read may be the one of any repository.
    if !plan.unread.is_empty() {
        return plan;
    }
    let mut names: Vec<String> = local.iter().map(|local| local.name.clone()).collect();
    for url in selected {
        let Scope::Repository { owner, repo } = url.scope() else {
            continue;
        };
        let has_one = |local: &Local| {
            let known = local.known.as_ref();
            known.is_some_and(|(known, _)| is_same(&present(known), url.as_str()))
        };
        if local.iter().any(has_one) {
            continue;
        }
        let usual = name_for(machine, repo);
        let was_closed = |mark: &&Mark| mark.closed && is_same(&mark.url, url.as_str());
        let before = plan.kept.iter().find(was_closed);
        // The same name of a repository in two accounts is no conflict.
        let with_owner = name_for(machine, &[owner, "-", repo].concat());
        let wanted = before.map(|mark| mark.name.clone());
        let wanted = wanted.into_iter().chain([usual.clone(), with_owner]);
        let is_free = |name: &String| !names.iter().any(|one| one.eq_ignore_ascii_case(name));
        let Some(name) = wanted.into_iter().find(is_free) else {
            plan.taken.push(usual);
            continue;
        };
        names.push(name.clone());
        plan.adds.push(Addition {
            replace: before
                .filter(|mark| mark.name == name)
                .map(|mark| mark.agent_id),
            url: url.clone(),
            name,
        });
    }
    plan
}

/// The repositories that the App may see.
pub struct Listing {
    /// Acts as the App in the account of the owner; none while the App is
    /// installed nowhere.
    pub token: Option<Secret>,
    pub repositories: Vec<Repository>,
}

/// The repositories that get a registration on this machine.
pub struct Selection {
    /// Whether the owner has installed the App.
    pub is_installed: bool,
    pub repositories: Vec<GitHubUrl>,
    /// The name of this machine for the registrations, when it is another
    /// one than the usual.
    pub machine: Option<String>,
}

/// What a look needs from GitHub and from the operations of the process.
pub(crate) trait Work {
    /// The repositories of the App; none while the server has no App.
    async fn read(&self) -> Result<Option<Selection>, String>;

    /// A registration token for `url`.
    async fn token(&self, url: &GitHubUrl) -> Result<Secret, String>;

    /// The address that the repository `url` has now; none when there is none
    /// to be seen.
    async fn present(&self, url: &GitHubUrl) -> Result<Option<GitHubUrl>, String>;

    /// Whether the one that chooses the repositories is still there. What
    /// it chose is not carried out further when it is gone.
    fn is_there(&self) -> bool {
        true
    }

    fn add(
        &self,
        addition: &Addition,
        token: Secret,
    ) -> Result<oneshot::Receiver<Outcome>, OperationError>;

    fn close(&self, name: &str) -> Result<oneshot::Receiver<Outcome>, OperationError>;
}

/// GitHub as the App of the server sees it.
pub struct Source {
    pub api: Api,
    pub client: Client,
    pub clock: fn() -> SystemTime,
}

impl Source {
    /// The repositories of the App in `store`; none when there is no App. An
    /// App that the owner of it has installed nowhere may see none.
    ///
    /// # Errors
    ///
    /// Fails when the file of the App cannot be used, when GitHub does not
    /// answer every question, and when only an account of another name
    /// installed the App, as after a rename.
    pub async fn read(&self, store: &AppStore) -> Result<Option<Listing>, String> {
        let Some((app, key)) = store.key().map_err(|error| error.to_string())? else {
            return Ok(None);
        };
        let assertion = jwt::app_assertion(&key, &app.client_id, (self.clock)());
        let assertion = Secret::new(assertion.map_err(|error| error.to_string())?);
        let (api, client) = (&self.api, &self.client);
        let installations = api.app_installations(client, &assertion).await;
        let installations = installations.map_err(|error| error.to_string())?;
        if installations.is_empty() {
            return Ok(Some(Listing {
                token: None,
                repositories: Vec::new(),
            }));
        }
        let owned = installations
            .into_iter()
            .find(|installation| installation.account.eq_ignore_ascii_case(&app.owner))
            .ok_or_else(|| {
                let owner = one_line(&app.owner);
                format!("GitHub lists no account {owner} for the App. Was the account renamed?")
            })?;
        let token = api.installation_token(client, &assertion, owned.id).await;
        let token = token.map_err(|error| error.to_string())?;
        let repositories = api.installation_repositories(client, &token).await;
        Ok(Some(Listing {
            repositories: repositories.map_err(|error| error.to_string())?,
            token: Some(token),
        }))
    }

    /// A registration token for `url`.
    ///
    /// # Errors
    ///
    /// Fails when the App is not installed or GitHub gives no token.
    pub async fn token(&self, listing: &Listing, url: &GitHubUrl) -> Result<Secret, String> {
        let Some(token) = &listing.token else {
            return Err("the GitHub App is not installed".to_owned());
        };
        let kind = TokenKind::Registration;
        let asked = self.api.app_runner_token(&self.client, url, token, kind);
        asked.await.map_err(|error| error.to_string())
    }
}

impl Source {
    /// The address that the repository `url` has now; none when the App may
    /// see none there.
    ///
    /// # Errors
    ///
    /// Fails when GitHub does not tell.
    pub async fn present(
        &self,
        listing: &Listing,
        url: &GitHubUrl,
    ) -> Result<Option<GitHubUrl>, String> {
        let Some(token) = &listing.token else {
            return Ok(None);
        };
        let asked = self.api.current_repository(&self.client, url, token);
        asked.await.map_err(|error| error.to_string())
    }
}

/// An account at GitHub and the operations of a serving process.
pub struct Live {
    pub source: Rc<Distributor>,
    pub manager: Rc<Manager>,
    /// None for what is left of a removed account, which chooses nothing.
    pub account: Option<Account>,
}

impl Work for Live {
    async fn read(&self) -> Result<Option<Selection>, String> {
        let Some(account) = &self.account else {
            return Ok(Some(Selection {
                is_installed: true,
                repositories: Vec::new(),
                machine: None,
            }));
        };
        let listing = self.source.read_now(account).await?;
        Ok(listing.map(|listing| Selection {
            is_installed: listing.token.is_some(),
            repositories: listing
                .repositories
                .iter()
                .map(|repository| repository.url.clone())
                .collect(),
            machine: None,
        }))
    }

    async fn token(&self, url: &GitHubUrl) -> Result<Secret, String> {
        let account = self.account.as_ref().ok_or("the account was removed")?;
        self.source.token(account, url).await
    }

    async fn present(&self, url: &GitHubUrl) -> Result<Option<GitHubUrl>, String> {
        match &self.account {
            Some(account) => self.source.present(account, url).await,
            None => Ok(None),
        }
    }

    fn is_there(&self) -> bool {
        let account = self.account.as_ref();
        account.is_none_or(|account| account.store.is_taken())
    }

    fn add(
        &self,
        addition: &Addition,
        token: Secret,
    ) -> Result<oneshot::Receiver<Outcome>, OperationError> {
        let Addition { url, name, replace } = addition;
        self.manager
            .add_quietly(url.as_str(), name, token, *replace, ProductLabel::Own)
    }

    fn close(&self, name: &str) -> Result<oneshot::Receiver<Outcome>, OperationError> {
        self.manager.close_quietly(name)
    }
}

/// The last look, for the status.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LastRead {
    pub at: String,
    /// How many repositories the App may see; none when the look failed, and
    /// without a failure when the App is installed nowhere.
    pub repositories: Option<usize>,
    pub failure: Option<String>,
}

/// Where the status finds the last look.
pub type Seen = Rc<RefCell<Option<LastRead>>>;

/// Where the status finds the last look at each account, by its id.
pub type SeenAccounts = Rc<RefCell<BTreeMap<String, LastRead>>>;

/// What a look found at GitHub.
enum Found {
    /// The server has no App.
    NoApp,
    /// The owner installed the App nowhere yet.
    Nowhere,
    /// The App may see so many repositories.
    Repositories(usize),
}

/// Whose App chooses the repositories, for the lines in the log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Chooser {
    Own,
    /// The App of this account, when the server has more than one.
    Account(String),
    Center,
    /// Nobody any more: the account was removed.
    Removed,
}

impl Chooser {
    fn app(&self) -> String {
        match self {
            Self::Own => "the GitHub App".to_owned(),
            Self::Account(owner) => format!("the GitHub App of {}", one_line(owner)),
            Self::Center => "the center".to_owned(),
            Self::Removed => "the removed account".to_owned(),
        }
    }

    fn gives(&self) -> &'static str {
        match self {
            Self::Own | Self::Account(_) => "the GitHub App may see its repository",
            Self::Center => "the center gives its repository to this server",
            Self::Removed => "its GitHub account is connected",
        }
    }
}

/// How an operation of a look ended.
enum Ended {
    With(Outcome),
    /// Nobody tells it, because the process ends.
    Untold,
    NotStarted,
}

/// What keeps the registrations of the App in step with its repositories.
pub(crate) struct AppSync<W> {
    pub work: W,
    pub chooser: Chooser,
    pub store: Registrations,
    pub marks: Marks,
    pub sides: Rc<Sides>,
    /// The name of the machine, with which each name starts.
    pub machine: String,
    /// The setting `github_app_sync`.
    pub is_on: watch::Receiver<bool>,
    pub seen: Seen,
    /// Gets a word when the owner wants a look at once.
    pub asked: Rc<Notify>,
    pub clock: fn() -> SystemTime,
    /// The failures that the log has, so that a failure that comes with
    /// every look is written once.
    pub told: BTreeSet<String>,
}

impl<W: Work> AppSync<W> {
    /// Looks now and then as `pace` tells while the setting is on, and at
    /// once when it is turned on or a look is asked for. While the owner is
    /// about to connect the App or to choose its repositories, the looks
    /// come soon after each other. A look that fails is written and comes
    /// again.
    ///
    /// # Errors
    ///
    /// Fails when a line cannot be written to `terminal`.
    pub async fn follow<T: Terminal>(
        mut self,
        pace: Pace,
        terminal: &Rc<RefCell<T>>,
    ) -> io::Result<()> {
        tokio::time::sleep(pace.first).await;
        let mut soon_left = pace.soon_looks;
        loop {
            turned(&mut self.is_on).await;
            self.is_on.borrow_and_update();
            // This look answers every request that came before it.
            tokio::select! {
                biased;
                () = self.asked.notified() => {}
                () = std::future::ready(()) => {}
            }
            let read = self.look(pace, terminal).await?;
            let wait = match &read {
                // This look asked GitHub nothing.
                None => {
                    soon_left = pace.soon_looks;
                    pace.soon
                }
                Some(read) if read.repositories.is_none() && soon_left > 0 => {
                    soon_left -= 1;
                    pace.soon
                }
                Some(_) => pace.interval,
            };
            if let Some(read) = read {
                self.seen.replace(Some(read));
            }
            tokio::select! {
                () = tokio::time::sleep(wait) => {}
                () = turned_on(&mut self.is_on) => {}
                () = self.asked.notified() => soon_left = pace.soon_looks,
            }
        }
    }

    /// One look; none while the server has no App.
    async fn look<T: Terminal>(
        &mut self,
        pace: Pace,
        terminal: &Rc<RefCell<T>>,
    ) -> io::Result<Option<LastRead>> {
        let at = millisecond_utc((self.clock)());
        let repositories = match self.carry_out(pace, terminal).await? {
            Ok(Found::NoApp) => {
                self.seen.replace(None);
                return Ok(None);
            }
            Ok(Found::Nowhere) => None,
            Ok(Found::Repositories(count)) => Some(count),
            Err(failure) => {
                let failure = one_line(&failure);
                let app = self.chooser.app();
                let line = format!("The repositories of {app} were not read: {failure}");
                self.tell_once("", &failure, &line, terminal)?;
                return Ok(Some(LastRead {
                    at,
                    repositories: None,
                    failure: Some(failure),
                }));
            }
        };
        // The next failure of a read is news again.
        self.told.retain(|told| !told.starts_with('\n'));
        Ok(Some(LastRead {
            at,
            repositories,
            failure: None,
        }))
    }

    /// Reads everything and changes the registrations. Returns what GitHub
    /// told, or why nothing was changed.
    async fn carry_out<T: Terminal>(
        &mut self,
        pace: Pace,
        terminal: &Rc<RefCell<T>>,
    ) -> io::Result<Result<Found, String>> {
        let sides = Rc::clone(&self.sides);
        let _turn = sides.turn.lock().await;
        let selection = match self.work.read().await {
            Ok(Some(selection)) => selection,
            Ok(None) => return Ok(Ok(Found::NoApp)),
            Err(failure) => return Ok(Err(failure)),
        };
        let plan = match self.planned(&selection, terminal).await? {
            Ok(plan) => plan,
            Err(failure) => return Ok(Err(failure)),
        };
        self.change(&selection, plan, pace, terminal).await?;
        Ok(Ok(if selection.is_installed {
            Found::Repositories(selection.repositories.len())
        } else {
            Found::Nowhere
        }))
    }

    /// Reads the marks and the registrations, and drops the marks that lead
    /// to their registration no more.
    async fn planned<T: Terminal>(
        &mut self,
        selection: &Selection,
        terminal: &Rc<RefCell<T>>,
    ) -> io::Result<Result<Plan, String>> {
        let local = match self.local() {
            Ok(local) => local,
            Err(failure) => return Ok(Err(failure)),
        };
        if let Err(failure) = self.take_over(&selection.repositories, &local, terminal)? {
            return Ok(Err(failure));
        }
        let machine = selection.machine.as_ref().unwrap_or(&self.machine);
        let marks = match self.marks.read() {
            Ok(marks) => marks,
            Err(failure) => return Ok(Err(failure)),
        };
        let plan_for =
            |renamed: &Renamed| plan(machine, &selection.repositories, &local, &marks, renamed);
        let mut plan = plan_for(&Renamed::new());
        // Only a repository that seems to be new can be one that had another
        // name.
        if plan.adds.len() + plan.taken.len() + plan.unread.len() > 0 {
            let (renamed, unknown) = self.present_names(&plan.closes).await;
            plan = plan_for(&renamed);
            self.wait_for_names(&mut plan, &unknown, terminal)?;
        }
        if plan.kept != marks
            && let Err(failure) = self.marks.write(&plan.kept)
        {
            return Ok(Err(failure));
        }
        Ok(Ok(plan))
    }

    /// Takes out of `plan` what depends on the names that are `unknown`.
    fn wait_for_names<T: Terminal>(
        &mut self,
        plan: &mut Plan,
        unknown: &BTreeMap<String, String>,
        terminal: &Rc<RefCell<T>>,
    ) -> io::Result<()> {
        if unknown.is_empty() {
            return Ok(());
        }
        plan.closes.retain(|mark| !unknown.contains_key(&mark.name));
        plan.adds.clear();
        plan.taken.clear();
        for (name, failure) in unknown {
            let line = format!(
                "The registration {name} stays and none is added until the present name of its \
                 repository is known: {failure}"
            );
            self.tell_once(name, "unknown_name", &line, terminal)?;
        }
        Ok(())
    }

    /// The present addresses of the repositories of `closes`, and why one is
    /// not known by the name of its registration.
    async fn present_names(&self, closes: &[Mark]) -> (Renamed, BTreeMap<String, String>) {
        let (mut renamed, mut unknown) = (Renamed::new(), BTreeMap::new());
        for mark in closes {
            let Ok(url) = GitHubUrl::parse(&mark.url) else {
                continue;
            };
            match self.work.present(&url).await {
                Ok(Some(present)) => renamed.push((mark.url.clone(), present)),
                Ok(None) => {}
                Err(failure) => {
                    unknown.insert(mark.name.clone(), one_line(&failure));
                }
            }
        }
        (renamed, unknown)
    }

    /// Moves the marks of closed registrations of `selected` here from the
    /// other files, because this server closed them too. Those of open ones
    /// stay, so that no side closes a registration of another one.
    fn take_over<T: Terminal>(
        &mut self,
        selected: &[GitHubUrl],
        local: &[Local],
        terminal: &Rc<RefCell<T>>,
    ) -> io::Result<Result<(), String>> {
        if selected.is_empty() {
            return Ok(Ok(()));
        }
        let others = match self.sides.others(&self.marks) {
            Ok(others) => others,
            Err(failure) => return Ok(Err(failure)),
        };
        let moves = |mark: &Mark| {
            // One with a registration was closed only in part.
            let is_closed = mark.closed && !local.iter().any(|local| local.name == mark.name);
            let is_url = |url: &GitHubUrl| is_same(url.as_str(), &mark.url);
            is_closed && selected.iter().any(is_url)
        };
        for other in others {
            let marks = match other.read() {
                Ok(marks) => marks,
                Err(failure) => {
                    let failure = one_line(&failure);
                    let line = format!("The marks of closed registrations stay there: {failure}");
                    self.tell_once("*", &failure, &line, terminal)?;
                    continue;
                }
            };
            if let Err(failure) = move_marks(marks, &other, &self.marks, moves) {
                return Ok(Err(failure));
            }
        }
        Ok(Ok(()))
    }

    /// Closes and opens the registrations of `plan`.
    async fn change<T: Terminal>(
        &mut self,
        selection: &Selection,
        plan: Plan,
        pace: Pace,
        terminal: &Rc<RefCell<T>>,
    ) -> io::Result<()> {
        self.tell_blocked(&plan, terminal)?;
        let mut kept = plan.kept;
        let closes = self.confirmed(selection, plan.closes).await;
        for mark in closes {
            if !self.may_close(&mark) {
                continue;
            }
            self.close(&mark, &mut kept, pace, terminal).await?;
        }
        for addition in &plan.adds {
            if !*self.is_on.borrow() || !self.work.is_there() {
                break;
            }
            self.add(addition, &mut kept, pace, terminal).await?;
            tokio::time::sleep(pace.between).await;
        }
        Ok(())
    }

    /// Tells which registrations keep a repository from getting one.
    fn tell_blocked<T: Terminal>(
        &mut self,
        plan: &Plan,
        terminal: &Rc<RefCell<T>>,
    ) -> io::Result<()> {
        let app = self.chooser.app();
        for name in &plan.taken {
            let line =
                format!("A repository of {app} gets no registration: the name {name} is taken.");
            self.tell_once(name, "name_taken", &line, terminal)?;
        }
        for name in &plan.unread {
            let line = format!(
                "No registration is added for {app} while the registration {name} \
                 cannot be read."
            );
            self.tell_once(name, "unread", &line, terminal)?;
        }
        Ok(())
    }

    /// The registrations of `closes` whose repository a second read does
    /// not hold either. A read that fails closes none, and so does one with
    /// a repository that `first` has not: it can be one of them under a new
    /// name.
    async fn confirmed(&self, first: &Selection, closes: Vec<Mark>) -> Vec<Mark> {
        if closes.is_empty() {
            return closes;
        }
        let Ok(Some(again)) = self.work.read().await else {
            return Vec::new();
        };
        let is_known = |url: &GitHubUrl| {
            let mut known = first.repositories.iter();
            known.any(|one| is_same(one.as_str(), url.as_str()))
        };
        if again.repositories.iter().all(is_known) {
            closes
        } else {
            Vec::new()
        }
    }

    /// What the registrations of this machine tell about themselves.
    fn local(&self) -> Result<Vec<Local>, String> {
        let names = self.store.names().map_err(|error| error.to_string())?;
        Ok(names.into_iter().map(|name| self.local_of(name)).collect())
    }

    fn local_of(&self, name: String) -> Local {
        let dir = self.store.dir(&name);
        let known = if matches!(gitea_registration::is_in(&dir), Ok(true)) {
            // Its address is on another server, so no repository of the App
            // has it.
            let registration = gitea_registration::load(&dir).ok();
            registration.map(|it| (it.url(), it.id.unsigned_abs()))
        } else {
            let settings = RegistrationDir::new(dir).load_settings().ok();
            settings.and_then(|it| Some((it.github_url?, it.agent_id)))
        };
        Local { name, known }
    }

    /// Starts `start` and waits for its end. While another operation runs
    /// it is tried again.
    async fn ended(
        &self,
        pace: Pace,
        start: impl Fn() -> Result<oneshot::Receiver<Outcome>, OperationError>,
    ) -> Ended {
        for _ in 0..pace.tries {
            match start() {
                Ok(ended) => return ended.await.map_or(Ended::Untold, Ended::With),
                Err(OperationError::Busy) => tokio::time::sleep(pace.between).await,
                Err(_) => break,
            }
        }
        Ended::NotStarted
    }

    async fn add<T: Terminal>(
        &mut self,
        addition: &Addition,
        kept: &mut Vec<Mark>,
        pace: Pace,
        terminal: &Rc<RefCell<T>>,
    ) -> io::Result<()> {
        let name = addition.name.as_str();
        // What came under this name since the read of the names must stay.
        if self.store.dir(name).exists() {
            return Ok(());
        }
        let token = match self.work.token(&addition.url).await {
            Ok(token) => token,
            Err(failure) => return self.not_added(name, "no_token", &failure, terminal),
        };
        kept.push(Mark {
            name: name.to_owned(),
            url: addition.url.as_str().to_owned(),
            agent_id: OPENING,
            closed: false,
        });
        let is_opening = |mark: &Mark| mark.name == name && mark.agent_id == OPENING;
        if let Err(failure) = self.marks.write(kept) {
            kept.retain(|mark| !is_opening(mark));
            return self.not_added(name, "no_mark", &failure, terminal);
        }
        let start = || self.work.add(addition, token.clone());
        let outcome = match self.ended(pace, start).await {
            Ended::With(outcome) => outcome,
            // The next look finds how it ended.
            Ended::Untold => return Ok(()),
            Ended::NotStarted => {
                kept.retain(|mark| !is_opening(mark));
                return self.write_marks(name, kept, terminal);
            }
        };
        if outcome.state == State::Failed {
            kept.retain(|mark| !is_opening(mark));
            self.write_marks(name, kept, terminal)?;
            let code = outcome.code.unwrap_or("internal");
            let failure = outcome.failure.unwrap_or_default();
            return self.not_added(name, code, &failure, terminal);
        }
        let Some((url, agent_id)) = self.local_of(name.to_owned()).known else {
            return Ok(());
        };
        kept.retain(|mark| mark.name != name);
        kept.push(Mark {
            name: name.to_owned(),
            url,
            agent_id,
            closed: false,
        });
        if let Err(failure) = self.marks.write(kept) {
            let app = self.chooser.app();
            let failure = one_line(&failure);
            let line = format!(
                "The registration {name} for {app} was added, but the file that tells which \
                 registrations this server opened was not written: {failure}"
            );
            return self.tell_once(name, "half_mark", &line, terminal);
        }
        self.told
            .retain(|told| !told.starts_with(&[name, "\n"].concat()));
        let gives = self.chooser.gives();
        let line = format!("The registration {name} was added, because {gives}.");
        terminal.borrow_mut().log(LogLevel::Info, &line)
    }

    fn not_added<T: Terminal>(
        &mut self,
        name: &str,
        code: &str,
        failure: &str,
        terminal: &Rc<RefCell<T>>,
    ) -> io::Result<()> {
        let failure = one_line(failure);
        let app = self.chooser.app();
        let line = format!("The registration {name} for {app} was not added: {failure}");
        self.tell_once(name, code, &line, terminal)
    }

    /// Whether the registration of `mark` may be closed now. It is looked at
    /// again right before each close, since the admin can put another one in
    /// its place or turn the setting off meanwhile. What a removed account
    /// left closes also while the setting is off.
    fn may_close(&self, mark: &Mark) -> bool {
        let is_on = self.chooser == Chooser::Removed || *self.is_on.borrow();
        let local = self.local_of(mark.name.clone());
        let is_read = local.known.is_some();
        is_on && self.work.is_there() && is_read && standing(mark, &[local]).is_some()
    }

    /// Starts the close of `mark`. Another operation that was waited for can
    /// have changed what may be closed.
    fn start_close(&self, mark: &Mark) -> Result<oneshot::Receiver<Outcome>, OperationError> {
        if self.may_close(mark) {
            self.work.close(&mark.name)
        } else {
            Err(OperationError::Unknown)
        }
    }

    async fn close<T: Terminal>(
        &mut self,
        mark: &Mark,
        kept: &mut Vec<Mark>,
        pace: Pace,
        terminal: &Rc<RefCell<T>>,
    ) -> io::Result<()> {
        let name = &mark.name;
        let before = kept.clone();
        kept.retain(|kept| kept != mark);
        kept.push(Mark {
            closed: true,
            ..mark.clone()
        });
        if let Err(failure) = self.marks.write(kept) {
            *kept = before;
            return self.not_closed(name, &failure, terminal);
        }
        let failure = match self.ended(pace, || self.start_close(mark)).await {
            Ended::Untold => return Ok(()),
            Ended::NotStarted => {
                *kept = before;
                return self.write_marks(name, kept, terminal);
            }
            Ended::With(outcome) => {
                (outcome.state == State::Failed).then(|| outcome.failure.unwrap_or_default())
            }
        };
        if let Some(failure) = failure {
            *kept = before;
            self.write_marks(name, kept, terminal)?;
            return self.not_closed(name, &failure, terminal);
        }
        // Files that are not of the registration keep its directory.
        if self.store.dir(name).exists() {
            let line = format!(
                "The registration {name} was closed, but its directory holds other files and \
                 stays."
            );
            self.tell_once(name, "directory_stays", &line, terminal)?;
            kept.pop();
            self.write_marks(name, kept, terminal)?;
        }
        let gives = self.chooser.gives();
        let line = format!(
            "The registration {name} was closed, because {gives} no more. GitHub still lists it \
             as offline."
        );
        terminal.borrow_mut().log(LogLevel::Info, &line)
    }

    fn not_closed<T: Terminal>(
        &mut self,
        name: &str,
        failure: &str,
        terminal: &Rc<RefCell<T>>,
    ) -> io::Result<()> {
        let failure = one_line(failure);
        let line = format!("The registration {name} was not closed: {failure}");
        self.tell_once(name, "not_closed", &line, terminal)
    }

    /// Writes the marks after the one of `name` changed.
    fn write_marks<T: Terminal>(
        &mut self,
        name: &str,
        kept: &[Mark],
        terminal: &Rc<RefCell<T>>,
    ) -> io::Result<()> {
        let Err(failure) = self.marks.write(kept) else {
            return Ok(());
        };
        let line = format!("The mark of the registration {name} stays: {failure}");
        self.tell_once(name, "mark_stays", &line, terminal)
    }

    /// Writes `line` unless the log has this failure of `name` already.
    fn tell_once<T: Terminal>(
        &mut self,
        name: &str,
        cause: &str,
        line: &str,
        terminal: &Rc<RefCell<T>>,
    ) -> io::Result<()> {
        if self.told.len() >= TOLD_LIMIT {
            self.told.clear();
        }
        if !self.told.insert([name, "\n", cause].concat()) {
            return Ok(());
        }
        terminal.borrow_mut().log(LogLevel::Warn, line)
    }
}

/// Gives the work of each account.
pub(crate) trait Works {
    type Work: Work;

    /// The work of `account`, or of what is left of the removed ones.
    fn of(&self, account: Option<&Account>) -> Self::Work;

    /// Whether the Apps of this server choose nothing now.
    fn is_resting(&self) -> bool;
}

/// The accounts at GitHub and the operations of a serving process.
pub struct LiveWorks {
    pub source: Rc<Distributor>,
    pub manager: Rc<Manager>,
}

impl Works for LiveWorks {
    type Work = Live;

    fn of(&self, account: Option<&Account>) -> Live {
        Live {
            source: Rc::clone(&self.source),
            manager: Rc::clone(&self.manager),
            account: account.cloned(),
        }
    }

    /// The Apps of the center choose the repositories of a member.
    fn is_resting(&self) -> bool {
        self.manager.attached().membership.is_taken()
    }
}

/// When an account is read next, and what the log has of it.
struct Turn {
    due: Instant,
    soon_left: u32,
    told: BTreeSet<String>,
}

impl Turn {
    fn now(pace: Pace) -> Self {
        Self {
            due: Instant::now(),
            soon_left: pace.soon_looks,
            told: BTreeSet::new(),
        }
    }

    fn is_due(&self) -> bool {
        self.due <= Instant::now()
    }

    /// Sets the next look after one that ended with `read`. They come soon
    /// after each other while the owner is about to choose the repositories.
    fn after(&mut self, read: Option<&LastRead>, pace: Pace) {
        let is_soon = read.is_none_or(|read| read.repositories.is_none()) && self.soon_left > 0;
        self.soon_left -= u32::from(is_soon);
        self.due = Instant::now() + if is_soon { pace.soon } else { pace.interval };
    }
}

/// Keeps the registrations in step with the repositories of every account.
/// One account after the other has its turn, because the process carries out
/// one operation at a time.
pub(crate) struct AccountSyncs<W> {
    pub works: W,
    pub sides: Rc<Sides>,
    pub store: Registrations,
    pub machine: String,
    /// The setting `github_app_sync`.
    pub is_on: watch::Receiver<bool>,
    pub seen: SeenAccounts,
    /// Gets a word when a look is wanted at once and when an account was
    /// removed.
    pub asked: Rc<Notify>,
    pub clock: fn() -> SystemTime,
}

/// The turns of a running [`AccountSyncs`].
struct Turns {
    accounts: BTreeMap<String, Turn>,
    removed: Turn,
    /// Why the accounts were not read the last time.
    failure: Option<String>,
}

impl Turns {
    fn new(pace: Pace) -> Self {
        Self {
            accounts: BTreeMap::new(),
            removed: Turn::now(pace),
            failure: None,
        }
    }

    fn all_now(&mut self, pace: Pace) {
        for turn in self.accounts.values_mut() {
            turn.due = Instant::now();
            turn.soon_left = pace.soon_looks;
        }
    }

    /// Writes why the accounts were not read, unless it is the cause that
    /// the log has.
    fn tell<T: Terminal>(&mut self, failure: &str, terminal: &Rc<RefCell<T>>) -> io::Result<()> {
        let failure = one_line(failure);
        if self.failure.as_ref() == Some(&failure) {
            return Ok(());
        }
        let line = format!("The GitHub accounts of this server were not read: {failure}");
        self.failure = Some(failure);
        terminal.borrow_mut().log(LogLevel::Warn, &line)
    }

    /// Keeps the turns of `accounts` only. A new one is due at once, after
    /// the marks that it takes over from a removed one.
    fn keep(&mut self, accounts: &[Account], pace: Pace) {
        let is_one = |id: &String| accounts.iter().any(|account| account.id == *id);
        self.accounts.retain(|id, _| is_one(id));
        for account in accounts {
            if !self.accounts.contains_key(&account.id) {
                self.accounts.insert(account.id.clone(), Turn::now(pace));
                self.removed.due = Instant::now();
            }
        }
    }
}

impl<W: Works> AccountSyncs<W> {
    /// Looks at each account now and then as `pace` tells while the setting
    /// is on, and at once when it is turned on or a look is asked for. A
    /// removed account loses its registrations also while it is off.
    ///
    /// # Errors
    ///
    /// Fails when a line cannot be written to `terminal`.
    pub async fn follow<T: Terminal>(
        mut self,
        pace: Pace,
        terminal: &Rc<RefCell<T>>,
    ) -> io::Result<()> {
        tokio::time::sleep(pace.first).await;
        let mut turns = Turns::new(pace);
        loop {
            // A look answers every request that came before it.
            tokio::select! {
                biased;
                () = self.asked.notified() => turns.all_now(pace),
                () = std::future::ready(()) => {}
            }
            let is_on = *self.is_on.borrow_and_update();
            if self.turn(&mut turns, is_on, pace, terminal).await? {
                continue;
            }
            tokio::select! {
                () = tokio::time::sleep(pace.soon), if is_on => {}
                () = turned_on(&mut self.is_on) => turns.all_now(pace),
                () = self.asked.notified() => turns.all_now(pace),
            }
        }
    }

    /// Ends the removals and looks at one account that is due. Returns
    /// whether there was one.
    async fn turn<T: Terminal>(
        &self,
        turns: &mut Turns,
        is_on: bool,
        pace: Pace,
        terminal: &Rc<RefCell<T>>,
    ) -> io::Result<bool> {
        let accounts = match self.settled(turns, pace) {
            Ok(accounts) => accounts,
            Err(failure) => return turns.tell(&failure, terminal).map(|()| false),
        };
        turns.failure = None;
        if turns.removed.is_due() {
            self.close_removed(&accounts, &mut turns.removed, pace, terminal)
                .await?;
        }
        if !is_on || self.works.is_resting() {
            self.seen.borrow_mut().clear();
            return Ok(false);
        }
        let due = |account: &&Account| turns.accounts[&account.id].is_due();
        let Some(account) = accounts.iter().find(due) else {
            return Ok(false);
        };
        let Some(turn) = turns.accounts.get_mut(&account.id) else {
            return Ok(false);
        };
        let chooser = match account.store.app() {
            Ok(Some(app)) if accounts.len() > 1 => Chooser::Account(app.owner),
            _ => Chooser::Own,
        };
        self.look_at(account, chooser, turn, pace, terminal).await?;
        Ok(true)
    }

    /// The turn of `account`.
    async fn look_at<T: Terminal>(
        &self,
        account: &Account,
        chooser: Chooser,
        turn: &mut Turn,
        pace: Pace,
        terminal: &Rc<RefCell<T>>,
    ) -> io::Result<()> {
        let marks = Marks::new(account.marks.clone());
        let work = self.works.of(Some(account));
        let read = self
            .look(work, chooser, marks, turn, pace, terminal)
            .await?;
        turn.after(read.as_ref(), pace);
        if let Some(read) = read {
            self.seen.borrow_mut().insert(account.id.clone(), read);
        }
        Ok(())
    }

    /// Ends the removals and returns the accounts that are left.
    fn settled(&self, turns: &mut Turns, pace: Pace) -> Result<Vec<Account>, String> {
        if self
            .sides
            .apps
            .settle()
            .map_err(|error| error.to_string())?
        {
            turns.removed.due = Instant::now();
        }
        let accounts = self.sides.apps.accounts();
        let accounts = accounts.map_err(|error| error.to_string())?;
        turns.keep(&accounts, pace);
        let is_one = |id: &String| accounts.iter().any(|account| account.id == *id);
        self.seen.borrow_mut().retain(|id, _| is_one(id));
        Ok(accounts)
    }

    /// One look with `work` at the registrations of `marks`.
    async fn look<T: Terminal>(
        &self,
        work: W::Work,
        chooser: Chooser,
        marks: Marks,
        turn: &mut Turn,
        pace: Pace,
        terminal: &Rc<RefCell<T>>,
    ) -> io::Result<Option<LastRead>> {
        let mut sync = AppSync {
            work,
            chooser,
            store: self.store.clone(),
            marks,
            sides: Rc::clone(&self.sides),
            machine: self.machine.clone(),
            is_on: self.is_on.clone(),
            seen: Seen::default(),
            asked: Rc::default(),
            clock: self.clock,
            told: std::mem::take(&mut turn.told),
        };
        let read = sync.look(pace, terminal).await;
        turn.told = sync.told;
        read
    }

    /// Closes what was opened for the removed accounts. An account that is
    /// connected again takes its marks back before that. While the owner of
    /// an App cannot be read, it may be the one of any mark, so none is used.
    async fn close_removed<T: Terminal>(
        &self,
        accounts: &[Account],
        turn: &mut Turn,
        pace: Pace,
        terminal: &Rc<RefCell<T>>,
    ) -> io::Result<()> {
        turn.due = Instant::now() + pace.interval;
        let removed = match self.taken_back(accounts) {
            Ok(removed) => removed,
            Err(failure) => {
                let failure = one_line(&failure);
                if !turn.told.insert(failure.clone()) {
                    return Ok(());
                }
                let line = format!(
                    "The registrations of a removed GitHub account were not closed: {failure}"
                );
                return terminal.borrow_mut().log(LogLevel::Warn, &line);
            }
        };
        for marks in removed {
            let work = self.works.of(None);
            self.look(work, Chooser::Removed, marks, turn, pace, terminal)
                .await?;
        }
        Ok(())
    }

    /// Moves the marks of each account out of those of the removed ones, and
    /// returns what is left of these.
    fn taken_back(&self, accounts: &[Account]) -> Result<Vec<Marks>, String> {
        let removed = self.sides.apps.removed();
        let removed = removed.map_err(|error| error.to_string())?;
        let removed: Vec<Marks> = removed.into_iter().map(Marks::new).collect();
        if removed.is_empty() {
            return Ok(removed);
        }
        for account in accounts {
            let app = account.store.app().map_err(|error| error.to_string())?;
            let Some(app) = app else { continue };
            let own = Marks::new(account.marks.clone());
            for marks in &removed {
                move_marks(marks.read()?, marks, &own, |mark| is_of(mark, &app.owner))?;
            }
        }
        Ok(removed)
    }
}

/// Whether `mark` is about a repository of `owner`.
fn is_of(mark: &Mark, owner: &str) -> bool {
    let url = GitHubUrl::parse(&mark.url).ok();
    url.is_some_and(|url| match url.scope() {
        Scope::Repository { owner: of, .. } => of.eq_ignore_ascii_case(owner),
        _ => false,
    })
}

/// Moves those of `marks`, which are the ones of `from`, that `moves` picks
/// to `own`. A stop between the two writes leaves them in both, and the next
/// call ends it.
fn move_marks(
    marks: Vec<Mark>,
    from: &Marks,
    own: &Marks,
    moves: impl Fn(&Mark) -> bool,
) -> Result<(), String> {
    let (picked, rest): (Vec<Mark>, Vec<Mark>) = marks.into_iter().partition(moves);
    if picked.is_empty() {
        return Ok(());
    }
    let mut kept = own.read()?;
    for mark in picked {
        let is_it = |known: &Mark| known.name == mark.name && is_same(&known.url, &mark.url);
        if !kept.iter().any(is_it) {
            kept.push(mark);
        }
    }
    own.write(&kept)?;
    from.write(&rest)
}

#[cfg(test)]
#[path = "app_sync_tests.rs"]
pub(crate) mod tests;
