//! `openrunner settings` and `openrunner set`: the settings of the config file
//! on the command line. Both work without a running service. A change is
//! checked as one from the web interface is, and a running service takes it
//! at once.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::Path;

use serde_json::Value as Json;

use crate::cli::{self, CommandLine};
use crate::command::Terminal;
use crate::config::{Config, env_name};
use crate::list::columns;
use crate::registrations::{Registrations, StoreError};
use crate::reload::{self, Request, RequestError};
use crate::serve::one_line;
use crate::settings::{Applies, RegistrationView, SettingView, SettingsError, SettingsStore};

/// Written after a change when no service runs.
const NOT_RUNNING: &str = "No running service answers. It uses the change when it starts.\n";

/// Shown for a setting without a value.
const NO_VALUE: &str = "-";

#[derive(Debug, thiserror::Error)]
pub enum SetError {
    #[error("nothing was changed; use: openrunner set <setting> <value> [--registration <name>]")]
    Usage,
    #[error("no registration has the name '{0}'; 'openrunner list' shows the names")]
    NoRegistration(String),
    #[error("'{0}' is no setting that this command changes; 'openrunner settings' lists them")]
    NoSetting(String),
    #[error(transparent)]
    Settings(#[from] SettingsError),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("the change is saved, but the running service did not confirm it: {0}")]
    Request(RequestError),
    #[error(transparent)]
    Terminal(#[from] io::Error),
}

/// What the environment of the service that serves `data_dir` sets: each key
/// with the value in use. Nothing when no service runs, and when the one that
/// runs is too old to tell or does not answer; the reload after a change says
/// that.
pub async fn of_service(data_dir: &Path) -> BTreeMap<String, String> {
    let Ok((true, lines)) = reload::send(data_dir, Request::Locked).await else {
        return BTreeMap::new();
    };
    let lines = lines.lines().filter_map(|line| line.split_once('\t'));
    lines
        .map(|(key, value)| (key.to_owned(), value.to_owned()))
        .collect()
}

/// Writes a line for each setting: its key, its value and when a change of it
/// holds. The own values of the registrations follow.
///
/// # Errors
///
/// Fails when the file cannot be used or `terminal` cannot be written.
pub fn show<T: Terminal>(store: &SettingsStore, terminal: &mut T) -> Result<(), SetError> {
    let view = store.view(Vec::new())?;
    let settings = view.settings.iter().map(setting_row);
    let of_service = store.of_service();
    let own = view.registrations.iter().flat_map(registration_rows);
    // The running service does not use these values of the file.
    let own = own.filter(|(field, _)| !of_service.iter().any(|(of, _)| of == field));
    let own = own.map(|(_, row)| row);
    let replaced: BTreeSet<_> = of_service.iter().map(|(_, setting)| *setting).collect();
    let replaced = replaced
        .into_iter()
        .map(|setting| vec![setting.to_owned(), NO_VALUE.to_owned(), set_by(setting)]);
    let rows: Vec<_> = settings.chain(own).chain(replaced).collect();
    Ok(terminal.write(&columns(&rows))?)
}

/// Changes the setting that `line` names in the file that `config` was read
/// from, and in the service that runs. Returns whether that service could use
/// the whole file.
///
/// # Errors
///
/// Fails when `line` is not complete or the change is refused; the file is
/// unchanged then. Fails after the change when a running service does not
/// answer or `terminal` cannot be written.
pub async fn set<T: Terminal>(
    store: &SettingsStore,
    config: &Config,
    line: &CommandLine,
    terminal: &mut T,
) -> Result<bool, SetError> {
    let [key, value] = line.values.as_slice() else {
        return Err(SetError::Usage);
    };
    // A wrong option may be the name of the one registration that was meant.
    if !line.unknown().is_empty() || line.has_flag(cli::REGISTRATION) {
        return Err(SetError::Usage);
    }
    let registration = line.arg(cli::REGISTRATION);
    // The values of a registration that is gone can still be removed.
    if let Some(name) = registration.filter(|_| !value.is_empty()) {
        check_registration(config, name)?;
    }
    store
        .set(key, value, registration)
        .map_err(|error| match error {
            SettingsError::Unknown => SetError::NoSetting(one_line(key)),
            error => error.into(),
        })?;
    terminal.write(&format!("Saved: {key}\n"))?;
    match reload::ask(&config.data_dir, Request::Reload, terminal).await {
        Err(RequestError::NoProcess { .. }) => {
            terminal.write(NOT_RUNNING)?;
            Ok(true)
        }
        answer => answer.map_err(SetError::Request),
    }
}

/// Fails unless a registration has the name `name`.
fn check_registration(config: &Config, name: &str) -> Result<(), SetError> {
    let names = Registrations::new(&config.data_dir).names()?;
    if names.iter().any(|known| known == name) {
        Ok(())
    } else {
        Err(SetError::NoRegistration(one_line(name)))
    }
}

fn set_by(setting: &str) -> String {
    format!("set by {}", env_name(setting))
}

fn setting_row(setting: &SettingView) -> Vec<String> {
    let note = if setting.locked {
        set_by(setting.key)
    } else {
        when(setting.applies).to_owned()
    };
    vec![setting.key.to_owned(), value_text(&setting.value), note]
}

/// The own values of `registration`, each with its field and its row.
fn registration_rows(
    registration: &RegistrationView,
) -> impl Iterator<Item = (&'static str, Vec<String>)> {
    let name = &registration.name;
    let values = [
        ("cpus", registration.cpus.as_deref()),
        ("memory", registration.memory.as_deref()),
        ("execution_mode", registration.execution_mode),
        ("cache_server", registration.cache_server),
        ("fork_pull_requests", registration.fork_pull_requests),
        ("keep_workspace", registration.keep_workspace),
        (
            "keep_workspace_fork_pull_requests",
            registration.keep_workspace_fork_pull_requests,
        ),
    ];
    let values = values
        .into_iter()
        .filter_map(|(field, value)| Some((field, value?)));
    let variables = registration.extra_env.iter().flat_map(|text| text.lines());
    let variables = variables.map(|variable| ("extra_env", variable));
    values.chain(variables).map(move |(field, value)| {
        let key = format!("{field} --registration {name}");
        let row = vec![key, value.to_owned(), when(Applies::NewJobs).to_owned()];
        (field, row)
    })
}

/// When a change of a setting holds.
fn when(applies: Applies) -> &'static str {
    match applies {
        Applies::NewJobs => "for new jobs",
        Applies::AtOnce => "at once",
        Applies::Restart => "after a restart",
        Applies::NextCommand => "for the next command",
    }
}

/// `value` as `set` takes it.
pub(crate) fn value_text(value: &Json) -> String {
    let text = match value {
        Json::Null => String::new(),
        Json::String(text) => text.clone(),
        Json::Array(names) => {
            let names: Vec<_> = names.iter().filter_map(Json::as_str).collect();
            names.join(",")
        }
        other => other.to_string(),
    };
    if text.is_empty() {
        NO_VALUE.to_owned()
    } else {
        text
    }
}

#[cfg(test)]
#[path = "settings_command_tests.rs"]
mod tests;
