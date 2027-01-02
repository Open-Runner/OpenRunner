//! Who may use the process from outside: the one admin of the config file and
//! the people of a login provider, with each session a login opened, and an
//! MCP client with the token of the config file. A session opens no MCP, and
//! the token opens no session. A session is only in
//! memory, because a job that runs on the host can read the files of the
//! process.

use std::cell::{OnceCell, RefCell};
use std::sync::Arc;
use std::time::Duration;

use aws_lc_rs::constant_time::verify_slices_are_equal;
use openrunner_protocol::oidc::Origin;
use openrunner_protocol::oidc::logout::ProviderSession;
use tokio::sync::{Mutex, Semaphore};
use tokio::time::Instant;

use crate::config::Config;
use crate::password::{PasswordError, PasswordHash};
use crate::sso::{Person, Sso};
use crate::token::{self, TokenHash, id};

/// A session ends this long after its last use.
pub const SESSION_LIFE: Duration = Duration::from_hours(7 * 24);

/// A session of a person of a login provider ends this long after the login,
/// so that somebody who left the organization must ask the provider again.
pub const PERSON_LIFE: Duration = Duration::from_hours(12);

/// A new login at the provider confirms one change within this time.
pub const CONFIRMED_LIFE: Duration = Duration::from_mins(5);

/// One more session of the admin ends the one that was not used for the
/// longest time. The people of a provider count apart, so that they end no
/// session of the admin.
const MAX_OPEN: usize = 16;
const MAX_PEOPLE: usize = 500;

/// The answer to a wrong login waits this long.
const REFUSAL_WAIT: Duration = Duration::from_secs(1);

/// The logins that may wait for the check of their passwords. Each one
/// waits for those before it.
const MAX_LOGINS: usize = 8;

/// The login of the admin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Credentials {
    pub user: String,
    pub password: PasswordHash,
}

/// Who opened a session.
enum Opener {
    Admin,
    Person {
        person: Person,
        /// The session at the provider can end before this one.
        origin: Origin,
        since: Instant,
        /// When the person signed in again to confirm a change.
        confirmed: Option<Instant>,
    },
}

struct Session {
    /// The digest of its token; the token itself is not kept.
    id: Vec<u8>,
    used: Instant,
    opener: Opener,
}

impl Session {
    const fn is_of_admin(&self) -> bool {
        matches!(self.opener, Opener::Admin)
    }

    /// How long it stays open without another use.
    fn left(&self) -> Duration {
        match &self.opener {
            Opener::Admin => SESSION_LIFE.saturating_sub(self.used.elapsed()),
            Opener::Person { since, .. } => PERSON_LIFE.saturating_sub(since.elapsed()),
        }
    }

    fn is_confirmed(&self) -> bool {
        match &self.opener {
            Opener::Admin => false,
            Opener::Person { confirmed, .. } => {
                confirmed.is_some_and(|at| at.elapsed() < CONFIRMED_LIFE)
            }
        }
    }
}

/// That a user confirmed one change, and for a person when.
#[derive(Debug)]
pub struct Word(Option<Instant>);

/// Who uses an open session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct User {
    /// The name of the admin, or the address of a person.
    pub name: String,
    /// Whether a login provider named the user.
    pub is_person: bool,
    /// Whether a new login at the provider confirms the next change.
    pub is_confirmed: bool,
    /// How long the session stays open.
    pub left: Duration,
}

/// The access settings in use and each open session.
pub struct Access {
    url: RefCell<Option<String>>,
    credentials: RefCell<Option<Credentials>>,
    mcp_token: RefCell<Option<TokenHash>>,
    open: RefCell<Vec<Session>>,
    sso: OnceCell<Sso>,
    /// Hears that the login or the token changed.
    changed: OnceCell<Box<dyn Fn()>>,
    /// Lets one password be checked at a time, so that logins take one
    /// processor at most.
    checking: Arc<Mutex<()>>,
    /// The places of the logins whose password is checked or waits for it.
    logins: Semaphore,
}

impl Access {
    #[must_use]
    pub fn new(config: &Config) -> Self {
        Self {
            url: RefCell::new(config.web_url.clone()),
            credentials: RefCell::new(config.credentials()),
            mcp_token: RefCell::new(config.mcp_token_hash.clone()),
            open: RefCell::default(),
            sso: OnceCell::new(),
            changed: OnceCell::new(),
            checking: Arc::default(),
            logins: Semaphore::new(MAX_LOGINS),
        }
    }

    /// Lets the people of a login provider in with `sso`. Only the first call
    /// counts.
    pub fn use_sso(&self, sso: Sso) {
        self.sso.set(sso).ok();
    }

    /// Calls `hear` after each change of the login of the admin or of the
    /// token for MCP. Only the first call counts.
    pub fn on_change(&self, hear: impl Fn() + 'static) {
        self.changed.set(Box::new(hear)).ok();
    }

    /// The login provider; none in a process that has no web interface.
    #[must_use]
    pub fn sso(&self) -> Option<&Sso> {
        self.sso.get()
    }

    /// Puts the settings of `config` in use. Another login of the admin ends
    /// every session of the admin.
    pub fn update(&self, config: &Config) {
        self.url.replace(config.web_url.clone());
        let token = config.mcp_token_hash.clone();
        let old_token = self.mcp_token.replace(token.clone());
        let credentials = config.credentials();
        let is_new_login = *self.credentials.borrow() != credentials;
        if is_new_login {
            self.open
                .borrow_mut()
                .retain(|session| !session.is_of_admin());
            self.credentials.replace(credentials);
        }
        if is_new_login || old_token != token {
            self.changed.get().inspect(|hear| hear());
        }
    }

    /// Whether there is a login, without which the web interface is off.
    #[must_use]
    pub fn has_login(&self) -> bool {
        self.credentials.borrow().is_some()
    }

    /// The name of the admin.
    #[must_use]
    pub fn admin(&self) -> Option<String> {
        let credentials = self.credentials.borrow();
        credentials.as_ref().map(|known| known.user.clone())
    }

    /// Whether there is a token for MCP, which is off without one.
    #[must_use]
    pub fn has_mcp_token(&self) -> bool {
        self.mcp_token.borrow().is_some()
    }

    #[must_use]
    pub fn is_mcp_token(&self, token: &str) -> bool {
        let known = self.mcp_token.borrow();
        known.as_ref().is_some_and(|known| known.verifies(token))
    }

    /// The address the web interface has outside of this host.
    #[must_use]
    pub fn url(&self) -> Option<String> {
        self.url.borrow().clone()
    }

    /// The token of a new session; none for a wrong login, after a wait
    /// that holds no other login back.
    ///
    /// # Errors
    ///
    /// Fails when the password cannot be checked, at once when too many
    /// logins wait for that, and when the system gives no random bytes.
    pub async fn login(
        &self,
        user: &str,
        password: String,
    ) -> Result<Option<String>, PasswordError> {
        let place = self.logins.try_acquire();
        let place = place.map_err(|_| PasswordError::Busy)?;
        let known = self.credentials.borrow().clone();
        let valid = match &known {
            Some(known) => self.matches(known, user, password).await?,
            None => false,
        };
        drop(place);
        // Another login may have been set while the password was checked.
        if !valid || *self.credentials.borrow() != known {
            tokio::time::sleep(REFUSAL_WAIT).await;
            return Ok(None);
        }
        self.open_session(Opener::Admin).map(Some)
    }

    /// The token of a new session of `person`, whom the login provider named
    /// at the login `origin`.
    ///
    /// # Errors
    ///
    /// Fails when the system gives no random bytes.
    pub fn sign_in(&self, person: Person, origin: Origin) -> Result<String, PasswordError> {
        self.open_session(Opener::Person {
            person,
            origin,
            since: Instant::now(),
            confirmed: None,
        })
    }

    /// Takes a new login of `person` as the word of the one who uses the
    /// session with the digest `id`, and tells whether it is the same person.
    /// The session belongs to `origin` then, because a new login can open a
    /// new session at the provider.
    #[must_use]
    pub fn confirm(&self, id: &[u8], person: &Person, origin: Origin) -> bool {
        let mut open = self.open.borrow_mut();
        self.end_unused(&mut open);
        let opener = open.iter_mut().find(|session| session.id == id);
        match opener.map(|session| &mut session.opener) {
            Some(Opener::Person {
                person: known,
                origin: known_origin,
                confirmed,
                ..
            }) if known == person => {
                *known_origin = origin;
                *confirmed = Some(Instant::now());
                true
            }
            _ => false,
        }
    }

    /// The word of the user of the session of `token` for one change: the
    /// `password` of the admin, or the new login of a person, which this uses
    /// up. None when the user does not confirm the change.
    ///
    /// # Errors
    ///
    /// Fails when the password cannot be checked.
    pub async fn vouches(
        &self,
        token: &str,
        password: Option<String>,
    ) -> Result<Option<Word>, PasswordError> {
        match self.user(token) {
            Some(user) if user.is_person => {
                let at = self.set_confirmed(token, None);
                Ok(at.filter(|_| user.is_confirmed).map(|at| Word(Some(at))))
            }
            Some(_) => {
                let is_right = self.confirms(password.unwrap_or_default()).await?;
                Ok(is_right.then_some(Word(None)))
            }
            None => Ok(None),
        }
    }

    /// Gives back the `word` for a change that did not happen, so that the
    /// user of `token` can correct it. It is good no longer than before.
    pub fn give_back(&self, token: &str, Word(at): Word) {
        if at.is_some() {
            self.set_confirmed(token, at);
        }
    }

    /// Replaces when the person of the session of `token` confirmed a change.
    fn set_confirmed(&self, token: &str, at: Option<Instant>) -> Option<Instant> {
        let id = id(token);
        let mut open = self.open.borrow_mut();
        let session = open.iter_mut().find(|session| session.id == id)?;
        match &mut session.opener {
            Opener::Person { confirmed, .. } => std::mem::replace(confirmed, at),
            Opener::Admin => None,
        }
    }

    /// Whether `password` is the one of the admin. A wrong one waits as a
    /// wrong login does.
    ///
    /// # Errors
    ///
    /// Fails when the password cannot be checked.
    pub async fn confirms(&self, password: String) -> Result<bool, PasswordError> {
        let Some(known) = self.credentials.borrow().clone() else {
            return Ok(false);
        };
        let is_right = self.matches(&known, &known.user, password).await?;
        if !is_right {
            tokio::time::sleep(REFUSAL_WAIT).await;
        }
        Ok(is_right)
    }

    /// The password is checked for a wrong user too, so that the time of the
    /// answer does not tell which of them was wrong.
    async fn matches(
        &self,
        known: &Credentials,
        user: &str,
        password: String,
    ) -> Result<bool, PasswordError> {
        let turn = Arc::clone(&self.checking).lock_owned().await;
        let hash = known.password.clone();
        let check = tokio::task::spawn_blocking(move || {
            // The check goes on when its request is gone, and so does its
            // turn.
            let _turn = turn;
            hash.verifies(&password)
        });
        let password_matches = check.await?;
        let user_matches = verify_slices_are_equal(user.as_bytes(), known.user.as_bytes()).is_ok();
        Ok(password_matches && user_matches)
    }

    fn open_session(&self, opener: Opener) -> Result<String, PasswordError> {
        let token = token::random()?;
        let session = Session {
            id: id(&token),
            used: Instant::now(),
            opener,
        };
        let mut open = self.open.borrow_mut();
        self.end_unused(&mut open);
        let is_same = |other: &Session| other.is_of_admin() == session.is_of_admin();
        let limit = if session.is_of_admin() {
            MAX_OPEN
        } else {
            MAX_PEOPLE
        };
        if open.iter().filter(|other| is_same(other)).count() >= limit {
            open.sort_by_key(|session| session.used);
            if let Some(oldest) = open.iter().position(is_same) {
                open.remove(oldest);
            }
        }
        open.push(session);
        Ok(token)
    }

    /// The user of the open session of `token`. This use keeps a session of
    /// the admin open, and none of a person.
    #[must_use]
    pub fn user(&self, token: &str) -> Option<User> {
        let mut open = self.open.borrow_mut();
        self.end_unused(&mut open);
        let id = id(token);
        let session = open.iter_mut().find(|session| session.id == id)?;
        session.used = Instant::now();
        let name = match &session.opener {
            Opener::Admin => self.credentials.borrow().as_ref()?.user.clone(),
            Opener::Person { person, .. } => person.email.clone(),
        };
        Some(User {
            name,
            is_person: !session.is_of_admin(),
            is_confirmed: session.is_confirmed(),
            left: session.left(),
        })
    }

    /// Ends each session whose time is over, and the one of a person whom the
    /// settings let in no more.
    fn end_unused(&self, open: &mut Vec<Session>) {
        open.retain(|session| {
            let may_stay = match &session.opener {
                Opener::Admin => true,
                Opener::Person { person, .. } => {
                    self.sso.get().is_some_and(|sso| sso.allows(person))
                }
            };
            may_stay && !session.left().is_zero()
        });
    }

    /// Ends each session that came from the session `ended` at the login
    /// provider, and tells whose they were. None of the admin is one.
    pub fn end_from(&self, ended: &ProviderSession) -> Vec<String> {
        let mut people = Vec::new();
        self.open.borrow_mut().retain(|session| {
            let Opener::Person { person, origin, .. } = &session.opener else {
                return true;
            };
            let has_ended = ended.covers(&origin.session);
            if has_ended {
                people.push(person.email.clone());
            }
            !has_ended
        });
        people
    }

    /// Ends the session of `token`. When it was one of a person, this tells
    /// whose it was and where it came from.
    pub fn logout(&self, token: &str) -> Option<(Person, Origin)> {
        let id = id(token);
        let mut open = self.open.borrow_mut();
        let place = open.iter().position(|session| session.id == id)?;
        match open.remove(place).opener {
            Opener::Admin => None,
            Opener::Person { person, origin, .. } => Some((person, origin)),
        }
    }
}

#[cfg(test)]
#[path = "access_tests.rs"]
pub(crate) mod tests;
