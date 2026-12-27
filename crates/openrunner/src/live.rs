//! What each registration of the process does now, for the web interface.

use std::cell::RefCell;
use std::collections::BTreeMap;

use serde::Serialize;
use tokio::sync::watch;

use crate::command::ServerKind;

/// The link of a registration to the server.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Link {
    /// Not served yet: the clean-up at the start of the process runs.
    Starting,
    /// Not connected yet, or the session is closed.
    #[default]
    Disconnected,
    Connected,
    /// No job runs, and the process takes no new one.
    Waiting,
    Reconnecting,
    /// The registration takes no more jobs and did not fail.
    Ended,
    /// The registration stopped with an error.
    Failed,
}

impl Link {
    /// Its name in the output of a command.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Starting => "starting",
            Self::Disconnected => "disconnected",
            Self::Connected => "connected",
            Self::Waiting => "waiting",
            Self::Reconnecting => "reconnecting",
            Self::Ended => "ended",
            Self::Failed => "failed",
        }
    }
}

/// The longest reason that is kept, in characters: a server can have sent it.
const MAX_FAILURE: usize = 500;

#[derive(Default)]
struct Entry {
    link: Link,
    busy: Option<watch::Receiver<bool>>,
    server: ServerKind,
    url: Option<String>,
    /// The last error line that was written.
    error: Option<String>,
    /// The error line of the last failure.
    failure: Option<String>,
}

/// One registration as [`Live::registrations`] sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    pub name: String,
    pub link: Link,
    /// Whether a job runs.
    pub busy: bool,
    pub server: ServerKind,
    /// Its address on the server, if it is known.
    pub url: Option<String>,
    /// Why it failed, until it is connected again.
    pub failure: Option<String>,
}

/// The registrations of the process by name.
#[derive(Default)]
pub struct Live(RefCell<BTreeMap<String, Entry>>);

impl Live {
    /// Adds the registration `name` of the address `url` on `server`, or
    /// starts it again: one that failed keeps the reason.
    pub fn enter(&self, name: &str, server: ServerKind, url: Option<String>) {
        self.entry(name, |entry| {
            *entry = Entry {
                server,
                url,
                failure: entry.failure.take(),
                ..Entry::default()
            };
        });
    }

    pub fn leave(&self, name: &str) {
        self.0.borrow_mut().remove(name);
    }

    /// Follows `busy`, which is true while a job of `name` runs.
    pub fn follow(&self, name: &str, busy: watch::Receiver<bool>) {
        self.entry(name, |entry| entry.busy = Some(busy));
    }

    pub fn set(&self, name: &str, link: Link) {
        self.entry(name, |entry| {
            entry.link = link;
            if matches!(link, Link::Connected | Link::Ended) {
                entry.failure = None;
            }
        });
    }

    /// Keeps the error line `text` of `name`, which is the reason when the
    /// registration fails after it.
    pub fn keep_error(&self, name: &str, text: &str) {
        let text = text.chars().take(MAX_FAILURE).collect();
        self.entry(name, |entry| entry.error = Some(text));
    }

    /// Tells that `name` failed for the reason of its last error line.
    pub fn fail(&self, name: &str) {
        self.entry(name, |entry| {
            entry.link = Link::Failed;
            entry.failure = entry.error.take();
        });
    }

    fn entry(&self, name: &str, change: impl FnOnce(&mut Entry)) {
        change(self.0.borrow_mut().entry(name.to_owned()).or_default());
    }

    /// Each registration, in the order of the names.
    #[must_use]
    pub fn registrations(&self) -> Vec<Seen> {
        self.0
            .borrow()
            .iter()
            .map(|(name, entry)| Seen {
                name: name.clone(),
                link: entry.link,
                busy: entry.busy.as_ref().is_some_and(|busy| *busy.borrow()),
                server: entry.server,
                url: entry.url.clone(),
                failure: entry.failure.clone(),
            })
            .collect()
    }
}
