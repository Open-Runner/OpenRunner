//! `.gitea`: the one file of a registration on a Gitea server.
//!
//! It holds the token of the registration, so no error quotes what is in it.

use std::path::Path;

use openrunner_protocol::gitea::{Gitea, GiteaError, Identity};
use openrunner_protocol::gitea_access::{Access, Roots, RootsError};
use openrunner_protocol::gitea_admin::{Site, is_scope};
use openrunner_protocol::github::Secret;
use openrunner_worker::container::instance_label;
use serde::{Deserialize, Serialize};

use crate::files;
use crate::gitea_labels;
use crate::registration::{RUNNER_FILE, RegistrationError, invalid, json_error};

pub const GITEA_FILE: &str = ".gitea";

/// The kind of server that the registration is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ServerType {
    Gitea,
}

/// A registration on a Gitea server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GiteaRegistration {
    pub server_type: ServerType,
    /// The address of the server, without a `/` at its end.
    pub server_url: String,
    /// The owner (`owner`) or the repository (`owner/repo`) that the
    /// registration belongs to; none when it serves the whole server.
    pub scope: Option<String>,
    /// The number of the registration on the server.
    pub id: i64,
    pub name: String,
    pub identity: Identity,
    /// Each label with the place where its jobs run (`name:host` or
    /// `name:docker://image`). The server gets the name alone.
    pub labels: Vec<String>,
    /// The registration takes one job and is then removed.
    pub ephemeral: bool,
    /// What was permitted for the way to the server.
    pub access: Access,
}

impl GiteaRegistration {
    /// The service of the server.
    ///
    /// # Errors
    ///
    /// Fails when the address of the server is refused.
    pub fn server(&self) -> Result<Gitea, GiteaError> {
        Gitea::reached(&self.server_url, self.access.allow_http)
    }

    /// The address that the registration belongs to.
    #[must_use]
    pub fn url(&self) -> String {
        match &self.scope {
            Some(scope) => format!("{}/{scope}", self.server_url),
            None => self.server_url.clone(),
        }
    }

    /// The label that marks the containers and networks of its jobs. It stays
    /// the same for as long as the server knows the registration.
    #[must_use]
    pub fn instance_label(&self) -> String {
        instance_label(&format!("{}\n{}", self.server_url, self.identity.uuid))
    }

    /// The server and the scope of the registration.
    ///
    /// # Errors
    ///
    /// Fails when the address of the server is refused.
    pub fn site(&self) -> Result<Site, GiteaError> {
        Ok(Site {
            server: self.server()?,
            server_url: self.server_url.clone(),
            scope: self.scope.clone(),
        })
    }
}

/// The file as it is written. A member that is not known is passed over.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct File {
    server_type: ServerType,
    server_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    scope: Option<String>,
    id: i64,
    name: String,
    uuid: String,
    token: String,
    labels: Vec<String>,
    #[serde(default)]
    ephemeral: bool,
    #[serde(default)]
    allow_http: bool,
    /// The authorities as the text of a PEM file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ca_certificates: Option<String>,
}

impl File {
    fn access(&self) -> Result<Access, RootsError> {
        let roots = self.ca_certificates.as_ref();
        let roots = roots.map(|pem| Roots::parse(pem.as_bytes())).transpose()?;
        Ok(Access {
            allow_http: self.allow_http,
            roots,
        })
    }
}

/// Whether `dir` holds a registration on a Gitea server.
///
/// # Errors
///
/// Fails when the directory cannot be looked at, and when it holds the
/// settings of a registration on GitHub too.
pub fn is_in(dir: &Path) -> Result<bool, RegistrationError> {
    let path = dir.join(GITEA_FILE);
    let is_there = files::is_there(&path)?;
    if is_there && files::is_there(&dir.join(RUNNER_FILE))? {
        let reason = format!("{RUNNER_FILE} is beside it, so it is not clear which one holds");
        return Err(invalid(&path, reason));
    }
    Ok(is_there)
}

/// Reads and checks the file in `dir`.
///
/// # Errors
///
/// Fails when the file cannot be read, others can read it, or it lacks a
/// value that the registration needs.
pub fn load(dir: &Path) -> Result<GiteaRegistration, RegistrationError> {
    let path = dir.join(GITEA_FILE);
    let text = files::read_sealed(&path)?;
    let file: File = serde_json::from_str(&text).map_err(|error| {
        let (line, column) = (error.line(), error.column());
        invalid(
            &path,
            format!("not the expected JSON (line {line}, column {column})"),
        )
    })?;
    check(&file).map_err(|reason| invalid(&path, reason))?;
    let access = file
        .access()
        .map_err(|error| invalid(&path, format!("caCertificates cannot be used: {error}")))?;
    Ok(GiteaRegistration {
        access,
        server_type: file.server_type,
        server_url: file.server_url,
        scope: file.scope,
        id: file.id,
        name: file.name,
        identity: Identity {
            uuid: file.uuid,
            token: Secret::new(file.token),
        },
        labels: file.labels,
        ephemeral: file.ephemeral,
    })
}

/// Writes `registration` to `dir` atomically with mode 0600, on Windows
/// encrypted with a key of the machine.
///
/// # Errors
///
/// Fails when the file cannot be written.
pub fn save(dir: &Path, registration: &GiteaRegistration) -> Result<(), RegistrationError> {
    let path = dir.join(GITEA_FILE);
    let registration = registration.clone();
    let file = File {
        server_type: registration.server_type,
        server_url: registration.server_url,
        scope: registration.scope,
        id: registration.id,
        name: registration.name,
        uuid: registration.identity.uuid,
        token: registration.identity.token.expose().to_owned(),
        labels: registration.labels,
        ephemeral: registration.ephemeral,
        allow_http: registration.access.allow_http,
        ca_certificates: registration.access.roots.map(|roots| roots.to_pem()),
    };
    let bytes = serde_json::to_vec_pretty(&file).map_err(|source| json_error(&path, source))?;
    Ok(files::write_sealed(&path, &bytes)?)
}

fn check(file: &File) -> Result<(), &'static str> {
    let is_permitted = Gitea::reached(&file.server_url, file.allow_http).is_ok();
    if !is_permitted || file.server_url.ends_with('/') {
        return Err("serverUrl is not the https URL of a server");
    }
    if file.scope.as_deref().is_some_and(|scope| !is_scope(scope)) {
        return Err("scope is neither an owner nor a repository");
    }
    if file.id <= 0 {
        return Err("id is missing");
    }
    if file
        .labels
        .iter()
        .any(|label| gitea_labels::parse(label).is_err())
    {
        return Err("labels holds one that cannot be used");
    }
    let texts = [
        (&file.name, "name is missing"),
        (&file.uuid, "uuid is missing"),
        (&file.token, "token is missing"),
    ];
    match texts.iter().find(|(text, _)| text.trim().is_empty()) {
        Some((_, reason)) => Err(reason),
        None => Ok(()),
    }
}

#[cfg(test)]
#[path = "gitea_registration_tests.rs"]
pub(crate) mod tests;
