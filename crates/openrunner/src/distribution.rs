//! The repositories of the GitHub App for this server and for the members of
//! it. The key of the App stays here: a member gets the names of the
//! repositories that its rule allows, and a registration token for each one
//! that it adds.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use openrunner_protocol::github::{GitHubUrl, Scope, Secret};
use openrunner_protocol::github_app::Repository;
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, watch};
use tokio::time::Instant;

use crate::app_sync::{Listing, Source};
use crate::configure::Host;

/// The call of a member for its repositories.
pub const REPOSITORIES: &str = "repositories";

/// The call of a member for a registration token.
pub const TOKEN: &str = "registration_token";

/// The call that tells a member to read its repositories at once.
pub const LOOK: &str = "look";

/// Members that ask within this time get the same list, so that their number
/// does not multiply the requests to GitHub.
pub const RECENT: Duration = Duration::from_secs(10);

/// How long a list serves for registration tokens, which many additions ask
/// for in a row. The installation token in it is good for an hour, and
/// GitHub gives none for a repository that the App may see no more.
const LISTING_LIFE: Duration = Duration::from_mins(50);

/// How long a registration token is given out. GitHub takes it for an hour,
/// also for more than one registration.
const TOKEN_LIFE: Duration = Duration::from_mins(50);

/// The longest name of an account in a rule.
const ACCOUNT_LIMIT: usize = 100;

/// The repositories that a member may have.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Rule {
    #[default]
    All,
    Private {},
    /// Those of one account or organization.
    Account {
        account: String,
    },
}

impl Rule {
    /// Whether the rule can be kept.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        let Self::Account { account } = self else {
            return true;
        };
        let allowed = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_');
        !account.is_empty() && account.len() <= ACCOUNT_LIMIT && account.bytes().all(allowed)
    }

    #[must_use]
    pub fn allows(&self, repository: &Repository) -> bool {
        match self {
            Self::All => true,
            Self::Private {} => repository.is_private,
            Self::Account { account } => match repository.url.scope() {
                Scope::Repository { owner, .. } => owner.eq_ignore_ascii_case(account),
                _ => false,
            },
        }
    }
}

/// What a member learns about its repositories.
#[derive(Debug, Serialize, Deserialize)]
pub struct Share {
    /// Whether the center has an App.
    pub has_app: bool,
    /// Whether the owner has installed the App.
    pub is_installed: bool,
    pub repositories: Vec<String>,
    /// The `OpenRunner` label of the registrations; none for a member of
    /// another kind than the center.
    pub label: Option<String>,
}

/// The last read that did not fail.
struct Recent {
    at: Instant,
    listing: Option<Rc<Listing>>,
}

/// Reads the repositories of the App for everyone who asks.
pub struct Distributor {
    source: Source,
    host: Rc<RefCell<Host>>,
    /// The setting `github_app_sync`.
    is_on: watch::Receiver<bool>,
    /// Held while GitHub is asked, so that requests at once lead to one read.
    recent: Mutex<Option<Recent>>,
    tokens: RefCell<HashMap<String, (Instant, Secret)>>,
    /// Counts the changes that the members have to hear of.
    changes: watch::Sender<u64>,
}

impl Distributor {
    #[must_use]
    pub fn new(source: Source, host: Rc<RefCell<Host>>, is_on: watch::Receiver<bool>) -> Self {
        Self {
            source,
            host,
            is_on,
            recent: Mutex::default(),
            tokens: RefCell::default(),
            changes: watch::Sender::default(),
        }
    }

    /// Changes when the members have to read their repositories again.
    #[must_use]
    pub fn changes(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }

    /// Lets the members read their repositories again.
    pub fn tell(&self) {
        self.changes.send_modify(|count| *count += 1);
    }

    /// The repositories as GitHub tells them now; none without an App.
    ///
    /// # Errors
    ///
    /// Fails as [`Source::read`] does.
    pub async fn read_now(&self) -> Result<Option<Rc<Listing>>, String> {
        let mut recent = self.recent.lock().await;
        self.read(&mut recent).await
    }

    /// As [`Self::read_now`], or the last list when it is not older than
    /// `age`.
    async fn read_within(&self, age: Duration) -> Result<Option<Rc<Listing>>, String> {
        let mut recent = self.recent.lock().await;
        match &*recent {
            Some(last) if last.at.elapsed() < age => Ok(last.listing.clone()),
            _ => self.read(&mut recent).await,
        }
    }

    async fn read(&self, recent: &mut Option<Recent>) -> Result<Option<Rc<Listing>>, String> {
        let listing = self.source.read().await?.map(Rc::new);
        let names = |listing: &Option<Rc<Listing>>| {
            let listing = listing.as_ref();
            listing.map(|listing| listing.repositories.clone())
        };
        let before = recent.replace(Recent {
            at: Instant::now(),
            listing: listing.clone(),
        });
        if before.is_none_or(|before| names(&before.listing) != names(&listing)) {
            self.tell();
        }
        Ok(listing)
    }

    /// A registration token for `url`.
    ///
    /// # Errors
    ///
    /// Fails when the server has no App, the App is not installed or GitHub
    /// gives no token.
    pub async fn token(&self, url: &GitHubUrl) -> Result<Secret, String> {
        let known = self.known(url.as_str());
        if let Some(token) = known {
            return Ok(token);
        }
        let listing = self.read_within(LISTING_LIFE).await?;
        let listing = listing.ok_or("the server has no GitHub App")?;
        let token = self.source.token(&listing, url).await?;
        let mut tokens = self.tokens.borrow_mut();
        tokens.retain(|_, (at, _)| at.elapsed() < TOKEN_LIFE);
        tokens.insert(url.as_str().to_owned(), (Instant::now(), token.clone()));
        Ok(token)
    }

    fn known(&self, url: &str) -> Option<Secret> {
        let tokens = self.tokens.borrow();
        let (at, token) = tokens.get(url)?;
        (at.elapsed() < TOKEN_LIFE).then(|| token.clone())
    }

    /// What a member of the system `os` and `architecture` with `rule` gets.
    ///
    /// # Errors
    ///
    /// Fails while the owner has turned the sync off and when the
    /// repositories cannot be read. The member changes nothing then.
    pub async fn share(&self, rule: &Rule, os: &str, architecture: &str) -> Result<Share, String> {
        self.check_on()?;
        let listing = self.read_within(RECENT).await?;
        let allowed = listing.iter().flat_map(|listing| &listing.repositories);
        let host = self.host.borrow();
        let is_same_kind = host.os == os && host.architecture == architecture;
        Ok(Share {
            has_app: listing.is_some(),
            is_installed: listing.as_ref().is_some_and(|it| it.token.is_some()),
            repositories: allowed
                .filter(|repository| rule.allows(repository))
                .map(|repository| repository.url.as_str().to_owned())
                .collect(),
            label: is_same_kind.then(|| host.label.clone()),
        })
    }

    /// A registration token for the repository `url` of a member with `rule`.
    ///
    /// # Errors
    ///
    /// Fails when the App may not see the repository or the rule does not
    /// allow it, and as [`Self::token`] does.
    pub async fn token_for(&self, rule: &Rule, url: &str) -> Result<Secret, String> {
        self.check_on()?;
        let listing = self.read_within(LISTING_LIFE).await?;
        let mut repositories = listing.iter().flat_map(|listing| &listing.repositories);
        let repository = repositories.find(|one| one.url.as_str() == url && rule.allows(one));
        let repository = repository.ok_or("this server may not have the repository")?;
        self.token(&repository.url).await
    }

    fn check_on(&self) -> Result<(), String> {
        if *self.is_on.borrow() {
            Ok(())
        } else {
            Err("github_app_sync is off at the center".to_owned())
        }
    }
}

#[cfg(test)]
#[path = "distribution_tests.rs"]
pub(crate) mod tests;
