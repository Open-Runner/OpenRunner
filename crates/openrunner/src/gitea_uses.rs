//! The action of a repository that `uses` names in a job of a Gitea server.

use aws_lc_rs::digest::{SHA256, digest};
use openrunner_protocol::launch::ActionReference;

/// An action on the server of the registration.
const OWN_SERVER: &str = "self:";
const SCHEMES: [&str; 3] = ["https", "http", "ssh"];

/// Why a `uses` names no action.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum UsesError {
    #[error(
        "'uses: {0}' names no action; it needs {{owner}}/{{repository}}[/{{path}}]@{{ref}}, self:{{owner}}/{{repository}}[/{{path}}]@{{ref}}, the address of a repository with @{{ref}}, ./{{path}}, $/{{path}} or docker://{{image}}"
    )]
    Malformed(String),
    // The text can hold a password, so it is not repeated.
    #[error("a 'uses' may not hold a user name and a password in the address of the server")]
    Credentials,
}

/// Reads `uses`, which is neither a path nor an image. `own` is the address
/// of the server of the registration.
///
/// # Errors
///
/// Fails when `uses` names no repository, ref or known kind of address, or
/// holds a password.
pub(crate) fn remote(uses: &str, own: &str) -> Result<ActionReference, UsesError> {
    let (server, rest) = match uses.strip_prefix(OWN_SERVER) {
        Some(rest) => (Some(own.to_owned()), rest),
        None => address(uses)?,
    };
    let reference = in_repository(rest).map(|reference| ActionReference {
        server,
        ..reference
    });
    reference.ok_or_else(|| UsesError::Malformed(uses.to_owned()))
}

/// The address of the server at the start of `uses`, if there is one, and
/// the text after it.
fn address(uses: &str) -> Result<(Option<String>, &str), UsesError> {
    let Some((scheme, after)) = uses.split_once("://") else {
        return Ok((None, uses));
    };
    let (host, rest) = after.split_once('/').unwrap_or((after, ""));
    if has_password(scheme, host) {
        return Err(UsesError::Credentials);
    }
    if rest.is_empty() || !SCHEMES.contains(&scheme) || !is_host(host) {
        return Err(UsesError::Malformed(uses.to_owned()));
    }
    Ok((Some(format!("{scheme}://{host}")), rest))
}

/// Whether the text before the host in `host` can be a secret. Only the user
/// name of an SSH address is none.
fn has_password(scheme: &str, host: &str) -> bool {
    let user = host.rsplit_once('@').map(|(user, _)| user);
    user.is_some_and(|user| scheme != "ssh" || user.contains(':'))
}

/// Whether `host` is a host with an optional user and port that no program
/// takes for an option.
fn is_host(host: &str) -> bool {
    let is_part = |part: &str| !part.is_empty() && !part.starts_with('-');
    let is_known = |c: char| c.is_ascii_alphanumeric() || "-._:[]@".contains(c);
    host.split('@').all(is_part) && host.chars().all(is_known)
}

/// The action in `owner/repository[/path]@ref`.
fn in_repository(text: &str) -> Option<ActionReference> {
    let (target, git_ref) = text.split_once('@')?;
    if !is_ref(git_ref) || leaves(target) {
        return None;
    }
    let mut parts = target.splitn(3, '/');
    let mut name = || parts.next().filter(|part| is_name(part));
    let (owner, repository) = (name()?, name()?);
    let path = parts.next().map(|path| path.trim_start_matches('/'));
    Some(ActionReference {
        server: None,
        name_with_owner: format!("{owner}/{repository}"),
        git_ref: git_ref.to_owned(),
        path: path.filter(|path| !path.is_empty()).map(str::to_owned),
    })
}

/// Whether `text` can be the name of an owner or a repository.
fn is_name(text: &str) -> bool {
    let is_known = |c: char| c.is_ascii_alphanumeric() || "-._".contains(c);
    !text.is_empty() && text != "." && text.chars().all(is_known)
}

/// Whether `text` can be the name of a branch, a tag or a commit. Each part
/// of it becomes a part of a path and of an address.
fn is_ref(text: &str) -> bool {
    let is_part = |part: &str| !part.is_empty() && !part.starts_with('.');
    text.split('/').all(is_part) && !text.contains("..") && !text.contains(is_refused)
}

/// Git allows none of these in a name.
fn is_refused(c: char) -> bool {
    c.is_control() || " ~^:?*[\\".contains(c)
}

/// The directory of the actions from `server`. It starts with a character
/// that no name of an owner has, so it is never the directory of an owner.
pub(crate) fn server_directory(server: &str) -> String {
    let digest = digest(&SHA256, server.to_ascii_lowercase().as_bytes());
    let half = &digest.as_ref()[..16];
    half.iter()
        .fold("+".to_owned(), |text, byte| format!("{text}{byte:02x}"))
}

/// Whether `path` can name a place outside the directory it starts in.
pub(crate) fn leaves(path: &str) -> bool {
    path.split(['/', '\\']).any(|part| part == "..")
}

#[cfg(test)]
#[path = "gitea_uses_tests.rs"]
mod tests;
