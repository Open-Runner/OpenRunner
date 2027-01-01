//! The GitHub Apps of this server, one for each connected account: which
//! App it is and its private key, each in a file of the data directory that
//! only the service may read.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use openrunner_protocol::github_app::AppRegistration;
use openrunner_protocol::key::{KeyError, RunnerKey};
use serde::{Deserialize, Serialize};

use crate::app_sync::Marks;
use crate::files::{self, Access, FileError};

/// The file of the first App. Versions that know only one App read it.
const FILE: &str = "github-app.json";

/// The marks of the registrations that were opened for the first App.
const MARKS: &str = "github-app-registrations.json";

/// The directory of the other Apps. An App has a slot, which is its number
/// or [`FIRST`]: `<slot>.json` holds the App, `<slot>-registrations.json` its
/// marks, and `<slot>-removed` asks for the end of a removal. The marks of a
/// removed account are in `removed-<number>-registrations.json`.
const DIR: &str = "github-apps";

const APP_END: &str = ".json";
const MARKS_END: &str = "-registrations.json";
const REMOVAL_END: &str = "-removed";
const REMOVED_START: &str = "removed-";

/// The slot of the first App.
const FIRST: &str = "first";

/// The most accounts that a server is connected with.
pub const ACCOUNT_LIMIT: usize = 50;

/// The longest name of an App, of its owner and of its client.
const NAME_LIMIT: usize = 100;

#[derive(Debug, thiserror::Error)]
pub enum AppStoreError {
    #[error(transparent)]
    File(#[from] FileError),
    #[error("{0}: not the file of a GitHub App")]
    Broken(PathBuf),
    #[error("what GitHub answered names no GitHub App")]
    Answer,
    #[error("the key of the GitHub App is refused: {0}")]
    Key(#[from] KeyError),
    #[error("the GitHub App of this account is connected already")]
    Connected,
    #[error("the server is connected with {ACCOUNT_LIMIT} accounts already")]
    Full,
    #[error("the server is connected with no such account")]
    Unknown,
    #[error("the name of an organization holds only letters, digits and hyphens")]
    Organization,
}

/// The App that the server is connected with.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ConnectedApp {
    pub id: u64,
    pub client_id: String,
    /// The name in the addresses of the App.
    pub slug: String,
    /// The account that owns the App.
    pub owner: String,
}

impl ConnectedApp {
    /// The address where the owner chooses the repositories of the App.
    #[must_use]
    pub fn install(&self) -> String {
        format!("https://github.com/apps/{}/installations/new", self.slug)
    }
}

/// The file. It has no `Debug`, so that the key reaches no log.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stored {
    id: u64,
    client_id: String,
    slug: String,
    owner: String,
    pem: String,
}

impl Stored {
    /// The App and its key, or none when a name is not one.
    fn checked(self) -> Option<Result<(ConnectedApp, RunnerKey), KeyError>> {
        let names = [&self.client_id, &self.slug, &self.owner];
        if !names.into_iter().all(|name| is_name(name)) {
            return None;
        }
        let app = ConnectedApp {
            id: self.id,
            client_id: self.client_id,
            slug: self.slug,
            owner: self.owner,
        };
        Some(RunnerKey::from_rsa_pem(&self.pem).map(|key| (app, key)))
    }
}

/// Whether `name` can stand in an address and in a header as it is.
fn is_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= NAME_LIMIT
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
        && name != "."
        && name != ".."
}

/// Whether `name` can be the name of an organization on GitHub. It goes into
/// an address, so nothing else is let through.
#[must_use]
pub fn is_login(name: &str) -> bool {
    let is_plain = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'-';
    (1..=39).contains(&name.len()) && name.bytes().all(is_plain)
}

fn failed_at(path: &Path, source: io::Error) -> AppStoreError {
    let path = path.to_path_buf();
    FileError::Io { path, source }.into()
}

/// A connected account: where its App and the marks of the registrations
/// that were opened for it are kept.
#[derive(Clone, Debug)]
pub struct Account {
    /// The number of its App, which no other account has. An App whose file
    /// cannot be read has its slot here.
    pub id: String,
    slot: String,
    pub store: AppStore,
    pub marks: PathBuf,
}

/// The connected accounts of the server. Each call looks at the files, so
/// that an App that another process connected is found without a signal.
#[derive(Clone, Debug)]
pub struct Apps {
    data_dir: PathBuf,
}

impl Apps {
    #[must_use]
    pub fn new(data_dir: &Path) -> Self {
        Self {
            data_dir: data_dir.to_path_buf(),
        }
    }

    fn dir(&self) -> PathBuf {
        self.data_dir.join(DIR)
    }

    /// The names of the files in the directory of the other Apps.
    fn files(&self) -> Result<Vec<String>, AppStoreError> {
        let dir = self.dir();
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(failed_at(&dir, error)),
        };
        let mut names = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|error| failed_at(&dir, error))?;
            names.extend(entry.file_name().into_string());
        }
        names.sort_unstable();
        Ok(names)
    }

    fn in_slot(&self, slot: &str) -> Account {
        let dir = self.dir();
        let (path, marks) = if slot == FIRST {
            (self.data_dir.join(FILE), self.data_dir.join(MARKS))
        } else {
            (
                dir.join([slot, APP_END].concat()),
                dir.join([slot, MARKS_END].concat()),
            )
        };
        Account {
            id: slot.to_owned(),
            slot: slot.to_owned(),
            store: AppStore { path },
            marks,
        }
    }

    /// Every connected account, also one whose file cannot be used: one that
    /// was left out would look like an account without repositories.
    ///
    /// # Errors
    ///
    /// Fails when the directory of the Apps cannot be read.
    pub fn accounts(&self) -> Result<Vec<Account>, AppStoreError> {
        let files = self.files()?;
        let is_number = |slot: &&str| slot.bytes().all(|byte| byte.is_ascii_digit());
        let others = files.iter().filter_map(|name| name.strip_suffix(APP_END));
        let others = others.filter(|slot| !slot.is_empty()).filter(is_number);
        let is_leaving = |slot: &str| files.contains(&[slot, REMOVAL_END].concat());
        let mut accounts = Vec::new();
        for slot in std::iter::once(FIRST).chain(others) {
            let mut account = self.in_slot(slot);
            if is_leaving(slot) || !account.store.is_taken() {
                continue;
            }
            if let Ok(Some(app)) = account.store.app() {
                account.id = app.id.to_string();
            }
            accounts.push(account);
        }
        Ok(accounts)
    }

    /// The marks of the accounts that were removed.
    ///
    /// # Errors
    ///
    /// Fails as [`Self::accounts`] does.
    pub fn removed(&self) -> Result<Vec<PathBuf>, AppStoreError> {
        let mut files = self.files()?;
        files.retain(|name| name.starts_with(REMOVED_START) && name.ends_with(MARKS_END));
        Ok(files.iter().map(|name| self.dir().join(name)).collect())
    }

    /// Whether an account was ever removed here.
    ///
    /// # Errors
    ///
    /// Fails as [`Self::accounts`] does.
    pub fn has_removed(&self) -> Result<bool, AppStoreError> {
        let files = self.files()?;
        let is_one = |name: &String| name.starts_with(REMOVED_START) || name.ends_with(REMOVAL_END);
        Ok(files.iter().any(is_one))
    }

    /// Whether the server can keep one more App.
    ///
    /// # Errors
    ///
    /// Fails when it has as many as it may have, and when no file can be
    /// made in its data directory.
    pub fn check_room(&self) -> Result<(), AppStoreError> {
        if self.accounts()?.len() >= ACCOUNT_LIMIT {
            return Err(AppStoreError::Full);
        }
        files::can_make_files(&self.data_dir).map_err(|error| failed_at(&self.data_dir, error))
    }

    /// Whether the App of one more account can be connected: of
    /// `organization`, or of the account that its admin signs in with.
    ///
    /// # Errors
    ///
    /// Fails when `organization` is no name of one or is connected already,
    /// and as [`Self::check_room`] does.
    pub fn check_new(&self, organization: Option<&str>) -> Result<(), AppStoreError> {
        if let Some(organization) = organization {
            if !is_login(organization) {
                return Err(AppStoreError::Organization);
            }
            if self.of_owner(organization)?.is_some() {
                return Err(AppStoreError::Connected);
            }
        }
        self.check_room()
    }

    /// The connected App of the account `owner`.
    ///
    /// # Errors
    ///
    /// Fails as [`Self::accounts`] does.
    pub fn of_owner(&self, owner: &str) -> Result<Option<ConnectedApp>, AppStoreError> {
        let accounts = self.accounts()?;
        let mut apps = accounts.iter().filter_map(|it| it.store.app().ok()?);
        Ok(apps.find(|app| app.owner.eq_ignore_ascii_case(owner)))
    }

    fn make_dir(&self) -> Result<PathBuf, AppStoreError> {
        let dir = self.dir();
        files::create_dir_for_owner(&dir).map_err(|error| failed_at(&dir, error))?;
        Ok(dir)
    }

    /// Keeps `app` beside the others.
    ///
    /// # Errors
    ///
    /// Fails when the account of `app` is connected already or there is no
    /// room, and as [`AppStore::save`] does.
    pub fn save(&self, app: &AppRegistration) -> Result<ConnectedApp, AppStoreError> {
        self.check_room()?;
        if self.of_owner(&app.owner)?.is_some() {
            return Err(AppStoreError::Connected);
        }
        let first = self.in_slot(FIRST);
        // The marks of an App that leaves this slot are still there, and so
        // are those of an App whose file somebody deleted.
        let is_leaving = self.dir().join([FIRST, REMOVAL_END].concat()).exists();
        let is_free = !first.store.is_taken() && !is_leaving;
        if is_free && Marks::new(first.marks).are_of(&app.owner) {
            return first.store.save(app);
        }
        self.make_dir()?;
        self.in_slot(&app.id.to_string()).store.save(app)
    }

    /// Forgets the App of the account `id` with its key. Its marks stay where
    /// they are until [`Self::settle`], because a look may write them now.
    ///
    /// # Errors
    ///
    /// Fails when there is no such account or its files cannot be changed.
    pub fn remove(&self, id: &str) -> Result<(), AppStoreError> {
        let accounts = self.accounts()?;
        let account = accounts.iter().find(|account| account.id == id);
        let account = account.ok_or(AppStoreError::Unknown)?;
        let removal = self.make_dir()?.join([&account.slot, REMOVAL_END].concat());
        files::write_private_for_owner(&removal, b"")?;
        remove_if_there(&account.store.path)
    }

    /// Ends the removals: the marks of each account go to those of the
    /// removed ones. Nothing may write marks meanwhile. Returns whether there
    /// was one.
    ///
    /// # Errors
    ///
    /// Fails when a file cannot be changed; the next call goes on then.
    pub fn settle(&self) -> Result<bool, AppStoreError> {
        let files = self.files()?;
        let slots = files
            .iter()
            .filter_map(|name| name.strip_suffix(REMOVAL_END));
        let mut is_one = false;
        for slot in slots {
            let account = self.in_slot(slot);
            // Left when the process ended between the two steps.
            remove_if_there(&account.store.path)?;
            let to = self.free_marks();
            match fs::rename(&account.marks, &to) {
                Ok(()) => {}
                // The file also tells the servers of this center that an
                // account was removed.
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    files::write_private_for_owner(&to, b"[]")?;
                }
                Err(error) => return Err(failed_at(&account.marks, error)),
            }
            remove_if_there(&self.dir().join([slot, REMOVAL_END].concat()))?;
            is_one = true;
        }
        Ok(is_one)
    }

    fn free_marks(&self) -> PathBuf {
        let dir = self.dir();
        let path = |number: u32| dir.join(format!("{REMOVED_START}{number}{MARKS_END}"));
        let is_free = |number: &u32| path(*number).symlink_metadata().is_err();
        path((1..u32::MAX).find(is_free).unwrap_or(u32::MAX))
    }
}

fn remove_if_there(path: &Path) -> Result<(), AppStoreError> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(failed_at(path, error)),
        _ => Ok(()),
    }
}

/// Where one App is kept. Each call reads the file.
#[derive(Clone, Debug)]
pub struct AppStore {
    path: PathBuf,
}

impl AppStore {
    #[cfg(test)]
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    #[must_use]
    pub fn new(data_dir: &Path) -> Self {
        Self {
            path: data_dir.join(FILE),
        }
    }

    /// Whether the file is there, whatever it holds.
    #[must_use]
    pub fn is_taken(&self) -> bool {
        self.path.symlink_metadata().is_ok()
    }

    /// The connected App; none when the server has no App.
    ///
    /// # Errors
    ///
    /// Fails as [`Self::key`] does.
    pub fn app(&self) -> Result<Option<ConnectedApp>, AppStoreError> {
        Ok(self.key()?.map(|(app, _)| app))
    }

    /// The connected App with its key; none when the server has no App.
    ///
    /// # Errors
    ///
    /// Fails when the file cannot be read, another account can read it, or
    /// it does not hold an App with a key that signs.
    pub fn key(&self) -> Result<Option<(ConnectedApp, RunnerKey)>, AppStoreError> {
        let Some(text) = files::read_text_if_present(&self.path, Access::Private)? else {
            return Ok(None);
        };
        let broken = || AppStoreError::Broken(self.path.clone());
        let stored: Stored = serde_json::from_str(&text).map_err(|_| broken())?;
        Ok(Some(stored.checked().ok_or_else(broken)??))
    }

    /// Keeps `app` in the file.
    ///
    /// # Errors
    ///
    /// Fails when the server has a file of an App already, whatever it
    /// holds, when `app` has a name that is not one or a key that does not
    /// sign, and when the file cannot be written. Nothing is written then.
    pub fn save(&self, app: &AppRegistration) -> Result<ConnectedApp, AppStoreError> {
        if self.is_taken() {
            return Err(AppStoreError::Connected);
        }
        let stored = Stored {
            id: app.id,
            client_id: app.client_id.clone(),
            slug: app.slug.clone(),
            owner: app.owner.clone(),
            pem: app.pem.expose().to_owned(),
        };
        let text = serde_json::to_string(&stored).map_err(|_| AppStoreError::Answer)?;
        let (connected, _) = stored.checked().ok_or(AppStoreError::Answer)??;
        files::write_private_for_owner(&self.path, text.as_bytes())?;
        Ok(connected)
    }
}

#[cfg(test)]
#[path = "github_app_tests.rs"]
pub(crate) mod tests;
