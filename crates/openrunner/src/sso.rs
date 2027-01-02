//! The login of the web interface through the `OpenID` Connect provider of an
//! organization: its settings, which are in a file of their own because they
//! hold a secret, and the way of a browser to the provider and back.
//!
//! The secrets of a login are in a cookie that only this process can read and
//! write, so a stranger who starts many logins takes no memory and ends no
//! login of another one.

use std::cell::{Cell, RefCell};
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use aws_lc_rs::aead::{AES_256_GCM, Aad, NONCE_LEN, Nonce, RandomizedNonceKey};
use aws_lc_rs::constant_time::verify_slices_are_equal;
use aws_lc_rs::rand;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use openrunner_protocol::github::Secret;
use openrunner_protocol::oidc::{self, Attempt, OidcError, Origin, Provider, Registered};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;
use tokio::task::JoinError;
use tokio::time::Instant;

use crate::files::{self, FileError};
use crate::password::PasswordError;
use crate::token;

#[path = "sso_logout.rs"]
mod logout;

pub use logout::NOTICE;

const FILE: &str = "sso.json";

/// The path that the provider sends the browser back to.
pub const CALLBACK: &str = "/sso/callback";

/// How long a person may take at the provider.
pub const TICKET_LIFE: Duration = Duration::from_mins(10);

/// How long the configuration of the provider is used before it is read
/// again.
const PROVIDER_LIFE: Duration = Duration::from_hours(1);

/// The longest value of a setting, and of the code that a provider gives.
const TEXT_LIMIT: usize = 2048;
const CODE_LIMIT: usize = 8192;

/// The most entries of the list of who may sign in.
const ALLOWED_LIMIT: usize = 1000;

#[derive(Debug, thiserror::Error)]
pub enum SsoError {
    #[error("the login through a provider is not set up")]
    Off,
    /// The value of the setting with this name cannot be used.
    #[error("{0}: this value cannot be used")]
    Value(&'static str),
    #[error("the login was not started here or took too long")]
    Ticket,
    #[error("the answer of the provider does not name it (iss), although it says that it does")]
    NoIssuer,
    #[error("the person ended the login at the provider")]
    Cancelled,
    #[error("the provider answered with the error {0}")]
    Refusal(String),
    #[error("{0} is not on the list of who may sign in")]
    NotAllowed(String),
    #[error("the settings changed during the login")]
    Changed,
    #[error(transparent)]
    Provider(#[from] OidcError),
    #[error(transparent)]
    File(#[from] FileError),
    #[error(transparent)]
    Random(#[from] PasswordError),
    #[error("the secrets of the login cannot be protected")]
    Seal,
    #[error(transparent)]
    Task(#[from] JoinError),
}

/// The settings as the file holds them.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    pub issuer: String,
    pub client_id: String,
    client_secret: Option<String>,
    /// E-mail addresses and domains, in lower case. An empty list lets
    /// nobody in.
    pub allowed: Vec<String>,
}

impl Settings {
    #[must_use]
    pub fn has_secret(&self) -> bool {
        self.client_secret.is_some()
    }

    /// Whether the person with the address `email`, in lower case, may sign
    /// in: the address or all that follows its last `@` is on the list.
    #[must_use]
    pub fn allows(&self, email: &str) -> bool {
        let Some((_, domain)) = email.rsplit_once('@') else {
            return false;
        };
        self.allowed
            .iter()
            .any(|entry| entry == email || entry == domain)
    }

    /// Whether the two stand for the same client at the same provider.
    fn is_same_client(&self, next: &Self) -> bool {
        self.issuer == next.issuer && self.client_id == next.client_id
    }
}

/// Without the secret, which is in no log then.
impl fmt::Debug for Settings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Settings")
            .field("issuer", &self.issuer)
            .field("client_id", &self.client_id)
            .field("allowed", &self.allowed)
            .finish_non_exhaustive()
    }
}

/// What the admin sets.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    issuer: String,
    client_id: String,
    /// None keeps the secret, and an empty text removes it.
    client_secret: Option<String>,
    allowed: Vec<String>,
}

impl Change {
    /// The settings after this change of `old`. The secret never goes to
    /// another client or provider than the one it was given for.
    fn applied(self, old: Option<&Settings>) -> Result<Settings, SsoError> {
        let mut next = Settings {
            issuer: text(&self.issuer, "issuer")?,
            client_id: text(&self.client_id, "client_id")?,
            client_secret: None,
            allowed: allowed(&self.allowed)?,
        };
        next.client_secret = match self.client_secret {
            Some(secret) if secret.is_empty() => None,
            Some(secret) => Some(text(&secret, "client_secret")?),
            None => match old.filter(|old| old.has_secret()) {
                Some(old) if old.is_same_client(&next) => old.client_secret.clone(),
                Some(_) => return Err(SsoError::Value("client_secret")),
                None => None,
            },
        };
        Ok(next)
    }
}

/// `value` of the setting `name` without the spaces around it.
fn text(value: &str, name: &'static str) -> Result<String, SsoError> {
    let value = value.trim();
    let is_shown = !value.is_empty() && !value.chars().any(char::is_control);
    if is_shown && value.len() <= TEXT_LIMIT {
        Ok(value.to_owned())
    } else {
        Err(SsoError::Value(name))
    }
}

/// The entries of the list, each once. `@example.com` is the domain too.
fn allowed(entries: &[String]) -> Result<Vec<String>, SsoError> {
    const NAME: &str = "allowed";
    let mut list: Vec<String> = Vec::new();
    for entry in entries {
        let entry = entry.trim().to_lowercase();
        let entry = entry.strip_prefix('@').unwrap_or(&entry);
        if entry.is_empty() {
            continue;
        }
        if !is_entry(entry) {
            return Err(SsoError::Value(NAME));
        }
        if !list.iter().any(|known| known == entry) {
            list.push(entry.to_owned());
        }
    }
    if list.len() > ALLOWED_LIMIT {
        return Err(SsoError::Value(NAME));
    }
    Ok(list)
}

/// Whether `entry` is an address or a domain. A domain has a dot, so that a
/// name that somebody forgot to finish opens the door to nobody else.
fn is_entry(entry: &str) -> bool {
    let (name, domain) = match entry.split_once('@') {
        Some((name, domain)) => (Some(name), domain),
        None => (None, entry),
    };
    let is_label = |label: &str| {
        let plain = |letter: char| letter.is_alphanumeric() || letter == '-';
        !label.is_empty() && label.chars().all(plain)
    };
    let is_name = |name: &str| {
        let shown = |letter: char| !letter.is_whitespace() && !letter.is_control();
        !name.is_empty() && name.chars().all(shown)
    };
    entry.len() <= TEXT_LIMIT
        && domain.contains('.')
        && domain.split('.').all(is_label)
        && name.is_none_or(is_name)
}

/// The page that a person comes back to after a new login.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    Settings,
    Servers,
}

/// What a login is for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Purpose {
    /// Opens a session.
    SignIn,
    /// Confirms what the open session with this digest is about to do.
    Confirm { session: Vec<u8>, place: Place },
}

/// The secrets of a login on its way.
#[derive(Serialize, Deserialize)]
struct Ticket {
    state: String,
    nonce: String,
    verifier: String,
    purpose: Purpose,
    /// When it was given out, in seconds since 1970.
    since: u64,
}

impl Ticket {
    fn attempt(&self) -> Attempt {
        let since = UNIX_EPOCH + Duration::from_secs(self.since);
        Attempt {
            state: self.state.clone(),
            nonce: self.nonce.clone(),
            verifier: Secret::new(self.verifier.clone()),
            fresh_since: matches!(self.purpose, Purpose::Confirm { .. }).then_some(since),
        }
    }
}

/// A login that starts: where the browser goes, and the cookie it keeps.
#[derive(Debug)]
pub struct Begun {
    pub address: String,
    pub cookie: String,
}

/// A person whom a provider named. The same address is another person at
/// another provider.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Person {
    pub email: String,
    issuer: String,
    client_id: String,
}

impl Person {
    /// Whether the provider of `settings` named the person to that client.
    fn is_of(&self, settings: &Settings) -> bool {
        settings.issuer == self.issuer && settings.client_id == self.client_id
    }
}

/// A login that ended well.
#[derive(Debug, PartialEq, Eq)]
pub struct Done {
    pub person: Person,
    pub origin: Origin,
    pub purpose: Purpose,
}

/// Whether the provider sent the browser back with `query` after a sign-out:
/// the answer to a login has a code or an error.
#[must_use]
pub fn is_after_logout(query: &str) -> bool {
    url::form_urlencoded::parse(query.as_bytes()).all(|(name, _)| name != "code" && name != "error")
}

/// What the provider sent the browser back with.
struct Returned {
    code: Option<String>,
    error: Option<String>,
    state: String,
    issuer: Option<String>,
}

impl Returned {
    /// None for a query that no provider sends, such as one with two codes.
    fn of(query: &str) -> Option<Self> {
        let value = |name: &str| -> Option<Option<String>> {
            let mut found = url::form_urlencoded::parse(query.as_bytes())
                .filter(|(known, _)| known == name)
                .map(|(_, value)| value.into_owned());
            match (found.next(), found.next()) {
                (value, None) => Some(value.filter(|value| value.len() <= CODE_LIMIT)),
                _ => None,
            }
        };
        Some(Self {
            code: value("code")?,
            error: value("error")?,
            state: value("state")??,
            issuer: value("iss")?,
        })
    }
}

/// The settings in use, and the logins through them.
pub struct Sso {
    path: PathBuf,
    http: Client,
    /// Protects the cookies. It ends with the process, and so do the logins
    /// that are on their way.
    key: RandomizedNonceKey,
    settings: RefCell<Option<Rc<Settings>>>,
    /// Whether there is a file that cannot be used.
    is_broken: Cell<bool>,
    provider: RefCell<Option<(Provider, Instant)>>,
    keys: Arc<Mutex<logout::Known>>,
}

impl Sso {
    /// The settings in `data_dir`, for logins through `http`. What is wrong
    /// with the file comes beside it, since the password still opens the web
    /// interface then.
    ///
    /// # Errors
    ///
    /// Fails when the system gives no random bytes.
    pub fn open(data_dir: &Path, http: Client) -> Result<(Self, Option<FileError>), SsoError> {
        let mut key = [0; 32];
        rand::fill(&mut key).map_err(|_| SsoError::Seal)?;
        let path = data_dir.join(FILE);
        let (settings, failure) = match read(&path) {
            Ok(settings) => (settings, None),
            Err(error) => (None, Some(error)),
        };
        let sso = Self {
            path,
            http,
            key: RandomizedNonceKey::new(&AES_256_GCM, &key).map_err(|_| SsoError::Seal)?,
            settings: RefCell::new(settings.map(Rc::new)),
            is_broken: Cell::new(failure.is_some()),
            provider: RefCell::default(),
            keys: Arc::default(),
        };
        Ok((sso, failure))
    }

    #[must_use]
    pub fn settings(&self) -> Option<Rc<Settings>> {
        self.settings.borrow().clone()
    }

    #[must_use]
    pub fn is_broken(&self) -> bool {
        self.is_broken.get()
    }

    /// Whether the settings in use still let `person` in.
    #[must_use]
    pub fn allows(&self, person: &Person) -> bool {
        let settings = self.settings.borrow();
        settings
            .as_ref()
            .is_some_and(|settings| person.is_of(settings) && settings.allows(&person.email))
    }

    /// Puts `change` in use, once the provider answered under its address.
    ///
    /// # Errors
    ///
    /// Fails for a value that cannot be used, a provider that does not
    /// answer and a file that cannot be written; nothing changes then.
    pub async fn save(&self, change: Change) -> Result<(), SsoError> {
        let old = self.settings();
        let mut next = change.applied(old.as_deref())?;
        let provider = oidc::discover(&self.http, &next.issuer).await?;
        // The provider writes its name into each token exactly so.
        next.issuer.clone_from(&provider.issuer);
        if self.settings() != old {
            return Err(SsoError::Changed);
        }
        let text = serde_json::to_string_pretty(&next).map_err(|_| SsoError::Seal)?;
        files::write_sealed(&self.path, text.as_bytes())?;
        self.settings.replace(Some(Rc::new(next)));
        self.is_broken.set(false);
        self.provider.replace(Some((provider, Instant::now())));
        Ok(())
    }

    /// Ends the login through the provider.
    ///
    /// # Errors
    ///
    /// Fails when the file cannot be removed; nothing changes then.
    pub fn remove(&self) -> Result<(), SsoError> {
        match std::fs::remove_file(&self.path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                return Err(FileError::Io {
                    path: self.path.clone(),
                    source: error,
                }
                .into());
            }
            _ => {}
        }
        self.settings.take();
        self.provider.take();
        self.is_broken.set(false);
        Ok(())
    }

    /// Starts a login for `purpose` that comes back to the server at
    /// `origin`.
    ///
    /// # Errors
    ///
    /// Fails without settings and when the provider does not answer.
    pub async fn begin(
        &self,
        origin: &str,
        purpose: Purpose,
        now: SystemTime,
    ) -> Result<Begun, SsoError> {
        let settings = self.settings().ok_or(SsoError::Off)?;
        let provider = self.provider(&settings).await?;
        let ticket = Ticket {
            state: token::random()?,
            nonce: token::random()?,
            verifier: token::random()?,
            purpose,
            since: seconds(now),
        };
        let redirect = format!("{origin}{CALLBACK}");
        let secret = settings.client_secret.clone().map(Secret::new);
        let client = registered(&settings, secret.as_ref(), &redirect);
        Ok(Begun {
            address: provider.login(&client, &ticket.attempt()),
            cookie: self.sealed(&ticket)?,
        })
    }

    /// Ends the login that `cookie` holds with the `query` that the provider
    /// sent the browser back with.
    ///
    /// # Errors
    ///
    /// Fails when the two do not belong together, the provider names nobody,
    /// or the person is not on the list.
    pub async fn finish(
        &self,
        origin: &str,
        query: &str,
        cookie: &str,
        now: SystemTime,
    ) -> Result<Done, SsoError> {
        let settings = self.settings().ok_or(SsoError::Off)?;
        let ticket = self.opened(cookie).ok_or(SsoError::Ticket)?;
        let (provider, code) = self.answered(&ticket, query, &settings, now).await?;
        let redirect = format!("{origin}{CALLBACK}");
        let secret = settings.client_secret.clone().map(Secret::new);
        let client = registered(&settings, secret.as_ref(), &redirect);
        let login = provider
            .exchange(&self.http, &client, &ticket.attempt(), &code, now)
            .await?;
        // The admin may have changed the settings in the meantime.
        let current = self.settings().ok_or(SsoError::Off)?;
        if !current.is_same_client(&settings) {
            return Err(SsoError::Changed);
        }
        if !current.allows(&login.email) {
            return Err(SsoError::NotAllowed(login.email));
        }
        Ok(Done {
            person: Person {
                email: login.email,
                issuer: current.issuer.clone(),
                client_id: current.client_id.clone(),
            },
            origin: login.origin,
            purpose: ticket.purpose,
        })
    }

    /// The provider and the code of its answer `query` to the login of
    /// `ticket`.
    async fn answered(
        &self,
        ticket: &Ticket,
        query: &str,
        settings: &Settings,
        now: SystemTime,
    ) -> Result<(Provider, String), SsoError> {
        let returned = Returned::of(query).ok_or(SsoError::Ticket)?;
        let is_named = returned.issuer.is_some();
        let code = checked(ticket, returned, settings, now)?;
        let provider = self.provider(settings).await?;
        // An answer without the name can come from another provider, which
        // would get the code then (RFC 9207, 2.4).
        if provider.names_itself && !is_named {
            return Err(SsoError::NoIssuer);
        }
        Ok((provider, code))
    }

    async fn provider(&self, settings: &Settings) -> Result<Provider, SsoError> {
        if let Some((provider, since)) = self.provider.borrow().as_ref()
            && since.elapsed() < PROVIDER_LIFE
            && provider.issuer == settings.issuer
        {
            return Ok(provider.clone());
        }
        let provider = oidc::discover(&self.http, &settings.issuer).await?;
        if provider.issuer != settings.issuer {
            return Err(SsoError::Value("issuer"));
        }
        self.provider
            .replace(Some((provider.clone(), Instant::now())));
        Ok(provider)
    }

    fn sealed(&self, ticket: &Ticket) -> Result<String, SsoError> {
        let mut bytes = serde_json::to_vec(ticket).map_err(|_| SsoError::Seal)?;
        let nonce = self
            .key
            .seal_in_place_append_tag(Aad::empty(), &mut bytes)
            .map_err(|_| SsoError::Seal)?;
        let mut whole = nonce.as_ref().to_vec();
        whole.append(&mut bytes);
        Ok(URL_SAFE_NO_PAD.encode(whole))
    }

    fn opened(&self, cookie: &str) -> Option<Ticket> {
        let mut whole = URL_SAFE_NO_PAD.decode(cookie).ok()?;
        let (nonce, bytes) = whole.split_at_mut_checked(NONCE_LEN)?;
        let nonce = Nonce::try_assume_unique_for_key(nonce).ok()?;
        let bytes = self.key.open_in_place(nonce, Aad::empty(), bytes).ok()?;
        serde_json::from_slice(bytes).ok()
    }
}

fn registered<'a>(
    settings: &'a Settings,
    secret: Option<&'a Secret>,
    redirect: &'a str,
) -> Registered<'a> {
    Registered {
        id: &settings.client_id,
        secret,
        redirect,
    }
}

/// The code of `returned`, when it is the answer to the login of `ticket`.
fn checked(
    ticket: &Ticket,
    returned: Returned,
    settings: &Settings,
    now: SystemTime,
) -> Result<String, SsoError> {
    let is_same =
        verify_slices_are_equal(ticket.state.as_bytes(), returned.state.as_bytes()).is_ok();
    let age = seconds(now).checked_sub(ticket.since);
    let is_open = age.is_some_and(|age| age < TICKET_LIFE.as_secs());
    // A provider that names itself must be the one that was asked (RFC 9207).
    let is_known = returned
        .issuer
        .is_none_or(|issuer| issuer == settings.issuer);
    if !is_same || !is_open || !is_known {
        return Err(SsoError::Ticket);
    }
    match returned.error.as_deref() {
        Some("access_denied") => Err(SsoError::Cancelled),
        // It gets into the service log.
        Some(error) => Err(SsoError::Refusal(
            error
                .chars()
                .filter(char::is_ascii_graphic)
                .take(64)
                .collect(),
        )),
        None => returned.code.ok_or(SsoError::Ticket),
    }
}

fn seconds(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn read(path: &Path) -> Result<Option<Settings>, FileError> {
    let text = match files::read_sealed(path) {
        Ok(text) => text,
        Err(FileError::Io { source, .. }) if source.kind() == io::ErrorKind::NotFound => {
            return Ok(None);
        }
        Err(error) => return Err(error),
    };
    serde_json::from_str(&text)
        .map(Some)
        .map_err(|source| FileError::Io {
            path: path.to_path_buf(),
            source: io::Error::new(
                io::ErrorKind::InvalidData,
                format!("not the settings of the login (line {})", source.line()),
            ),
        })
}

#[cfg(test)]
#[path = "sso_tests.rs"]
pub(crate) mod tests;
