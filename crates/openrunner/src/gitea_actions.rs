//! Finds the actions of a job of a Gitea server: each comes as an archive
//! from the server that its reference names, straight into the action cache.

use std::path::Path;

use openrunner_protocol::gitea_archive::{
    self, Archive, ArchiveRequest, OwnServer, archive_url, is_same_origin, may_ask,
};
use openrunner_protocol::github::Secret;
use openrunner_protocol::job_message::JobBody;
use openrunner_protocol::launch::{ActionDownloadInfo, ActionReference};
use openrunner_worker::archive::{ArchiveError, extract_tar_gz};
use openrunner_worker::artifact_gate;
use openrunner_worker::blocking::off_thread;
use openrunner_worker::cache::{ActionCacheKey, CacheLease, KnownArchive, sync_tree};
use reqwest::Url;

use crate::action_downloads::{ActionSource, Staging, TOO_LARGE, action_limit};
use crate::contexts;
use crate::gitea_git::{self, GitError, Remote, is_commit, is_short};
use crate::gitea_uses::server_directory;
use crate::script;
use crate::setup::JobSettings;

/// The job variable with the address of the server of the actions whose
/// reference names none.
pub(crate) const DEFAULT_SERVER: &str = "system.gitea.default_actions_url";
/// The job variable with the address that the server of the job gives itself.
/// The one of the registration can be another, for example inside a network.
pub(crate) const REPORTED_SERVER: &str = "system.gitea.server_url";

/// The servers of the actions of one job.
pub(crate) struct GiteaActions {
    /// The server that sent the job.
    own: Url,
    default: Url,
    token: Option<Secret>,
    /// `default` is the server of the job under the address that it gives
    /// itself, so the token is also for it.
    is_default_own: bool,
}

/// One action that is looked for.
pub(crate) struct Wanted {
    reference: ActionReference,
    server: Url,
    /// The archive of the last time, whose files are still in the cache.
    known: Option<KnownArchive>,
}

/// A way in which the files of an action came.
enum Found {
    /// The files of this commit are in the cache.
    Cached(String),
    /// The archive is in the staging directory.
    Staged(Staged),
}

#[derive(Default)]
struct Staged {
    /// The files are in one directory.
    has_top: bool,
    /// The address of the archive and its `ETag`.
    tag: Option<(String, String)>,
}

impl GiteaActions {
    /// # Errors
    ///
    /// Fails when the job does not tell a valid address of its server.
    pub(crate) fn of(body: &JobBody) -> Result<Self, String> {
        let connection = script::system_connection(body)
            .map_err(|outcome| outcome.error().unwrap_or_default())?;
        let own = address(connection.url.as_deref().unwrap_or_default())?;
        let default = contexts::variable(body, DEFAULT_SERVER).filter(|url| !url.is_empty());
        let default = match default {
            Some(url) if url.contains("://") => address(url)?,
            Some(host) => address(&format!("https://{host}"))?,
            None => own.clone(),
        };
        let reported = contexts::variable(body, REPORTED_SERVER);
        let reported = reported.and_then(|url| Url::parse(url).ok());
        let token = contexts::variable(body, contexts::GITHUB_TOKEN);
        let token = token.filter(|token| !token.is_empty());
        Ok(Self {
            is_default_own: reported.is_some_and(|url| is_same_origin(&default, &url)),
            own,
            default,
            token: token.map(|token| Secret::new(token.to_owned())),
        })
    }

    /// The token of the job in the form in which a request carries it.
    pub(crate) fn credentials(&self) -> Option<String> {
        self.token.as_ref().map(gitea_git::credentials)
    }

    /// Looks where the action of `reference` is. The files it has in the
    /// cache stay there as long as `lease`.
    ///
    /// # Errors
    ///
    /// Fails when the address of the server cannot be used.
    pub(crate) fn wanted(
        &self,
        source: ActionSource<'_>,
        reference: ActionReference,
        lease: &mut CacheLease,
    ) -> Result<Wanted, String> {
        let server = match &reference.server {
            Some(server) => address(server)?,
            None => self.default.clone(),
        };
        if server.scheme() != "ssh" && !may_ask(&server, &self.own) {
            return Err(format!(
                "The action '{}' is not downloaded, because the address of its server is not an https URL",
                name(&reference)
            ));
        }
        let cache = &source.settings.cache;
        let known = known_archive(source, &server, &reference).filter(|known| {
            let key = cache_key(&server, &reference, &known.sha);
            key.is_ok_and(|key| {
                lease.pin(&key);
                cache.cached_action_dir(&key).is_some()
            })
        });
        Ok(Wanted {
            reference,
            server,
            known,
        })
    }

    /// The token for `server`, if it gets one.
    fn token_for(&self, server: &Url) -> Option<&Secret> {
        let is_known = is_same_origin(server, &self.own)
            || (self.is_default_own && is_same_origin(server, &self.default));
        self.token.as_ref().filter(|_| is_known)
    }

    /// Gets the action of `wanted` into the cache.
    ///
    /// # Errors
    ///
    /// Fails when no way gives the action, or when it is another commit than
    /// the one its reference names.
    pub(crate) async fn fetch(
        &self,
        source: ActionSource<'_>,
        wanted: Wanted,
        actions_dir: &Path,
    ) -> Result<(ActionCacheKey, ActionDownloadInfo), String> {
        let sha = match self.sha_in_cache(source, &wanted)? {
            Some(sha) => sha,
            None => self.get(source, &wanted, actions_dir).await?,
        };
        let Wanted {
            reference, server, ..
        } = wanted;
        let key = cache_key(&server, &reference, &sha)?;
        let info = ActionDownloadInfo {
            resolved_name_with_owner: cache_name(&server, &reference),
            resolved_sha: sha,
            version: reference.git_ref,
            tar_url: format!("{server}{}", reference.name_with_owner),
            name_with_owner: reference.name_with_owner,
            zip_url: None,
            token: None,
            package_details: None,
        };
        Ok((key, info))
    }

    /// The commit of an action that needs no request: it cannot change, and
    /// its server gave it to a job that showed no right to read it. The cache
    /// is one for the registrations on all servers.
    fn sha_in_cache(
        &self,
        source: ActionSource<'_>,
        wanted: &Wanted,
    ) -> Result<Option<String>, String> {
        let is_fixed = is_commit(&wanted.reference.git_ref);
        let is_own = self.token_for(&wanted.server).is_some();
        let Some(known) = wanted.known.as_ref().filter(|_| is_fixed && !is_own) else {
            return Ok(None);
        };
        let key = cache_key(&wanted.server, &wanted.reference, &known.sha)?;
        let is_open = source.settings.cache.is_open(&key);
        Ok(is_open.then(|| known.sha.clone()))
    }

    /// Whether everybody gets what this job gets from `server`. Git can have
    /// a key or a login from the environment of one registration.
    fn asks_as_anybody(&self, settings: &JobSettings, server: &Url, with_git: bool) -> bool {
        let of_git = |(name, _): &(String, String)| name.to_ascii_uppercase().starts_with("GIT_");
        let has_login = server.scheme() == "ssh" || settings.env.iter().any(of_git);
        self.token_for(server).is_none() && !(with_git && has_login)
    }

    async fn get(
        &self,
        source: ActionSource<'_>,
        wanted: &Wanted,
        actions_dir: &Path,
    ) -> Result<String, String> {
        let staging = Staging::new(&actions_dir.join(".tmp"))?;
        let mut with_git = false;
        let staged = match self.archive(source, wanted, &staging).await {
            Ok(Found::Cached(sha)) => return Ok(sha),
            Ok(Found::Staged(staged)) => staged,
            Err(reason) => {
                let exported = self.export(source, wanted, &staging).await;
                exported.map_err(|error| not_found(&wanted.reference, &reason, &error))?;
                with_git = true;
                Staged::default()
            }
        };
        let sha = store(source, wanted, staging, staged).await?;
        if self.asks_as_anybody(source.settings, &wanted.server, with_git) {
            let key = cache_key(&wanted.server, &wanted.reference, &sha)?;
            let marked = source.settings.cache.mark_open(&key);
            marked.map_err(|error| error.to_string())?;
        }
        Ok(sha)
    }

    /// Downloads the archive of `wanted` into `staging`.
    async fn archive(
        &self,
        source: ActionSource<'_>,
        wanted: &Wanted,
        staging: &Staging,
    ) -> Result<Found, String> {
        let (reference, server) = (&wanted.reference, &wanted.server);
        if is_short(&reference.git_ref) {
            return Err("only git tells a branch from a short commit".to_owned());
        }
        let url = Some(server).filter(|server| server.scheme() != "ssh");
        let url = url
            .and_then(|url| archive_url(url, &reference.name_with_owner, &reference.git_ref))
            .ok_or_else(|| format!("{server} has no archives"))?;
        let known = wanted.known.as_ref().filter(|known| !known.etag.is_empty());
        let request = ArchiveRequest {
            url: &url,
            token: self.token_for(server),
            etag: known.map(|known| known.etag.as_str()),
            own: OwnServer {
                url: &self.own,
                client: source.settings.own_client(source.client),
            },
        };
        let (client, pause) = (source.client, source.settings.pause);
        let max = action_limit(source.settings);
        let archive = gitea_archive::download(client, request, &staging.archive, max, pause)
            .await
            .map_err(|error| error.to_string())?;
        match (archive, known) {
            (Archive::Unchanged, Some(known)) => Ok(Found::Cached(known.sha.clone())),
            (Archive::Unchanged, None) => Err(format!("{url} gave no archive")),
            (Archive::Stored { etag, has_top }, _) => Ok(Found::Staged(Staged {
                has_top,
                tag: etag.map(|etag| (url.into(), etag)),
            })),
        }
    }

    /// Makes the archive of `wanted` in `staging` with git.
    async fn export(
        &self,
        source: ActionSource<'_>,
        wanted: &Wanted,
        staging: &Staging,
    ) -> Result<(), GitError> {
        let remote = Remote {
            server: &wanted.server,
            name: &wanted.reference.name_with_owner,
            token: self.token_for(&wanted.server),
        };
        let git_ref = &wanted.reference.git_ref;
        let (repository, archive) = (&staging.repository, &staging.archive);
        gitea_git::export(source.settings, remote, git_ref, repository, archive).await
    }
}

/// The archive that the cache can already have for `reference`.
fn known_archive(
    source: ActionSource<'_>,
    server: &Url,
    reference: &ActionReference,
) -> Option<KnownArchive> {
    let git_ref = &reference.git_ref;
    let url = archive_url(server, &reference.name_with_owner, git_ref);
    let known = url.and_then(|url| source.settings.cache.known_archive(url.as_str()));
    known.or_else(|| {
        is_commit(git_ref).then(|| KnownArchive {
            sha: git_ref.to_ascii_lowercase(),
            etag: String::new(),
        })
    })
}

/// Unpacks the archive in `staging` into the cache and gives its commit.
async fn store(
    source: ActionSource<'_>,
    wanted: &Wanted,
    staging: Staging,
    Staged { has_top, tag }: Staged,
) -> Result<String, String> {
    // The files go with the work, so they are removed after it also when
    // nobody waits for it any more.
    let limit = action_limit(source.settings);
    let unpacked = off_thread(move || {
        let (archive, unpacked) = (&staging.archive, &staging.unpacked);
        let comment = extract_tar_gz(archive, unpacked, has_top, limit)?;
        // Only these jobs use the entry, so the actions of others stay as
        // they are.
        artifact_gate::open(unpacked)?;
        sync_tree(unpacked)?;
        Ok::<_, ArchiveError>((staging, comment))
    });
    let unpacked = unpacked.await;
    let (staging, comment) = unpacked.map_err(|error| unpack_error(&error, &wanted.reference))?;
    let sha = commit_of(&wanted.reference, comment)?;
    let cache = &source.settings.cache;
    let key = cache_key(&wanted.server, &wanted.reference, &sha)?;
    let stored = cache.store_extracted(&key, &staging.unpacked);
    stored.map_err(|error| error.to_string())?;
    if let Some((url, etag)) = tag {
        let sha = sha.clone();
        cache.remember_archive(&url, KnownArchive { sha, etag });
    }
    Ok(sha)
}

/// Why the archive of `reference` could not be unpacked.
fn unpack_error(error: &ArchiveError, reference: &ActionReference) -> String {
    match error {
        ArchiveError::TooLarge { .. } => {
            format!("The action '{}' {TOO_LARGE}: {error}", name(reference))
        }
        _ => error.to_string(),
    }
}

/// The commit in the `comment` of an archive, which is the one that
/// `reference` names, if it names one.
fn commit_of(reference: &ActionReference, comment: Option<String>) -> Result<String, String> {
    let sha = comment
        .filter(|comment| is_commit(comment))
        .ok_or_else(|| format!("The archive of '{}' names no commit", name(reference)))?;
    let git_ref = &reference.git_ref;
    if is_commit(git_ref) && !git_ref.eq_ignore_ascii_case(&sha) {
        return Err(format!("action pinned to {git_ref}, got commit {sha}"));
    }
    Ok(sha)
}

/// The name of the action in the cache, which the jobs of every server share.
/// It needs another start when [`artifact_gate`] changes, because an entry is
/// opened only once.
fn cache_name(server: &Url, reference: &ActionReference) -> String {
    let server = server_directory(server.as_str());
    format!("gitea.{}/{}", &server[1..], reference.name_with_owner)
}

fn cache_key(
    server: &Url,
    reference: &ActionReference,
    sha: &str,
) -> Result<ActionCacheKey, String> {
    let key = ActionCacheKey::new(&cache_name(server, reference), sha);
    key.map_err(|error| error.to_string())
}

fn name(reference: &ActionReference) -> String {
    format!("{}@{}", reference.name_with_owner, reference.git_ref)
}

fn address(text: &str) -> Result<Url, String> {
    Url::parse(text).map_err(|error| format!("The address '{text}' is not valid: {error}"))
}

/// The error of an action that has no archive, because of `reason`, and that
/// git does not get either.
fn not_found(reference: &ActionReference, reason: &str, error: &GitError) -> String {
    let (action, git_ref) = (name(reference), &reference.git_ref);
    if let GitError::Short(commit) = error {
        return format!(
            "unable to resolve action `{action}`, the provided ref `{git_ref}` is the shortened version of a commit SHA, which is not supported. Please use the full commit SHA `{commit}` instead"
        );
    }
    format!("Unable to download the action '{action}': {reason}; {error}")
}

#[cfg(test)]
#[path = "gitea_actions_tests.rs"]
pub(crate) mod tests;
