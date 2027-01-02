//! What "Set up job" prepares for the job container, in this order: the work
//! directory and the workspace, the job container of the message, then the
//! docker path and the instance label, which the container steps need.
//!
//! Each failure is the text "Set up job" writes as its error. A text never
//! quotes a value from the job message or the registration.

use std::path::{Path, PathBuf};

use openrunner_protocol::job_message::{ContextData, JobBody};
use openrunner_worker::container::{ContainerOptions, Directories, JobContainer, Names, Spec};
use openrunner_worker::prepare;
use openrunner_worker::which;

use crate::config::{ExecutionPolicy, ResourceLimits};
use crate::registrations;
use crate::setup::JobSettings;

/// The work directory of a registration is named after it; a name that is
/// not one plain directory name is refused.
pub const WORK_NAME: &str = "The registration name is not one plain directory name: it must hold only letters, digits, '-', '_' and '.', and not be '.' or '..'.";

/// A fork pull request job whose registration disables fork pull requests.
pub const FORK_PULL_REQUEST: &str = "Fork pull request jobs are disabled for this registration.";

/// Why a job that may not start containers cannot have the ones it asks for.
#[must_use]
pub const fn container_refusal(is_linux: bool) -> &'static str {
    if is_linux {
        "Container operations are disabled in host execution mode"
    } else {
        "Container operations are only supported on Linux runners"
    }
}

/// How a prepared job executes its steps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExecutionMode {
    Container,
    Host,
}

impl ExecutionMode {
    /// Selects the initial execution mode from `policy`.
    #[must_use]
    pub const fn for_policy(policy: ExecutionPolicy) -> Self {
        match policy {
            ExecutionPolicy::Container => Self::Container,
            ExecutionPolicy::Auto | ExecutionPolicy::Host => Self::Host,
        }
    }
}

/// What the steps of a job that was set up start from.
pub struct Prepared {
    pub mode: ExecutionMode,
    /// Whether the target runner OS is `Linux`.
    pub is_linux: bool,
    /// The docker path that is printed (empty in host mode).
    pub docker: String,
    /// The pipeline directory on the host (`{work}/{repo}`).
    pub pipeline_dir: PathBuf,
    /// The workspace on the host, where commands run.
    pub workspace: PathBuf,
    pub label: String,
    pub container: Option<JobContainer>,
    pub services: Vec<JobContainer>,
    pub directories: Directories,
    /// Whether Docker/Dockerfile actions are allowed inside a host job.
    pub allow_docker_actions: bool,
    /// Why the containers that the job asks for do not start.
    pub refusal: Option<&'static str>,
    /// Whether the job leaves its workspace to the next one when it runs on
    /// the host.
    pub keep_workspace: bool,
    /// What each container of the job may use.
    pub limits: ResourceLimits,
}

impl Prepared {
    /// Whether the files of the job stay, and those of the one before it.
    #[must_use]
    pub fn keeps_workspace(&self) -> bool {
        self.keep_workspace && self.mode == ExecutionMode::Host
    }
}

/// What a registration gives the set up of its job.
pub struct Registered<'a> {
    /// The name of its work directory.
    pub work_name: &'a str,
    /// The instance label, or why `.runner` could not be read.
    pub label: &'a Result<String, String>,
}

/// Prepares the job of `body` on Linux.
///
/// # Errors
///
/// The text "Set up job" writes as its error.
pub fn prepare(
    settings: &JobSettings,
    registered: &Registered<'_>,
    body: &JobBody,
) -> Result<Prepared, String> {
    prepare_for_os(settings, registered, body, "Linux")
}

/// Prepares the job of `body` on `os`. The execution policy of the
/// registration, not `os`, picks host or container execution. On Windows no
/// container starts under any policy.
///
/// # Errors
///
/// The text "Set up job" writes as its error.
pub fn prepare_for_os(
    settings: &JobSettings,
    registered: &Registered<'_>,
    body: &JobBody,
    os: &str,
) -> Result<Prepared, String> {
    let policy = settings.execution_policy(registered.work_name);
    let mode = ExecutionMode::for_policy(policy);
    let is_linux = os.eq_ignore_ascii_case("Linux");
    let allow_docker_actions =
        policy != ExecutionPolicy::Host && !os.eq_ignore_ascii_case("Windows");
    registrations::check_name(registered.work_name).map_err(|_| WORK_NAME.to_owned())?;
    check_fork_allowed(settings, registered.work_name, body)?;
    let variable = |name: &str| settings.variable(name);
    let mut directories = Directories::with_tools(
        settings.work.join(registered.work_name),
        settings.externals.clone(),
        settings.cache.tools_dir(),
        &variable,
    );
    let name = prepare::workspace_name(repository(body).unwrap_or_default())
        .map_err(|error| error.to_string())?;
    let mut pipeline_dir = directories.work.join(name);
    let mut workspace = prepare::set_up(&directories, name).map_err(|error| error.to_string())?;
    if mode == ExecutionMode::Host || !is_linux {
        canonicalize_host_paths(&mut directories, &mut pipeline_dir, &mut workspace);
    }
    let keep = &settings.keep_workspace;
    let keep_workspace = keep.holds_for(registered.work_name, is_fork_pull_request(body));
    let prepared = prepare_with_mode(
        settings,
        registered,
        (mode, is_linux, allow_docker_actions),
        directories,
        pipeline_dir,
        workspace,
    )?;
    Ok(Prepared {
        keep_workspace,
        limits: limits_of(settings, registered.work_name),
        ..prepared
    })
}

fn prepare_with_mode(
    settings: &JobSettings,
    registered: &Registered<'_>,
    (mode, is_linux, allow_docker_actions): (ExecutionMode, bool, bool),
    directories: Directories,
    pipeline_dir: PathBuf,
    workspace: PathBuf,
) -> Result<Prepared, String> {
    if mode == ExecutionMode::Host || !allow_docker_actions {
        let label = resolve_label(registered)?;
        return Ok(Prepared {
            mode,
            is_linux,
            docker: String::new(),
            pipeline_dir,
            workspace,
            label,
            container: None,
            services: Vec::new(),
            directories,
            allow_docker_actions,
            refusal: (mode == ExecutionMode::Container).then(|| container_refusal(is_linux)),
            keep_workspace: false,
            limits: ResourceLimits::default(),
        });
    }
    let docker = find_docker_path(settings)?;
    let label = resolve_label(registered)?;
    let options =
        with_registration_limits(ContainerOptions::default(), settings, registered.work_name);
    let container = build_job_container(
        &settings.image,
        &label,
        &directories,
        &workspace,
        settings,
        options,
    )?;
    Ok(Prepared {
        mode,
        is_linux,
        docker,
        pipeline_dir,
        workspace,
        label,
        container: Some(container),
        services: Vec::new(),
        directories,
        allow_docker_actions,
        refusal: None,
        keep_workspace: false,
        limits: ResourceLimits::default(),
    })
}

fn resolve_label(registered: &Registered<'_>) -> Result<String, String> {
    registered
        .label
        .as_deref()
        .map_err(Clone::clone)
        .map(str::to_owned)
}

/// Promotes `prepared` from host execution to Docker container execution.
///
/// # Errors
///
/// Returns the Docker lookup or container name validation error text.
pub(crate) fn promote_to_container(
    prepared: &mut Prepared,
    settings: &JobSettings,
    work_name: &str,
    primary: Option<(&str, ContainerOptions)>,
) -> Result<(), String> {
    if prepared.docker.is_empty() {
        prepared.docker = find_docker_path(settings)?;
    }
    prepared.mode = ExecutionMode::Container;
    if let Some((image, options)) = primary {
        prepared.container = Some(build_job_container(
            image,
            &prepared.label,
            &prepared.directories,
            &prepared.workspace,
            settings,
            options,
        )?);
    } else if prepared.container.is_none() {
        let options = with_registration_limits(ContainerOptions::default(), settings, work_name);
        prepared.container = Some(build_job_container(
            &settings.image,
            &prepared.label,
            &prepared.directories,
            &prepared.workspace,
            settings,
            options,
        )?);
    }
    Ok(())
}

fn find_docker_path(settings: &JobSettings) -> Result<String, String> {
    which::find_docker(
        settings.variable("PATH").as_deref(),
        &settings.cwd,
        &|name| settings.variable(name),
    )
    .map_err(|error| error.to_string())
}

fn with_registration_limits(
    mut options: ContainerOptions,
    settings: &JobSettings,
    work_name: &str,
) -> ContainerOptions {
    let limits = limits_of(settings, work_name);
    options.cpus = limits.cpus;
    options.memory = limits.memory;
    options
}

fn limits_of(settings: &JobSettings, work_name: &str) -> ResourceLimits {
    let limits = settings.registration_limits.get(work_name);
    limits.cloned().unwrap_or_default()
}

fn build_job_container(
    image: &str,
    label: &str,
    directories: &Directories,
    workspace: &PathBuf,
    settings: &JobSettings,
    options: ContainerOptions,
) -> Result<JobContainer, String> {
    let names = Names::new(image).map_err(|error| error.to_string())?;
    Ok(JobContainer::with_options(
        &Spec {
            image,
            label,
            names: &names,
            directories,
            workspace,
            proxies: &settings.proxies,
        },
        options,
    ))
}

fn canonicalize_dir(path: &mut PathBuf) {
    if let Some(canonical) = real_path(path) {
        *path = canonical;
    }
}

/// `path` with every link resolved, in a form that every program can open.
pub(crate) fn real_path(path: &Path) -> Option<PathBuf> {
    let canonical = std::fs::canonicalize(path).ok()?;
    if cfg!(windows) {
        drive_path(canonical.to_str()?).map(PathBuf::from)
    } else {
        Some(canonical)
    }
}

/// The part of `path` after `\\?\` when it starts with a drive. `cmd` and
/// many other programs refuse a path with that prefix.
fn drive_path(path: &str) -> Option<&str> {
    let rest = path.strip_prefix(r"\\?\")?;
    let drive = rest.as_bytes().first()?;
    let rooted = rest.get(1..)?.starts_with(r":\");
    (drive.is_ascii_alphabetic() && rooted).then_some(rest)
}

fn canonicalize_host_paths(
    directories: &mut Directories,
    pipeline_dir: &mut PathBuf,
    workspace: &mut PathBuf,
) {
    canonicalize_dir(&mut directories.work);
    canonicalize_dir(&mut directories.externals);
    canonicalize_dir(&mut directories.tools);
    canonicalize_dir(pipeline_dir);
    canonicalize_dir(workspace);
}

fn check_fork_allowed(
    settings: &JobSettings,
    work_name: &str,
    body: &JobBody,
) -> Result<(), String> {
    if !settings.fork_pull_requests.is_on_for(work_name) && is_fork_pull_request(body) {
        return Err(FORK_PULL_REQUEST.to_owned());
    }
    Ok(())
}

fn repository(body: &JobBody) -> Option<&str> {
    let github = body
        .context_data
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case("github"))
        .and_then(|(_, value)| value.as_ref())?;
    let (ContextData::Dictionary(pairs) | ContextData::CaseSensitiveDictionary(pairs)) = github
    else {
        return None;
    };
    match pairs
        .iter()
        .rev()
        .find(|(key, _)| key.eq_ignore_ascii_case("repository"))?
    {
        (_, Some(ContextData::String(name))) => Some(name),
        _ => None,
    }
}

fn dict_lookup<'a>(
    pairs: &'a [(String, Option<ContextData>)],
    key: &str,
) -> Option<&'a ContextData> {
    pairs
        .iter()
        .rev()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .and_then(|(_, value)| value.as_ref())
}

fn dict_pairs(data: &ContextData) -> Option<&[(String, Option<ContextData>)]> {
    match data {
        ContextData::Dictionary(pairs) | ContextData::CaseSensitiveDictionary(pairs) => Some(pairs),
        _ => None,
    }
}

/// The value that `keys` lead to from `data`, one object after the other.
fn nested<'a>(data: &'a ContextData, keys: &[&str]) -> Option<&'a ContextData> {
    keys.iter()
        .try_fold(data, |data, key| dict_lookup(dict_pairs(data)?, key))
}

/// Whether the job is for a pull request that does not come from a branch of
/// its own repository. Somebody who may not write to the repository can have
/// made such a pull request. An event that does not prove where its pull
/// request comes from counts as one of them.
#[must_use]
pub fn is_fork_pull_request(body: &JobBody) -> bool {
    dict_lookup(&body.context_data, "github")
        .and_then(|github| nested(github, &["event", "pull_request"]))
        .is_some_and(|pull_request| !is_from_own_branch(pull_request))
}

fn is_from_own_branch(pull_request: &ContextData) -> bool {
    let repository = |side| {
        nested(pull_request, &[side, "repo", "id"])
            .filter(|id| matches!(id, ContextData::Number(_)))
    };
    let is_same = repository("head").is_some_and(|head| repository("base") == Some(head));
    // A push to refs/for/ opens a pull request without a branch. Its head
    // names the repository itself, although reading it is enough for the push.
    let has_branch = matches!(
        nested(pull_request, &["head", "ref"]),
        Some(ContextData::String(name)) if !name.starts_with("refs/pull/")
    );
    is_same && has_branch
}

#[cfg(test)]
#[path = "set_up_tests.rs"]
mod tests;
