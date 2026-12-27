//! What the job of a Gitea server may read and write on the local cache
//! server. The server tells it with the context of the task.

use serde_json::{Map, Value};

use crate::cache_server::Access;
use crate::gitea_contexts::text;
use crate::gitea_uses::server_directory;

/// The events whose jobs save caches for the default branch. The workflow of
/// any other one can come from a person who may not write to the repository.
const TRUSTED_EVENTS: [&str; 5] = [
    "push",
    "workflow_dispatch",
    "schedule",
    "delete",
    "registry_package",
];

/// The caches of one job.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct CacheUse {
    /// What the clients of the job do: `read`, `write`, `write-only` or
    /// `none`.
    pub mode: String,
    pub access: Access,
}

impl CacheUse {
    /// The caches of a job with the `context` from the server at
    /// `server_url`, whose workflow names the mode `wanted`.
    ///
    /// # Errors
    ///
    /// Fails when the context names no repository.
    pub(crate) fn of(
        server_url: &str,
        context: &Map<String, Value>,
        wanted: Option<&str>,
    ) -> Result<Self, String> {
        let repository = text(context, "repository");
        if repository.is_empty() {
            return Err("the task names no repository".to_owned());
        }
        let own = own_ref(context);
        let event = context.get("event");
        let default = event.and_then(|event| event.pointer("/repository/default_branch"));
        let default = branch(default.and_then(Value::as_str).unwrap_or_default());
        let is_trusted = TRUSTED_EVENTS.contains(&text(context, "event_name"));
        let is_own_default = own.is_some() && own == default;
        let mode = match wanted {
            Some(mode) => mode,
            None if is_own_default && !is_trusted => "read",
            None => "write",
        };
        let base = branch(text(context, "base_ref"));
        let readable = [own.clone(), base, default].into_iter().flatten();
        // The name of a repository is a path, and another server can have
        // the same one.
        let repository = server_directory(&format!("{server_url}\n{repository}"));
        Ok(Self {
            mode: mode.to_owned(),
            access: Access::new(repository, readable.collect(), own, mode),
        })
    }
}

/// The ref whose caches the job writes. A pull request has one of its own,
/// also when a review started the job.
fn own_ref(context: &Map<String, Value>) -> Option<String> {
    let event_name = text(context, "event_name");
    let is_pull = event_name.starts_with("pull_request") && event_name != "pull_request_target";
    let number = context.get("event").and_then(|event| event.get("number"));
    let number = number.and_then(Value::as_f64).filter(|_| is_pull);
    let own = match number {
        Some(number) => format!("refs/pull/{:.0}/head", number.trunc()),
        None => text(context, "ref").to_owned(),
    };
    Some(own).filter(|own| !own.is_empty())
}

fn branch(name: &str) -> Option<String> {
    (!name.is_empty()).then(|| format!("refs/heads/{name}"))
}

#[cfg(test)]
#[path = "gitea_cache_tests.rs"]
mod tests;
