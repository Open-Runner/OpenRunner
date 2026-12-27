//! The Gitea server that sent a job: the client for it, and the file with the
//! authorities it is trusted with, for the programs that ask it themselves.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use openrunner_protocol::gitea_access::Roots;
use openrunner_worker::container::JobContainer;
use openrunner_worker::env_names::EnvNames;
use reqwest::{Client, Url};

use crate::action_exec::ActionHost;
use crate::files::write_public;
use crate::gitea_registration::GiteaRegistration;

/// The directory of the files under the externals, which a job container
/// mounts read only.
const DIRECTORY: &str = "authorities";

/// The number of settings that git reads from the environment.
const GIT_COUNT: &str = "GIT_CONFIG_COUNT";

/// The server of the registration that a job came from.
#[derive(Clone)]
pub struct OwnServer {
    /// The client for this server and no other address.
    pub client: Client,
    /// The scheme, the host and the port.
    origin: String,
    /// The name of the file in [`DIRECTORY`].
    file: Option<String>,
}

impl OwnServer {
    /// The server of `registration`, which has the directory `name`. The file
    /// with its authorities is written under `externals`.
    ///
    /// # Errors
    ///
    /// Fails when the file cannot be written.
    pub(crate) fn new(
        client: Client,
        registration: &GiteaRegistration,
        name: &str,
        externals: &Path,
    ) -> io::Result<Self> {
        let roots = registration.access.roots.as_ref();
        let file = roots.map(|roots| write(roots, name, externals));
        let url = Url::parse(&registration.server_url).map_err(io::Error::other)?;
        Ok(Self {
            client,
            origin: url.origin().ascii_serialization(),
            file: file.transpose()?,
        })
    }

    /// The file with the authorities under `externals`.
    fn file(&self, externals: &Path) -> Option<PathBuf> {
        let file = self.file.as_ref()?;
        Some(externals.join(DIRECTORY).join(file))
    }

    /// The settings with which git trusts this server, and only this one.
    /// `externals` is the directory as git sees it on this machine.
    pub(crate) fn git_settings(&self, externals: &Path) -> Vec<(String, String)> {
        let file = self.file(externals);
        file.map_or_else(Vec::new, |file| self.settings_with(&file.to_string_lossy()))
    }

    fn settings_with(&self, file: &str) -> Vec<(String, String)> {
        let origin = &self.origin;
        vec![
            (format!("http.{origin}/.sslCAInfo"), file.to_owned()),
            // The TLS of Windows ignores the file without it.
            (
                format!("http.{origin}/.schannelUseSSLCAInfo"),
                "true".to_owned(),
            ),
        ]
    }
}

fn write(roots: &Roots, name: &str, externals: &Path) -> io::Result<String> {
    let directory = externals.join(DIRECTORY);
    fs::create_dir_all(&directory)?;
    let file = format!("{name}.pem");
    write_public(&directory.join(&file), roots.to_pem().as_bytes()).map_err(io::Error::other)?;
    Ok(file)
}

/// Lets a JavaScript action, and the git that it starts, trust the server
/// that sent the job. A value that the job has already stays.
pub(crate) fn trust_own_server(host: &ActionHost<'_>, env: &mut Vec<(String, String)>) {
    let own = host.settings.own_server.as_ref();
    let Some(own) = own else { return };
    let Some(file) = own.file(&host.directories.externals) else {
        return;
    };
    let file = file.to_string_lossy();
    let file = host
        .container
        .map_or_else(|| file.to_string(), |container| container.resolve(&file));
    let outer = outer_env(host.container, host.host_env);
    add_trust(own, &file, &outer, env);
}

/// The variables that a program gets beside the ones of its step.
fn outer_env(
    container: Option<&JobContainer>,
    host_env: &[(String, String)],
) -> Vec<(String, String)> {
    let Some(container) = container else {
        return host_env.to_vec();
    };
    let pairs = container.env.iter().filter_map(|pair| pair.split_once('='));
    pairs
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect()
}

fn add_trust(
    own: &OwnServer,
    file: &str,
    outer: &[(String, String)],
    env: &mut Vec<(String, String)>,
) {
    const NODE: &str = "NODE_EXTRA_CA_CERTS";
    let names = EnvNames::HOST;
    let held = |env: &[(String, String)], name: &str| {
        let own = names.get(env, name).or_else(|| names.get(outer, name));
        own.filter(|value| !value.is_empty())
    };
    if held(env, NODE).is_none() {
        names.set(env, NODE.to_owned(), file.to_owned());
    }
    // Settings of the job keep their places before the new ones.
    let count = held(env, GIT_COUNT).map_or(Ok(0), |count| count.parse::<usize>());
    let Ok(count) = count else { return };
    let settings = own.settings_with(file);
    let total = count.saturating_add(settings.len());
    names.set(env, GIT_COUNT.to_owned(), total.to_string());
    for (index, (name, value)) in (count..total).zip(settings) {
        names.set(env, format!("GIT_CONFIG_KEY_{index}"), name);
        names.set(env, format!("GIT_CONFIG_VALUE_{index}"), value);
    }
}

#[cfg(test)]
#[path = "own_server_tests.rs"]
mod tests;
