//! `openrunner configure --server-type gitea` and `forgejo`: finds the server
//! that the address leads to, registers there and writes the file of the
//! registration.
//!
//! On Gitea a registration token makes the registration. On Forgejo it is
//! made with an access token, or the user made it on the server and gives its
//! UUID and its token.
//!
//! A server never replaces a registration, it adds another one. So a replaced
//! registration is deleted there after the new one is saved.

use std::path::{Path, PathBuf};

use openrunner_protocol::gitea::{GiteaError, Identity, NewRegistration, Registered, ServerType};
use openrunner_protocol::gitea_access::{Access, Connector};
use openrunner_protocol::gitea_admin::{Site, find_site};
use openrunner_protocol::github::Secret;
use openrunner_protocol::http::HttpError;
use reqwest::Client;

use crate::command::{CommandSettings, PromptError, Terminal};
use crate::gitea_labels::{self, LabelError, Place};
use crate::gitea_registration::{self, GiteaRegistration};
use crate::registrations::{Registrations, Staging, StoreError};

/// Told for a registration that uses `http`.
pub(crate) const UNENCRYPTED: &str = "The server is asked over http, so its tokens, the secrets of the jobs and their logs are not encrypted on the way.";

#[derive(Debug, thiserror::Error)]
pub enum ConfigureGiteaError {
    #[error(transparent)]
    Client(#[from] HttpError),
    #[error(transparent)]
    Prompt(#[from] PromptError),
    #[error(transparent)]
    Server(#[from] GiteaError),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("the server at {url} is a {found} server; pass --server-type {}", found.to_string().to_lowercase())]
    OtherServer { url: String, found: ServerType },
    /// The server decides it when the registration is made.
    #[error(
        "--ephemeral was given, but the server keeps the runner {0} for more than one job; create an ephemeral runner there"
    )]
    NotEphemeral(String),
    #[error("the label {label:?} is refused: {source}")]
    Label { label: String, source: LabelError },
    #[error("--no-default-labels needs --labels")]
    NoLabels,
    #[error(
        "the label {0:?} runs its jobs in a container, which only Linux does; pass --labels with labels such as name:host"
    )]
    NoContainers(String),
    #[error("{error}; {cleanup}")]
    Cleanup {
        error: Box<ConfigureGiteaError>,
        cleanup: StoreError,
    },
    #[error(
        "runner {name} (id {id}) is registered on {url}, but its file was not saved: {source}; delete it in the settings of the server before you configure again"
    )]
    NotSaved {
        name: String,
        id: i64,
        url: String,
        source: Box<ConfigureGiteaError>,
    },
}

/// One configure for a Gitea or Forgejo server.
pub struct ConfigureGitea<T> {
    pub command: CommandSettings<T>,
    /// The kind that the user named. The server has to be of this kind.
    pub server: ServerType,
    pub client: Client,
    pub connector: Connector,
    /// What is permitted for the way to the server.
    pub access: Access,
    pub store: Registrations,
    /// The name that is offered: the one of the machine.
    pub default_name: String,
    /// The image of the default labels.
    pub image: String,
    /// Whether this system can run jobs in containers.
    pub containers: bool,
}

/// The registration whose directory a configure replaces.
enum Replaced {
    None,
    /// It cannot be read, as the text tells.
    Unreadable(String),
    Known(Box<GiteaRegistration>),
}

/// What a configure left.
#[derive(Debug)]
pub struct Configured {
    /// The registration directory.
    pub dir: PathBuf,
    /// Tells of a replaced registration that stays on its server.
    pub left: Option<String>,
}

/// What the user gave to get a registration.
enum Credential {
    /// A registration token.
    Token(Secret),
    /// An access token, which makes a registration.
    Pat(Secret),
    /// The registration that the user made on the server.
    Made(Identity),
}

/// How the new registration comes to be.
enum Way {
    Token(Secret),
    Pat(Secret),
    /// The server has it already.
    Made(Registered),
}

/// What the user chose for the new registration.
struct New {
    /// The name of the registration directory.
    directory: String,
    name: String,
    way: Way,
    labels: Vec<String>,
}

impl<T: Terminal> ConfigureGitea<T> {
    /// Runs the configure.
    ///
    /// # Errors
    ///
    /// Fails on any configure error. An error after the registration was
    /// added names it, and it then has to be deleted on the server.
    pub async fn run(mut self) -> Result<Configured, ConfigureGiteaError> {
        let directory = self.checked_directory()?;
        let (site, credential) = self.connect().await?;
        let new = self.ask(&site, directory, credential).await?;
        let replaced = self.replaced(&self.store.dir(&new.directory))?;
        let (dir, uuid) = self.add(&site, new).await?;
        self.command.write_success("Runner successfully added")?;
        let left = self.leave(&site, replaced, &uuid).await?;
        self.command.write_success("Settings Saved.")?;
        Ok(Configured { dir, left })
    }

    /// Ends what the registration `uuid` replaced; tells of one that stays on
    /// its server.
    async fn leave(
        &mut self,
        site: &Site,
        replaced: Replaced,
        uuid: &str,
    ) -> Result<Option<String>, PromptError> {
        match replaced {
            Replaced::None => Ok(None),
            // It is the same registration, saved again.
            Replaced::Known(replaced) if replaced.identity.uuid == uuid => Ok(None),
            Replaced::Unreadable(told) => Ok(Some(told)),
            Replaced::Known(replaced) => self.delete_replaced(site, &replaced).await,
        }
    }

    /// The directory of `--registration`, checked before anything is sent.
    fn checked_directory(&self) -> Result<Option<String>, StoreError> {
        let directory = self.command.get_registration();
        if let Some(name) = &directory {
            self.store.check(name, self.command.replace_given())?;
        }
        Ok(directory)
    }

    /// Asks for the name and the labels; the name is the directory too when
    /// none is given. A registration that the server has keeps its name.
    async fn ask(
        &mut self,
        site: &Site,
        directory: Option<String>,
        credential: Credential,
    ) -> Result<New, ConfigureGiteaError> {
        self.command.write_section("Runner Registration")?;
        let (name, way, labels) = match credential {
            Credential::Made(identity) => {
                let labels = self.labels()?;
                let made = self.made(site, identity, &labels).await?;
                (made.name.clone(), Way::Made(made), labels)
            }
            Credential::Token(token) => {
                let name = self.command.get_runner_name(&self.default_name)?;
                (name, Way::Token(token), self.labels()?)
            }
            Credential::Pat(pat) => {
                let name = self.command.get_runner_name(&self.default_name)?;
                (name, Way::Pat(pat), self.labels()?)
            }
        };
        Ok(New {
            directory: directory.unwrap_or_else(|| name.clone()),
            name,
            way,
            labels,
        })
    }

    /// The registration that the user made on the server, as the server tells
    /// it.
    async fn made(
        &self,
        site: &Site,
        identity: Identity,
        labels: &[String],
    ) -> Result<Registered, ConfigureGiteaError> {
        let made = self.declared(site, identity, labels).await?;
        if self.command.ephemeral() && !made.ephemeral {
            return Err(ConfigureGiteaError::NotEphemeral(made.name));
        }
        Ok(made)
    }

    /// Gives the server the labels of the registration with `identity`.
    async fn declared(
        &self,
        site: &Site,
        identity: Identity,
        labels: &[String],
    ) -> Result<Registered, ConfigureGiteaError> {
        let labels = gitea_labels::names(labels);
        let version = env!("CARGO_PKG_VERSION");
        let declared = site
            .server
            .declare(&self.client, &identity, version, &labels)
            .await?;
        if declared.id <= 0 || declared.name.is_empty() {
            let (url, reason) = (site.url(), "it does not tell which runner this is");
            return Err(GiteaError::Invalid { url, reason }.into());
        }
        Ok(Registered {
            id: declared.id,
            name: declared.name,
            identity,
            ephemeral: declared.ephemeral,
        })
    }

    /// The server that the address leads to, and what registers there.
    async fn connect(&mut self) -> Result<(Site, Credential), ConfigureGiteaError> {
        self.client = self.connector.client(&self.client, &self.access)?;
        self.command.write_section("Authentication")?;
        let address = self.command.get_url()?;
        let allow_http = self.access.allow_http;
        let site = find_site(&self.client, &address, allow_http, &self.default_name).await?;
        // The permission holds for this address, not for a later one.
        self.access.allow_http = site.server_url.starts_with("http:");
        if self.access.allow_http {
            self.command.write_error(UNENCRYPTED)?;
        }
        // Before a token is asked for, since the two kinds take other ones.
        self.check_kind(&site).await?;
        let credential = self.credential(&site).await?;
        self.command
            .write_success(&format!("Connected to {}", self.server))?;
        Ok((site, credential))
    }

    /// Fails when the server is not of the kind that the user named.
    async fn check_kind(&self, site: &Site) -> Result<(), ConfigureGiteaError> {
        let found = site.server.server_type(&self.client).await?;
        if found == self.server {
            return Ok(());
        }
        let url = site.server_url.clone();
        Err(ConfigureGiteaError::OtherServer { url, found })
    }

    async fn credential(&mut self, site: &Site) -> Result<Credential, ConfigureGiteaError> {
        if self.server == ServerType::Gitea {
            return Ok(Credential::Token(self.registration_token(site).await?));
        }
        let uuid = self.command.get_runner_uuid()?;
        match (uuid, self.command.get_pat()) {
            (None, Some(pat)) => Ok(Credential::Pat(Secret::new(pat))),
            (uuid, _) => Ok(Credential::Made(Identity {
                uuid: uuid.unwrap_or_default(),
                token: Secret::new(self.command.get_runner_token()?),
            })),
        }
    }

    /// Registers `new` and saves its file; returns the registration
    /// directory, which is removed again when the server refuses, and the
    /// UUID of the registration.
    async fn add(&self, site: &Site, new: New) -> Result<(PathBuf, String), ConfigureGiteaError> {
        let replace = self.command.replace_given();
        let staging = self.store.prepare(&new.directory, replace)?;
        let registered = match self.register(site, &new).await {
            Ok(registered) => registered,
            Err(error) => return Err(discarded(staging, error)),
        };
        let uuid = registered.identity.uuid.clone();
        let registration = self.registration(site, registered.clone(), new.labels);
        match staging.commit_gitea(&registration) {
            Ok(dir) => Ok((dir, uuid)),
            Err(error) => Err(self
                .taken_back(site, &new.way, &registered, error.into())
                .await),
        }
    }

    /// `error`, after the registration that this configure made is deleted. It
    /// is named when it stays on the server.
    async fn taken_back(
        &self,
        site: &Site,
        way: &Way,
        registered: &Registered,
        error: ConfigureGiteaError,
    ) -> ConfigureGiteaError {
        let is_gone = match way {
            Way::Made(_) => true,
            Way::Token(_) => false,
            Way::Pat(pat) => {
                let deleted = site.delete_runner(&self.client, pat, registered.id).await;
                deleted.is_ok()
            }
        };
        if is_gone {
            return error;
        }
        ConfigureGiteaError::NotSaved {
            name: registered.name.clone(),
            id: registered.id,
            url: site.url(),
            source: Box::new(error),
        }
    }

    /// The registration token: asked from the server with `--pat`, else from
    /// the user.
    async fn registration_token(&mut self, site: &Site) -> Result<Secret, ConfigureGiteaError> {
        match self.command.get_pat() {
            Some(pat) => Ok(site
                .registration_token(&self.client, &Secret::new(pat))
                .await?),
            None => Ok(Secret::new(self.command.get_runner_register_token()?)),
        }
    }

    /// The labels, each checked, in the form that the file keeps.
    fn labels(&mut self) -> Result<Vec<String>, ConfigureGiteaError> {
        let defaults = gitea_labels::defaults(&self.image);
        let mut labels = self.command.get_replacing_labels(&defaults)?;
        if labels.is_empty() {
            if self.command.no_default_labels() {
                return Err(ConfigureGiteaError::NoLabels);
            }
            labels = defaults;
        }
        for label in &labels {
            match gitea_labels::parse(label) {
                Ok(parsed) if parsed.place != Place::Host && !self.containers => {
                    return Err(ConfigureGiteaError::NoContainers(label.clone()));
                }
                Ok(_) => {}
                Err(source) => {
                    let label = label.clone();
                    return Err(ConfigureGiteaError::Label { label, source });
                }
            }
        }
        Ok(labels)
    }

    /// The registration on a Gitea server that `dir` holds. One that cannot
    /// be read is told about, since it stays on its server.
    fn replaced(&mut self, dir: &Path) -> Result<Replaced, PromptError> {
        if !matches!(gitea_registration::is_in(dir), Ok(true)) {
            return Ok(Replaced::None);
        }
        match gitea_registration::load(dir) {
            Ok(registration) => Ok(Replaced::Known(Box::new(registration))),
            Err(error) => {
                let told = format!(
                    "The old registration cannot be read, so it stays on its server: {error}"
                );
                self.command.write_error(&told)?;
                Ok(Replaced::Unreadable(told))
            }
        }
    }

    async fn register(&self, site: &Site, new: &New) -> Result<Registered, ConfigureGiteaError> {
        let ephemeral = self.command.ephemeral();
        match &new.way {
            Way::Made(made) => Ok(made.clone()),
            Way::Token(token) => {
                let new = NewRegistration {
                    name: &new.name,
                    token,
                    version: env!("CARGO_PKG_VERSION"),
                    labels: &gitea_labels::names(&new.labels),
                    ephemeral,
                };
                Ok(site.server.register(&self.client, &new).await?)
            }
            Way::Pat(pat) => {
                let made = site
                    .create_runner(&self.client, pat, &new.name, ephemeral)
                    .await?;
                // It has no labels yet, so it would get no job.
                let identity = made.identity.clone();
                match self.declared(site, identity, &new.labels).await {
                    Ok(_) => Ok(made),
                    Err(error) => Err(self.taken_back(site, &new.way, &made, error).await),
                }
            }
        }
    }

    fn registration(
        &self,
        site: &Site,
        registered: Registered,
        labels: Vec<String>,
    ) -> GiteaRegistration {
        GiteaRegistration {
            server_type: self.server,
            server_url: site.server_url.clone(),
            scope: site.scope.clone(),
            id: registered.id,
            name: registered.name,
            identity: registered.identity,
            labels,
            ephemeral: self.command.ephemeral() || registered.ephemeral,
            access: self.access.clone(),
        }
    }

    /// Deletes `old` on the server that this configure reached.
    async fn delete(
        &self,
        site: &Site,
        old: &GiteaRegistration,
        pat: &Secret,
    ) -> Result<(), GiteaError> {
        let site = Site {
            scope: old.scope.clone(),
            ..site.clone()
        };
        site.delete_runner(&self.client, pat, old.id).await
    }

    /// Deletes `replaced` on its server. The new registration holds already,
    /// so a failure is only told and returned.
    async fn delete_replaced(
        &mut self,
        site: &Site,
        replaced: &GiteaRegistration,
    ) -> Result<Option<String>, PromptError> {
        let reason = match self.command.get_pat() {
            None => "--pat was not given".to_owned(),
            // The access token of one server is never sent to another one.
            Some(_) if replaced.server_url != site.server_url => {
                "it is on another server".to_owned()
            }
            Some(pat) => match self.delete(site, replaced, &Secret::new(pat)).await {
                Ok(()) => {
                    self.command.write_success("Old runner removed")?;
                    return Ok(None);
                }
                Err(error) => error.to_string(),
            },
        };
        let told = format!(
            "The old runner {} (id {}) stays on {}: {reason}; delete it in the settings of the server",
            replaced.name,
            replaced.id,
            replaced.url()
        );
        self.command.write_error(&told)?;
        Ok(Some(told))
    }
}

/// `error`, after the staging directory is removed.
fn discarded(staging: Staging, error: ConfigureGiteaError) -> ConfigureGiteaError {
    match staging.discard() {
        Ok(()) => error,
        Err(cleanup) => ConfigureGiteaError::Cleanup {
            error: Box::new(error),
            cleanup,
        },
    }
}

#[cfg(test)]
#[path = "configure_gitea_tests.rs"]
pub(crate) mod tests;
