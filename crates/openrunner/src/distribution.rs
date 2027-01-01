//! The repositories of the GitHub Apps for this server and for the members of
//! it. The keys of the Apps stay here: a member gets the names of the
//! repositories that its rule allows, and a registration token for each one
//! that it adds.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::time::Duration;

use futures_util::future::join_all;
use openrunner_protocol::github::{GitHubUrl, Scope, Secret};
use openrunner_protocol::github_app::Repository;
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, watch};
use tokio::time::Instant;

use crate::app_sync::{Listing, Source};
use crate::configure::Host;
use crate::github_app::{Account, Apps};

/// The call of a member for its repositories.
pub const REPOSITORIES: &str = "repositories";

/// The call of a member for a registration token.
pub const TOKEN: &str = "registration_token";

/// The call of a member for the present name of a repository.
pub const PRESENT: &str = "present_repository";

/// The call that tells a member to read its repositories at once.
pub const LOOK: &str = "look";

/// Members that ask within this time get the same list, so that their number
/// does not multiply the requests to GitHub.
pub const RECENT: Duration = Duration::from_secs(10);

/// How long a list serves for registration tokens, which many additions ask
/// for in a row. The installation token in it is good for an hour, and
/// GitHub gives none for a repository that the App may see no more.
const LISTING_LIFE: Duration = Duration::from_mins(50);

/// The most registrations that a member of an older version can keep, which
/// does not tell it.
pub const MEMBER_LIMIT: usize = 1000;

/// How long a registration token is given out. GitHub takes it for an hour,
/// also for more than one registration.
const TOKEN_LIFE: Duration = Duration::from_mins(50);

/// How long the new name of a repository is kept. A registration with the old
/// one needs it at every look.
const NAME_LIFE: Duration = Duration::from_hours(1);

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
    /// Whether the center has an App, or had one that was removed: a list
    /// without repositories closes the registrations of that one.
    pub has_app: bool,
    /// Whether the owner has installed the App.
    pub is_installed: bool,
    pub repositories: Vec<String>,
    /// The `OpenRunner` label of the registrations; none for a member of
    /// another kind than the center.
    pub label: Option<String>,
}

/// The last read of an account that did not fail.
struct Recent {
    at: Instant,
    listing: Rc<Listing>,
}

/// The last reads by the id of the account.
type Recents = BTreeMap<String, Recent>;

/// Reads the repositories of the Apps for everyone who asks.
pub struct Distributor {
    source: Source,
    apps: Apps,
    host: Rc<RefCell<Host>>,
    /// The setting `github_app_sync`.
    is_on: watch::Receiver<bool>,
    /// Held while GitHub is asked, so that requests at once lead to one read.
    recent: Mutex<Recents>,
    tokens: RefCell<HashMap<String, (Instant, Secret)>>,
    /// The new address of a repository by its old one.
    renamed: RefCell<HashMap<String, (Instant, GitHubUrl)>>,
    /// Counts the changes that the members have to hear of.
    changes: watch::Sender<u64>,
}

impl Distributor {
    #[must_use]
    pub fn new(
        source: Source,
        apps: Apps,
        host: Rc<RefCell<Host>>,
        is_on: watch::Receiver<bool>,
    ) -> Self {
        Self {
            source,
            apps,
            host,
            is_on,
            recent: Mutex::default(),
            tokens: RefCell::default(),
            renamed: RefCell::default(),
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

    /// The repositories of `account` as GitHub tells them now; none when its
    /// App is gone.
    ///
    /// # Errors
    ///
    /// Fails as [`Source::read`] does.
    pub async fn read_now(&self, account: &Account) -> Result<Option<Rc<Listing>>, String> {
        let mut recents = self.recent.lock().await;
        let listing = self.source.read(&account.store).await?;
        let listing = listing.map(|listing| self.keep(&mut recents, &account.id, listing));
        Ok(listing)
    }

    /// Keeps what was read of the account `id`, and tells the members when
    /// it is another list than before.
    fn keep(&self, recents: &mut Recents, id: &str, listing: Listing) -> Rc<Listing> {
        let listing = Rc::new(listing);
        let recent = Recent {
            at: Instant::now(),
            listing: Rc::clone(&listing),
        };
        let before = recents.insert(id.to_owned(), recent);
        let is_same = |it: Recent| it.listing.repositories == listing.repositories;
        if !before.is_some_and(is_same) {
            self.tell();
        }
        listing
    }

    /// The repositories of every account, each read at most `age` ago. A
    /// list without those of one account would close registrations, so one
    /// account that cannot be read fails all.
    async fn read_all(&self, age: Duration) -> Result<Vec<Rc<Listing>>, String> {
        let mut recents = self.recent.lock().await;
        let accounts = self.apps.accounts().map_err(|error| error.to_string())?;
        recents.retain(|id, _| accounts.iter().any(|account| account.id == *id));
        let is_old = |account: &&Account| {
            let recent = recents.get(&account.id);
            recent.is_none_or(|recent| recent.at.elapsed() >= age)
        };
        let old: Vec<&Account> = accounts.iter().filter(is_old).collect();
        // A member waits only some seconds for the answer.
        let reads = join_all(old.iter().map(|account| self.source.read(&account.store))).await;
        let mut failure = None;
        for (account, read) in old.iter().zip(reads) {
            match read {
                Ok(Some(listing)) => {
                    self.keep(&mut recents, &account.id, listing);
                }
                Ok(None) => {
                    recents.remove(&account.id);
                }
                Err(error) => failure = Some(error),
            }
        }
        match failure {
            Some(failure) => Err(failure),
            None => Ok(recents.values().map(|it| Rc::clone(&it.listing)).collect()),
        }
    }

    /// A registration token for the repository `url` of `account`.
    ///
    /// # Errors
    ///
    /// Fails when the App is gone or not installed, or GitHub gives no
    /// token.
    pub async fn token(&self, account: &Account, url: &GitHubUrl) -> Result<Secret, String> {
        if let Some(token) = self.known(url.as_str()) {
            return Ok(token);
        }
        let listing = self.listing_of(account).await?;
        self.token_of(&listing, url).await
    }

    /// The repositories of `account`, read a while ago or now.
    async fn listing_of(&self, account: &Account) -> Result<Rc<Listing>, String> {
        let recent = {
            let recents = self.recent.lock().await;
            let recent = recents.get(&account.id);
            let recent = recent.filter(|recent| recent.at.elapsed() < LISTING_LIFE);
            recent.map(|recent| Rc::clone(&recent.listing))
        };
        match recent {
            Some(listing) => Ok(listing),
            None => Ok(self.read_now(account).await?.ok_or("the App is gone")?),
        }
    }

    /// The address that the repository `url` of `account` has now; none when
    /// its App may see none there.
    ///
    /// # Errors
    ///
    /// Fails when the App is gone and when GitHub does not tell.
    pub async fn present(
        &self,
        account: &Account,
        url: &GitHubUrl,
    ) -> Result<Option<GitHubUrl>, String> {
        let listing = self.listing_of(account).await?;
        self.present_in(&listing, url).await
    }

    async fn present_in(
        &self,
        listing: &Listing,
        url: &GitHubUrl,
    ) -> Result<Option<GitHubUrl>, String> {
        if let Some(present) = self.renamed_in(listing, url) {
            return Ok(Some(present));
        }
        let present = self.source.present(listing, url).await?;
        if let Some(present) = present.as_ref().filter(|present| *present != url) {
            let mut renamed = self.renamed.borrow_mut();
            renamed.retain(|_, (at, _)| at.elapsed() < NAME_LIFE);
            let kept = (Instant::now(), present.clone());
            renamed.insert(url.as_str().to_owned(), kept);
        }
        Ok(present)
    }

    /// The new address that is known already. One that `listing` has no more
    /// may be old itself.
    fn renamed_in(&self, listing: &Listing, url: &GitHubUrl) -> Option<GitHubUrl> {
        let renamed = self.renamed.borrow();
        let (at, present) = renamed.get(url.as_str())?;
        let is_listed = listing.repositories.iter().any(|one| one.url == *present);
        (is_listed && at.elapsed() < NAME_LIFE).then(|| present.clone())
    }

    async fn token_of(&self, listing: &Listing, url: &GitHubUrl) -> Result<Secret, String> {
        if let Some(token) = self.known(url.as_str()) {
            return Ok(token);
        }
        let token = self.source.token(listing, url).await?;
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

    /// What a member of the system `os` and `architecture` with `rule` gets,
    /// which can keep `limit` registrations.
    ///
    /// # Errors
    ///
    /// Fails while the owner has turned the sync off, when the repositories
    /// of an account cannot be read and when the member cannot keep them
    /// all. The member changes nothing then.
    pub async fn share(
        &self,
        rule: &Rule,
        os: &str,
        architecture: &str,
        limit: usize,
    ) -> Result<Share, String> {
        self.check_on()?;
        let listings = self.read_all(RECENT).await?;
        let has_removed = self.apps.has_removed().map_err(|error| error.to_string())?;
        let all = listings.iter().flat_map(|listing| &listing.repositories);
        let allowed = all.filter(|repository| rule.allows(repository));
        let repositories: Vec<String> = allowed.map(|it| it.url.as_str().to_owned()).collect();
        if repositories.len() > limit {
            return Err(format!(
                "this server can keep {limit} repositories and would get {}; give it a rule with \
                 fewer, or update it when a newer version is known",
                repositories.len()
            ));
        }
        let host = self.host.borrow();
        let is_same_kind = host.os == os && host.architecture == architecture;
        Ok(Share {
            has_app: has_removed || !listings.is_empty(),
            is_installed: listings.iter().any(|listing| listing.token.is_some()),
            repositories,
            label: is_same_kind.then(|| host.label.clone()),
        })
    }

    /// A registration token for the repository `url` of a member with `rule`.
    ///
    /// # Errors
    ///
    /// Fails when no App may see the repository or the rule does not allow
    /// it, when an account cannot be read and when GitHub gives no token.
    pub async fn token_for(&self, rule: &Rule, url: &str) -> Result<Secret, String> {
        self.check_on()?;
        for listing in self.read_all(LISTING_LIFE).await? {
            let mut repositories = listing.repositories.iter();
            let found = repositories.find(|one| one.url.as_str() == url && rule.allows(one));
            if let Some(repository) = found {
                return self.token_of(&listing, &repository.url).await;
            }
        }
        Err("this server may not have the repository".to_owned())
    }

    /// The address that the repository `url` has now, for a member with
    /// `rule`; none when there is none that it may have.
    ///
    /// # Errors
    ///
    /// Fails when `url` names no repository, when an account cannot be read
    /// and when GitHub does not tell.
    pub async fn present_for(&self, rule: &Rule, url: &str) -> Result<Option<GitHubUrl>, String> {
        self.check_on()?;
        let url = GitHubUrl::parse(url).ok();
        let url = url.filter(|url| matches!(url.scope(), Scope::Repository { .. }));
        let url = url.ok_or("this is no repository")?;
        let listings = self.read_all(LISTING_LIFE).await?;
        let asked = listings
            .iter()
            .map(|listing| self.present_in(listing, &url));
        let mut failure = None;
        for answer in join_all(asked).await {
            match answer {
                Ok(Some(present)) => {
                    let mut all = listings.iter().flat_map(|listing| &listing.repositories);
                    if all.any(|one| one.url == present && rule.allows(one)) {
                        return Ok(Some(present));
                    }
                }
                Ok(None) => {}
                Err(error) => failure = Some(error),
            }
        }
        failure.map_or(Ok(None), Err)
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
