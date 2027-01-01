//! Gets one ref of a repository with the `git` of this machine, for an
//! action whose server gives no archive of it.

use std::path::Path;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use openrunner_protocol::github::Secret;
use openrunner_worker::containers::escape;
use openrunner_worker::env_names::EnvNames;
use openrunner_worker::process::{self, Command, Ended, Stream};
use openrunner_worker::which;
use reqwest::Url;

use crate::setup::JobSettings;

/// The name of the fetched ref in the new repository.
const FETCHED: &str = "refs/runner/action";
/// Variables that lead git to another repository or change how it reads one.
const LOCAL: [&str; 15] = [
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_CONFIG",
    "GIT_CONFIG_PARAMETERS",
    "GIT_CONFIG_COUNT",
    "GIT_OBJECT_DIRECTORY",
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_IMPLICIT_WORK_TREE",
    "GIT_GRAFT_FILE",
    "GIT_INDEX_FILE",
    "GIT_NO_REPLACE_OBJECTS",
    "GIT_REPLACE_REF_BASE",
    "GIT_PREFIX",
    "GIT_SHALLOW_FILE",
    "GIT_COMMON_DIR",
];

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub(crate) enum GitError {
    #[error("git is needed for it, but it is not in the PATH of this machine")]
    Missing,
    /// The ref is the start of the name of this commit.
    #[error("the ref is short for the commit {0}")]
    Short(String),
    #[error("{0}")]
    Failed(String),
}

/// A repository on a server and the token for it.
#[derive(Clone, Copy)]
pub(crate) struct Remote<'a> {
    pub server: &'a Url,
    /// `owner/repository`.
    pub name: &'a str,
    pub token: Option<&'a Secret>,
}

/// Writes the files of `git_ref` of `remote` to the `.tar.gz` file `archive`.
/// `repository` becomes a repository that nobody needs after it.
///
/// # Errors
///
/// Fails without git, for a ref that is a shortened commit, and when git
/// fails.
pub(crate) async fn export(
    settings: &JobSettings,
    remote: Remote<'_>,
    git_ref: &str,
    repository: &Path,
    archive: &Path,
) -> Result<(), GitError> {
    let git = Git::new(settings, remote, repository)?;
    let url = format!(
        "{}/{}",
        remote.server.as_str().trim_end_matches('/'),
        remote.name
    );
    git.run(&["init", "--quiet", "--bare", "."]).await?;
    let one = format!("+{git_ref}:{FETCHED}");
    let fetch = [
        "fetch",
        "--quiet",
        "--depth=1",
        "--no-tags",
        "--",
        &url,
        &one,
    ];
    if let Err(error) = git.run(&fetch).await {
        return Err(git.short_for(&url, git_ref).await.unwrap_or(error));
    }
    let commit = git.commit(FETCHED).await?;
    let output = format!("--output={}", archive.display());
    let export = ["archive", "--format=tar.gz", &output, &commit];
    git.run(&export).await.map(drop)
}

/// Whether `git_ref` can be a commit whose name was cut.
pub(crate) fn is_short(git_ref: &str) -> bool {
    !is_commit(git_ref) && git_ref.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Whether `text` is the whole name of a commit.
pub(crate) fn is_commit(text: &str) -> bool {
    matches!(text.len(), 40 | 64) && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

struct Git<'a> {
    program: String,
    directory: &'a Path,
    env: Vec<(String, String)>,
    settings: &'a JobSettings,
}

impl<'a> Git<'a> {
    fn new(
        settings: &'a JobSettings,
        remote: Remote<'_>,
        directory: &'a Path,
    ) -> Result<Self, GitError> {
        let var = |name: &str| EnvNames::HOST.get(&settings.env, name);
        let program = which::find_command("git", var("PATH").as_deref(), &settings.cwd, &var)
            .map_err(|_| GitError::Missing)?;
        std::fs::create_dir_all(directory).map_err(|error| GitError::Failed(error.to_string()))?;
        Ok(Self {
            program,
            directory,
            env: environment(settings, remote),
            settings,
        })
    }

    /// Runs git with `arguments` and gives its output.
    async fn run(&self, arguments: &[&str]) -> Result<String, GitError> {
        let text: Vec<String> = arguments.iter().map(|text| escape(text)).collect();
        let command = Command {
            program: &self.program,
            arguments: &text.join(" "),
            directory: self.directory,
            env: &self.env,
        };
        let (mut output, mut errors) = (Vec::new(), Vec::new());
        let mut line = |stream, line| match stream {
            Stream::Stdout => output.push(line),
            Stream::Stderr => errors.push(line),
        };
        let ended = process::run(&command, self.settings.docker_waits, None, &mut line).await;
        match ended {
            Ok(Ended::Exited(0)) => Ok(output.join("\n")),
            Ok(_) => {
                let what = arguments.first().unwrap_or(&"");
                let why = errors.join(" ");
                Err(GitError::Failed(format!("git {what} failed: {why}")))
            }
            Err(error) => Err(GitError::Failed(error.to_string())),
        }
    }

    /// The commit that `name` leads to.
    async fn commit(&self, name: &str) -> Result<String, GitError> {
        let name = format!("{name}^{{commit}}");
        let commit = ["rev-parse", "--verify", "--end-of-options", &name];
        Ok(self.run(&commit).await?.trim().to_owned())
    }

    /// The error that names the commit of which `git_ref` is the start, if
    /// the repository at `url` has one.
    async fn short_for(&self, url: &str, git_ref: &str) -> Option<GitError> {
        if !is_short(git_ref) {
            return None;
        }
        let branches = "+refs/heads/*:refs/heads/*";
        let tags = "+refs/tags/*:refs/tags/*";
        let fetch = [
            "fetch",
            "--quiet",
            "--filter=tree:0",
            "--",
            url,
            branches,
            tags,
        ];
        self.run(&fetch).await.ok()?;
        self.commit(git_ref).await.ok().map(GitError::Short)
    }
}

/// The environment of git: the one of `settings` with the settings of this
/// run. The token is in it and not in the arguments, which every user of the
/// machine can read.
fn environment(settings: &JobSettings, remote: Remote<'_>) -> Vec<(String, String)> {
    let is_local = |name: &str| LOCAL.iter().any(|local| EnvNames::HOST.same(local, name));
    let kept = settings.env.iter().filter(|(name, _)| !is_local(name));
    let mut env: Vec<_> = kept.cloned().collect();
    // The files keep the line ends that they have in the repository.
    let mut config = vec![
        ("core.autocrlf".to_owned(), "false".to_owned()),
        ("core.eol".to_owned(), "lf".to_owned()),
    ];
    if let Some(token) = remote.token {
        let origin = remote.server.origin().ascii_serialization();
        let header = format!("Authorization: Basic {}", credentials(token));
        config.push((format!("http.{origin}/.extraHeader"), header));
        // Git sends the header also to the server of a redirect.
        config.push(("http.followRedirects".to_owned(), "false".to_owned()));
    }
    if let Some(own) = &settings.own_server {
        config.extend(own.git_settings(&settings.externals));
    }
    let mut set = |name: String, value: String| EnvNames::HOST.set(&mut env, name, value);
    set("GIT_CONFIG_COUNT".to_owned(), config.len().to_string());
    for (index, (name, value)) in config.into_iter().enumerate() {
        set(format!("GIT_CONFIG_KEY_{index}"), name);
        set(format!("GIT_CONFIG_VALUE_{index}"), value);
    }
    set("GIT_TERMINAL_PROMPT".to_owned(), "0".to_owned());
    set("GIT_NO_REPLACE_OBJECTS".to_owned(), "1".to_owned());
    env
}

/// The form in which a request carries `token`.
pub(crate) fn credentials(token: &Secret) -> String {
    BASE64.encode(format!("token:{}", token.expose()))
}

#[cfg(test)]
#[path = "gitea_git_tests.rs"]
mod tests;
