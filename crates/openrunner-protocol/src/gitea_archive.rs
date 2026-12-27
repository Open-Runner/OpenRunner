//! Downloads the archive that a Gitea server or github.com makes of one ref
//! of a repository.

use std::path::Path;
use std::time::{Duration, SystemTime};

use reqwest::header::{ETAG, HeaderMap, IF_NONE_MATCH, LOCATION, RETRY_AFTER};
use reqwest::{Client, Response, StatusCode, Url};

use crate::github::Secret;
use crate::launch::{BACKOFF_MS, LaunchError, StepFailure, is_redirect, stream_to_file};
use crate::retry::random_millis;
use crate::vss;

const ATTEMPTS: u32 = 3;
const MAX_REDIRECTS: usize = 10;
const TIMEOUT: Duration = Duration::from_mins(5);
/// The user name beside a token.
const TOKEN_USER: &str = "token";
/// The end of the `ETag` of an archive whose files are not in one directory.
const WITHOUT_TOP: &str = "-false\"";

const GITHUB: &str = "github.com";
const GITHUB_ARCHIVES: &str = "codeload.github.com";

/// One archive to download.
#[derive(Clone, Copy)]
pub struct ArchiveRequest<'a> {
    pub url: &'a Url,
    /// Sent to the origin of `url` only.
    pub token: Option<&'a Secret>,
    /// The `ETag` of the archive that is already there.
    pub etag: Option<&'a str>,
    pub own: OwnServer<'a>,
}

/// The server that sent the job.
#[derive(Clone, Copy)]
pub struct OwnServer<'a> {
    /// The one origin that may be asked without encryption.
    pub url: &'a Url,
    /// The client for that origin and no other.
    pub client: &'a Client,
}

/// The answer to an [`ArchiveRequest`].
#[derive(Debug, PartialEq, Eq)]
pub enum Archive {
    /// The archive with the `ETag` of the request is the current one.
    Unchanged,
    Stored {
        etag: Option<String>,
        /// The files are in one directory.
        has_top: bool,
    },
}

/// The address of the archive of `git_ref` of `repository` on `server`; none
/// for a server whose address cannot carry a path.
#[must_use]
pub fn archive_url(server: &Url, repository: &str, git_ref: &str) -> Option<Url> {
    let mut url = server.clone();
    let is_github = server.host_str() == Some(GITHUB);
    if is_github {
        url.set_host(Some(GITHUB_ARCHIVES)).ok()?;
    }
    let mut segments = url.path_segments_mut().ok()?;
    segments.pop_if_empty().extend(repository.split('/'));
    if is_github {
        segments.push("tar.gz").extend(git_ref.split('/'));
    } else {
        let file = format!("{git_ref}.tar.gz");
        segments.push("archive").extend(file.split('/'));
    }
    drop(segments);
    Some(url)
}

/// Whether both addresses lead to the same server in the same way.
#[must_use]
pub fn is_same_origin(one: &Url, other: &Url) -> bool {
    one.scheme() == other.scheme()
        && one.host_str() == other.host_str()
        && one.port_or_known_default() == other.port_or_known_default()
}

/// Whether `url` is encrypted, or on the server that needs no encryption.
#[must_use]
pub fn may_ask(url: &Url, plain: &Url) -> bool {
    url.scheme() == "https" || is_same_origin(url, plain)
}

/// Writes the archive of `request` to `dest`. `pause` makes the waits before
/// new attempts.
///
/// # Errors
///
/// Fails when the server refuses the archive or cannot be reached, when an
/// address on the way is not encrypted, when the archive has more than
/// `max_bytes`, or when the last attempt fails.
pub async fn download(
    client: &Client,
    request: ArchiveRequest<'_>,
    dest: &Path,
    max_bytes: u64,
    pause: fn(Duration) -> Duration,
) -> Result<Archive, LaunchError> {
    let mut attempt = 1;
    loop {
        let (reason, retry_after) = match download_once(client, request, dest, max_bytes).await {
            Ok(archive) => return Ok(archive),
            Err(StepFailure::Fatal(error)) => return Err(error),
            Err(StepFailure::Retryable {
                reason,
                retry_after,
            }) => (reason, retry_after),
        };
        if attempt == ATTEMPTS {
            return Err(LaunchError::DownloadFailed {
                url: request.url.to_string(),
                attempts: ATTEMPTS,
                reason,
            });
        }
        attempt += 1;
        let wait = || Duration::from_millis(random_millis(BACKOFF_MS));
        tokio::time::sleep(pause(retry_after.unwrap_or_else(wait))).await;
    }
}

async fn download_once(
    client: &Client,
    request: ArchiveRequest<'_>,
    dest: &Path,
    max_bytes: u64,
) -> Result<Archive, StepFailure> {
    let mut url = request.url.clone();
    for _hop in 0..=MAX_REDIRECTS {
        if !may_ask(&url, request.own.url) {
            let refused = LaunchError::DownloadNotHttps(url.to_string());
            return Err(StepFailure::Fatal(refused));
        }
        let response = ask(client, request, &url).await?;
        if !is_redirect(response.status()) {
            return finish(response, request, &url, dest, max_bytes).await;
        }
        url = next(&url, response.headers())?;
    }
    Err(StepFailure::Fatal(LaunchError::TooManyRedirects {
        url: request.url.to_string(),
    }))
}

async fn ask(
    client: &Client,
    request: ArchiveRequest<'_>,
    url: &Url,
) -> Result<Response, StepFailure> {
    let is_own = is_same_origin(url, request.own.url);
    let client = if is_own { request.own.client } else { client };
    let mut get = client.get(url.clone()).timeout(TIMEOUT);
    let token = request.token.filter(|token| !token.expose().is_empty());
    if let Some(token) = token.filter(|_| is_same_origin(url, request.url)) {
        get = get.basic_auth(TOKEN_USER, Some(token.expose()));
    }
    if let Some(etag) = request.etag {
        get = get.header(IF_NONE_MATCH, etag);
    }
    get.send().await.map_err(|error| {
        let is_unreachable = error.is_connect();
        let reason = error.without_url().to_string();
        if is_unreachable {
            return StepFailure::Fatal(LaunchError::DownloadFailed {
                url: url.to_string(),
                attempts: 1,
                reason,
            });
        }
        StepFailure::Retryable {
            reason,
            retry_after: None,
        }
    })
}

fn next(url: &Url, headers: &HeaderMap) -> Result<Url, StepFailure> {
    let location = headers.get(LOCATION).and_then(|value| value.to_str().ok());
    let next = location.and_then(|location| url.join(location).ok());
    next.ok_or_else(|| {
        StepFailure::Fatal(LaunchError::Invalid {
            url: url.to_string(),
            reason: "the redirect has no valid Location",
        })
    })
}

async fn finish(
    response: Response,
    request: ArchiveRequest<'_>,
    url: &Url,
    dest: &Path,
    max_bytes: u64,
) -> Result<Archive, StepFailure> {
    let status = response.status();
    if status == StatusCode::NOT_MODIFIED && request.etag.is_some() {
        return Ok(Archive::Unchanged);
    }
    if status == StatusCode::OK {
        let etag = response.headers().get(ETAG);
        let etag = etag.and_then(|etag| etag.to_str().ok()).map(str::to_owned);
        stream_to_file(response, url, dest, max_bytes).await?;
        let has_top = !etag
            .as_deref()
            .is_some_and(|etag| etag.ends_with(WITHOUT_TOP));
        return Ok(Archive::Stored { etag, has_top });
    }
    let is_passing = status == StatusCode::REQUEST_TIMEOUT
        || status == StatusCode::TOO_MANY_REQUESTS
        || status.is_server_error();
    if !is_passing {
        return Err(StepFailure::Fatal(LaunchError::Refused {
            url: url.to_string(),
            status,
        }));
    }
    let retry_after = response.headers().get(RETRY_AFTER);
    let retry_after = retry_after.and_then(|value| value.to_str().ok());
    Err(StepFailure::Retryable {
        reason: format!("HTTP {status}"),
        retry_after: retry_after.and_then(|value| vss::retry_after(value, SystemTime::now())),
    })
}

#[cfg(test)]
#[path = "gitea_archive_tests.rs"]
mod tests;
