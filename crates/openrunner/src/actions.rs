//! Resolves, downloads, caches and loads GitHub Actions referenced by a job.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

use futures_util::stream::{self, StreamExt as _};
use openrunner_protocol::github::Secret;
use openrunner_protocol::guid::{RandomError, new_guid};
use openrunner_protocol::job_message::{ContextData, JobBody, Step, StepReference};
use openrunner_protocol::launch::{
    ActionDownloadInfo, ActionReference, LaunchService, basic_credentials,
};
use openrunner_template::{
    ActionManifest, ActionRuns, CompositeRuns, CompositeStepKind, DockerRuns,
    parse_action_manifest, parse_gitea_action_manifest,
};
use openrunner_worker::blocking::off_thread;
use openrunner_worker::cache::{ActionCacheKey, CacheLease, materialize_action};
use openrunner_worker::container::Directories;
use openrunner_worker::log::LogError;
use openrunner_worker::mask;
use openrunner_worker::output::file_text;
use openrunner_worker::prepare;
use openrunner_worker::queue::Sender;
use openrunner_worker::timeline::{StepRun, Timeline};
use reqwest::Client;

use crate::action_downloads::{ActionSource, ArchiveAccess, Downloads, PARALLEL_DOWNLOADS};
use crate::action_exec::without_outputs;
use crate::contexts;
use crate::display_name::StepDisplayName;
use crate::gitea_actions::GiteaActions;
use crate::gitea_uses;
use crate::script::{self, Sink as ScriptSink};
use crate::self_repository::{self, SelfRepository};
use crate::setup::{JobNames, JobSettings};
use crate::workspace;

/// Subdirectory under a registration's work directory containing materialized actions.
pub const ACTIONS_DIR: &str = "_actions";
/// The line before the actions of the job, or of a local composite action,
/// are looked up; it does not depend on whether there are any.
pub(crate) const PREPARE_ACTIONS: &str = "Prepare all required actions";
/// The images of the actions are not prepared, because their steps fail.
pub(crate) const SKIP_IMAGES: &str =
    "Container action is only supported on Linux, skip pull and build docker images.";
const LAUNCH_ENDPOINT_VAR: &str = "system.github.launch_endpoint";
const USE_BEARER_CODELOAD_VAR: &str = "actions_use_bearer_token_for_codeload";
pub const MAX_COMPOSITE_DEPTH: usize = 10;

/// Resolved action directory and parsed manifest ready for execution.
#[derive(Clone, Debug)]
pub struct LoadedAction {
    pub action_dir: PathBuf,
    pub manifest: ActionManifest,
    /// Where the action comes from; none in the workspace and for an image.
    pub origin: Option<ActionReference>,
    pub is_local: bool,
}

/// Pre-execution lifecycle step synthesized from a repository action manifest.
#[derive(Clone, Debug)]
pub struct PreStepSpec {
    pub record_id: String,
    pub step: Step,
    pub display_name: String,
    pub condition: String,
}

/// The conditions of the stages around the main one of an action; none for a
/// stage it does not have.
#[derive(Clone, Default)]
pub(crate) struct Hooks {
    pub pre: Option<String>,
    pub post: Option<String>,
}

/// What the stages of one composite action leave for its post stage.
#[derive(Default)]
pub(crate) struct CompositeRecord {
    /// The children with a post stage and its condition, by their index.
    pub posts: BTreeMap<usize, String>,
    /// The `steps` context at the end of the main stage.
    pub steps: Option<ContextData>,
}

/// Pinned cache lease and prepared action manifests retained for one job.
pub struct ActionStore {
    pub lease: CacheLease,
    pub actions_dir: PathBuf,
    composites: HashMap<String, CompositeRecord>,
    pub docker_images: HashMap<String, String>,
    pub built_docker_images: Vec<String>,
    manifests: HashMap<PathBuf, ActionManifest>,
    child_ids: HashMap<(String, usize), String>,
    /// The hooks of the actions that composite actions use, by their
    /// directory; none while they are looked up.
    hooks: HashMap<PathBuf, Option<Hooks>>,
    self_repository: SelfRepository,
    /// Whether an action prepared so far runs in an image.
    needs_image: bool,
}

impl ActionStore {
    /// Creates an action store for one job.
    #[must_use]
    pub fn new(lease: CacheLease, actions_dir: PathBuf) -> Self {
        Self {
            lease,
            actions_dir,
            composites: HashMap::new(),
            docker_images: HashMap::new(),
            built_docker_images: Vec::new(),
            manifests: HashMap::new(),
            child_ids: HashMap::new(),
            hooks: HashMap::new(),
            self_repository: SelfRepository::default(),
            needs_image: false,
        }
    }

    /// Whether an action prepared since the last call runs in an image.
    pub(crate) fn take_needs_image(&mut self) -> bool {
        std::mem::take(&mut self.needs_image)
    }

    /// Notes an image that the step value `uses` names.
    pub(crate) fn note_image(&mut self, uses: &str) {
        self.needs_image |= uses.starts_with("docker://");
    }

    /// The action of a repository that `uses` names in a file of the
    /// composite action `holder`; none for an action in the workspace and for
    /// an image.
    ///
    /// # Errors
    ///
    /// Fails when `uses` is malformed or its `$/` cannot be resolved.
    pub(crate) fn remote_use(
        &self,
        uses: &str,
        holder: Option<&ActionReference>,
    ) -> Result<Option<ActionReference>, String> {
        if let Some(path) = self_repository::path_of(uses) {
            return self.self_repository.resolve(path, holder).map(Some);
        }
        if is_image_or_local(uses) {
            return Ok(None);
        }
        let action = match self.self_repository.gitea() {
            Some(server) => gitea_uses::remote(uses, server).map_err(|error| error.to_string()),
            None => parse_uses_reference(uses),
        };
        action.map(Some)
    }

    /// The reference that `uses` is in a child of the composite action
    /// `parent`.
    ///
    /// # Errors
    ///
    /// Fails as [`Self::remote_use`].
    pub(crate) fn resolve_use(
        &self,
        uses: &str,
        parent: &LoadedAction,
    ) -> Result<StepReference, String> {
        if let Some(image) = uses.strip_prefix("docker://") {
            return Ok(StepReference::ContainerRegistry {
                image: Some(image.to_owned()),
            });
        }
        if let Some(action) = self.remote_use(uses, parent.origin.as_ref())? {
            return Ok(self_repository::remote(action));
        }
        Ok(StepReference::Repository {
            server: None,
            name: None,
            git_ref: None,
            repository_type: Some("self".to_owned()),
            path: Some(uses.replace('\\', "/")),
        })
    }

    /// The id of the child `index` of the composite action `parent`, the same
    /// one in every stage of the job.
    ///
    /// # Errors
    ///
    /// Fails when the random generator fails.
    pub(crate) fn child_id(&mut self, parent: &str, index: usize) -> Result<String, RandomError> {
        let key = (parent.to_owned(), index);
        if let Some(id) = self.child_ids.get(&key) {
            return Ok(id.clone());
        }
        let id = new_guid()?;
        self.child_ids.insert(key, id.clone());
        Ok(id)
    }

    /// The record of the composite action `id`.
    pub(crate) fn composite(&mut self, id: &str) -> &mut CompositeRecord {
        self.composites.entry(id.to_owned()).or_default()
    }

    /// The hooks of `loaded`; a composite action has those of its children,
    /// which must be on the disk.
    ///
    /// # Errors
    ///
    /// Fails when a child cannot be read or a composite action uses itself.
    pub(crate) fn hooks(&mut self, loaded: &LoadedAction) -> Result<Hooks, String> {
        let always = |found: bool| found.then(|| "always()".to_owned());
        Ok(match &loaded.manifest.runs {
            ActionRuns::Node(node) => Hooks {
                pre: node.pre.is_some().then(|| node.pre_if.clone()),
                post: node.post.is_some().then(|| node.post_if.clone()),
            },
            ActionRuns::Docker(docker) => Hooks {
                pre: docker
                    .pre_entrypoint
                    .is_some()
                    .then(|| docker.pre_if.clone()),
                post: docker
                    .post_entrypoint
                    .is_some()
                    .then(|| docker.post_if.clone()),
            },
            ActionRuns::Composite(comp) => {
                let children = self.child_hooks(loaded, comp)?;
                Hooks {
                    pre: always(children.iter().any(|child| child.pre.is_some())),
                    post: always(children.iter().any(|child| child.post.is_some())),
                }
            }
            ActionRuns::Plugin(_) => Hooks::default(),
        })
    }

    /// The hooks of each child of the composite action `loaded`.
    ///
    /// # Errors
    ///
    /// Fails as [`Self::hooks`].
    pub(crate) fn child_hooks(
        &mut self,
        loaded: &LoadedAction,
        comp: &CompositeRuns,
    ) -> Result<Vec<Hooks>, String> {
        comp.steps
            .iter()
            .map(|step| match &step.kind {
                CompositeStepKind::Run { .. } => Ok(Hooks::default()),
                CompositeStepKind::Uses { uses, .. } => {
                    let reference = self.resolve_use(uses, loaded)?;
                    self.hooks_of_use(&reference)
                }
            })
            .collect()
    }

    fn hooks_of_use(&mut self, reference: &StepReference) -> Result<Hooks, String> {
        let StepReference::Repository {
            repository_type, ..
        } = reference
        else {
            return Ok(Hooks::default());
        };
        if repository_type.as_deref() == Some("self") {
            // The files of a local action can change until it runs.
            return Ok(Hooks {
                pre: None,
                post: Some("always()".to_owned()),
            });
        }
        let loaded = load_action(self, reference, Path::new(""))?;
        match self.hooks.get(&loaded.action_dir) {
            Some(Some(hooks)) => return Ok(hooks.clone()),
            Some(None) => return Err(too_deep()),
            None => {}
        }
        self.hooks.insert(loaded.action_dir.clone(), None);
        let found = self.hooks(&loaded);
        match &found {
            Ok(hooks) => self.hooks.insert(loaded.action_dir, Some(hooks.clone())),
            Err(_) => self.hooks.remove(&loaded.action_dir),
        };
        found
    }
}

/// The error of composite actions that are nested too deep.
pub(crate) fn too_deep() -> String {
    format!("Composite action recursion limit ({MAX_COMPOSITE_DEPTH}) exceeded")
}

/// Output of `PrepareActions`: synthesized `Pre` steps and the active store.
pub struct PreparedActions {
    pub pre_steps: Vec<PreStepSpec>,
    pub store: ActionStore,
}

/// Error returned when preparing actions fails either with a log failure or a step error.
#[derive(Debug)]
pub enum PrepareActionError {
    Step(String),
    Log(LogError),
}

impl From<LogError> for PrepareActionError {
    fn from(error: LogError) -> Self {
        Self::Log(error)
    }
}

#[derive(Clone)]
struct PendingRepoRef {
    reference: ActionReference,
    lookup_key: String,
    step: Step,
    display_name: String,
    /// The debug line that tells how the reference was resolved.
    note: Option<String>,
}

impl PendingRepoRef {
    /// The action `reference` that a composite action uses.
    fn nested(reference: ActionReference, note: Option<String>) -> Self {
        Self {
            lookup_key: lookup_key(&reference),
            step: synthetic_repo_step(&reference),
            display_name: format!("{}@{}", reference.name_with_owner, reference.git_ref),
            reference,
            note,
        }
    }
}

/// The key of the download information of `reference`.
fn lookup_key(reference: &ActionReference) -> String {
    let ActionReference {
        server,
        name_with_owner,
        git_ref,
        ..
    } = reference;
    let server = server.as_deref().map(|server| format!("{server}/"));
    format!("{}{name_with_owner}@{git_ref}", server.unwrap_or_default())
}

/// Resolves, downloads and extracts remote repository actions for `steps` in `"Set up job"`.
///
/// # Errors
///
/// Returns `PrepareActionError::Step` on Launch API, download, extraction or manifest errors, or
/// `PrepareActionError::Log` if timeline logging fails.
#[expect(clippy::too_many_arguments, reason = "action preparation context")]
pub async fn prepare_actions<S: Sender>(
    timeline: &mut Timeline<'_, S>,
    step_log: &mut StepRun,
    client: &Client,
    settings: &JobSettings,
    job: &JobNames,
    body: &JobBody,
    directories: &Directories,
    steps: &[Step],
    display_names: &[StepDisplayName],
) -> Result<PreparedActions, PrepareActionError> {
    let actions_dir = directories.work.join(ACTIONS_DIR);
    remove_old_actions(timeline, step_log, &actions_dir).await?;
    let mut store = ActionStore::new(settings.cache.begin_job(), actions_dir);
    store.self_repository = SelfRepository::of(body);
    store.needs_image = steps
        .iter()
        .any(|step| matches!(step.reference, StepReference::ContainerRegistry { .. }));
    let top_level = collect_remote_steps(steps, display_names)?;
    if top_level.is_empty() {
        return Ok(PreparedActions {
            pre_steps: Vec::new(),
            store,
        });
    }

    let resolver = Resolver::of(body, settings, (&job.plan_id, &job.job_id))?;
    let mut out = TimelinePrepLogger {
        timeline,
        run: step_log,
    };
    let mut resolved_cache: HashMap<String, ActionDownloadInfo> = HashMap::new();
    let mut visited_dirs: HashSet<PathBuf> = HashSet::new();
    prepare_level(
        &mut out,
        client,
        settings,
        &resolver,
        top_level.clone(),
        0,
        &mut resolved_cache,
        &mut store,
        &mut visited_dirs,
    )
    .await?;

    let pre_steps = pre_steps_of(&top_level, &mut store).map_err(PrepareActionError::Step)?;
    Ok(PreparedActions { pre_steps, store })
}

/// Empties `dir`, because the job before could change the actions in it. What
/// cannot be removed is a warning of the step.
async fn remove_old_actions<S: Sender>(
    timeline: &mut Timeline<'_, S>,
    step_log: &mut StepRun,
    dir: &Path,
) -> Result<(), PrepareActionError> {
    let failed = |error: std::io::Error| {
        let dir = dir.display();
        PrepareActionError::Step(format!(
            "The actions of the job before in '{dir}' stay: {error}"
        ))
    };
    let left = prepare::empty(dir).await.map_err(failed)?;
    // A link in the place of the directory is gone too.
    fs::create_dir_all(dir).map_err(failed)?;
    if !left.is_empty() {
        let names = workspace::names(&left, dir);
        let text = format!("Files that an earlier job left beside the actions stay: {names}");
        timeline
            .warning(step_log, &text)
            .map_err(PrepareActionError::Log)?;
    }
    Ok(())
}

/// The pre steps of the workflow steps in `items`, whose actions and the
/// actions they use are on the disk.
fn pre_steps_of(
    items: &[PendingRepoRef],
    store: &mut ActionStore,
) -> Result<Vec<PreStepSpec>, String> {
    let mut pre_steps = Vec::new();
    for item in items {
        let loaded = load_action(store, &item.step.reference, Path::new(""))?;
        if let Some(condition) = store.hooks(&loaded)?.pre {
            pre_steps.push(PreStepSpec {
                record_id: new_guid().map_err(|err| err.to_string())?,
                step: without_outputs(&item.step),
                display_name: format!("Pre {}", item.display_name),
                condition,
            });
        }
    }
    Ok(pre_steps)
}

/// Just-in-time resolution and download for remote `uses:` steps discovered inside
/// local composite actions after checkout.
#[expect(clippy::too_many_arguments, reason = "JIT composite preparation")]
pub(crate) async fn prepare_jit_uses(
    client: &Client,
    settings: &JobSettings,
    plan_id: &str,
    job_id: &str,
    body: &JobBody,
    store: &mut ActionStore,
    refs: &[ActionReference],
    log: &mut dyn ScriptSink,
) -> Result<(), String> {
    let mut pending = Vec::new();
    for reference in refs {
        pending.push(PendingRepoRef::nested(reference.clone(), None));
    }
    if pending.is_empty() {
        return Ok(());
    }
    let resolver = Resolver::of(body, settings, (plan_id, job_id)).map_err(step_msg)?;
    let mut out = SinkPrepLogger { sink: log };
    let mut resolved_cache: HashMap<String, ActionDownloadInfo> = HashMap::new();
    let mut visited_dirs: HashSet<PathBuf> = HashSet::new();
    prepare_level(
        &mut out,
        client,
        settings,
        &resolver,
        pending,
        0,
        &mut resolved_cache,
        store,
        &mut visited_dirs,
    )
    .await
    .map_err(step_msg)
}

fn step_msg(err: PrepareActionError) -> String {
    match err {
        PrepareActionError::Step(msg) => msg,
        PrepareActionError::Log(err) => err.to_string(),
    }
}

/// How the actions of one job are found.
struct Resolver<'a> {
    way: Way<'a>,
    access: ArchiveAccess,
}

enum Way<'a> {
    /// A service tells the archives of the actions.
    Launch {
        service: LaunchService,
        /// The ids of the plan and the job.
        job: (&'a str, &'a str),
        dependencies: &'a [String],
    },
    Gitea(GiteaActions),
}

impl<'a> Resolver<'a> {
    fn of(
        body: &'a JobBody,
        settings: &JobSettings,
        job: (&'a str, &'a str),
    ) -> Result<Self, PrepareActionError> {
        if body.server.is_some() {
            return Ok(Self {
                way: Way::Gitea(GiteaActions::of(body).map_err(PrepareActionError::Step)?),
                access: ArchiveAccess {
                    token: None,
                    use_bearer: false,
                },
            });
        }
        let (service, access) = launch_config(body, settings)?;
        let dependencies = &body.actions_dependencies;
        Ok(Self {
            way: Way::Launch {
                service,
                job,
                dependencies,
            },
            access,
        })
    }
}

fn launch_config(
    body: &JobBody,
    settings: &JobSettings,
) -> Result<(LaunchService, ArchiveAccess), PrepareActionError> {
    let launch_url = contexts::variable(body, LAUNCH_ENDPOINT_VAR)
        .filter(|v| !v.is_empty())
        .ok_or_else(|| {
            PrepareActionError::Step(format!("Missing required variable '{LAUNCH_ENDPOINT_VAR}'"))
        })?;
    let token = launch_access_token(body)?;
    let launch = LaunchService::new(launch_url, token, settings.policy, settings.pause)
        .map_err(|e| PrepareActionError::Step(e.to_string()))?;
    let access = ArchiveAccess {
        token: contexts::variable(body, contexts::GITHUB_TOKEN)
            .map(|token| Secret::new(token.to_owned())),
        use_bearer: contexts::variable(body, USE_BEARER_CODELOAD_VAR)
            .is_some_and(contexts::is_true),
    };
    Ok((launch, access))
}

trait PrepLogger {
    fn output(&mut self, msg: &str) -> Result<(), PrepareActionError>;
    fn debug(&mut self, msg: &str) -> Result<(), PrepareActionError>;
    /// Hides `secret` in every line of the job from now on.
    fn hide(&mut self, secret: &str) -> Result<(), PrepareActionError>;
}

/// Hides the token of an action, and the form of it that a download sends.
fn hide_token(out: &mut dyn PrepLogger, token: Option<&Secret>) -> Result<(), PrepareActionError> {
    let Some(token) = token else {
        return Ok(());
    };
    out.hide(token.expose())?;
    out.hide(&basic_credentials(token))
}

/// The error of a secret that the log cannot hide.
fn not_hidden(hidden: Result<bool, mask::Error>) -> Result<(), PrepareActionError> {
    hidden
        .map(|_| ())
        .map_err(|error| PrepareActionError::Step(error.to_string()))
}

struct TimelinePrepLogger<'a, 'q, S: Sender> {
    timeline: &'a mut Timeline<'q, S>,
    run: &'a mut StepRun,
}

impl<S: Sender> PrepLogger for TimelinePrepLogger<'_, '_, S> {
    fn output(&mut self, msg: &str) -> Result<(), PrepareActionError> {
        self.timeline
            .output(self.run, msg)
            .map(|_| ())
            .map_err(PrepareActionError::Log)
    }

    fn debug(&mut self, msg: &str) -> Result<(), PrepareActionError> {
        self.timeline
            .debug(self.run, msg)
            .map_err(PrepareActionError::Log)
    }

    fn hide(&mut self, secret: &str) -> Result<(), PrepareActionError> {
        not_hidden(self.timeline.add_mask(secret))
    }
}

struct SinkPrepLogger<'a> {
    sink: &'a mut dyn ScriptSink,
}

impl PrepLogger for SinkPrepLogger<'_> {
    fn output(&mut self, msg: &str) -> Result<(), PrepareActionError> {
        self.sink.output(msg);
        Ok(())
    }

    fn debug(&mut self, msg: &str) -> Result<(), PrepareActionError> {
        self.sink.debug(msg);
        Ok(())
    }

    fn hide(&mut self, secret: &str) -> Result<(), PrepareActionError> {
        not_hidden(self.sink.add_mask(secret))
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "recursive composite action preparation"
)]
async fn prepare_level(
    out: &mut dyn PrepLogger,
    client: &Client,
    settings: &JobSettings,
    resolver: &Resolver<'_>,
    pending: Vec<PendingRepoRef>,
    depth: usize,
    resolved_cache: &mut HashMap<String, ActionDownloadInfo>,
    store: &mut ActionStore,
    visited_dirs: &mut HashSet<PathBuf>,
) -> Result<(), PrepareActionError> {
    let mut level = pending;
    let mut cur_depth = depth;
    while !level.is_empty() {
        for note in level.iter().filter_map(|item| item.note.as_deref()) {
            out.debug(note)?;
        }
        let source = ActionSource {
            client,
            settings,
            access: &resolver.access,
        };
        resolve_batch(out, source, resolver, &level, resolved_cache, store).await?;
        let mut next_level = Vec::new();
        let mut downloads = start_downloads(source, &level, resolved_cache, store);
        for item in level {
            download_and_inspect(
                out,
                source,
                &mut downloads,
                &item,
                cur_depth,
                resolved_cache,
                store,
                visited_dirs,
                &mut next_level,
            )
            .await?;
        }
        level = next_level;
        cur_depth += 1;
    }
    Ok(())
}

/// The actions of `pending` that are not in `resolved_cache`, each once.
fn unresolved(
    pending: &[PendingRepoRef],
    resolved_cache: &HashMap<String, ActionDownloadInfo>,
) -> Vec<ActionReference> {
    let mut seen = HashSet::new();
    let is_new = |item: &&PendingRepoRef| {
        let key = item.lookup_key.to_ascii_lowercase();
        !resolved_cache.contains_key(&key) && seen.insert(key)
    };
    let new = pending.iter().filter(is_new);
    new.map(|item| item.reference.clone()).collect()
}

async fn resolve_batch(
    out: &mut dyn PrepLogger,
    source: ActionSource<'_>,
    resolver: &Resolver<'_>,
    pending: &[PendingRepoRef],
    resolved_cache: &mut HashMap<String, ActionDownloadInfo>,
    store: &mut ActionStore,
) -> Result<(), PrepareActionError> {
    let to_resolve = unresolved(pending, resolved_cache);
    if to_resolve.is_empty() {
        return Ok(());
    }
    out.output("Getting action download info")?;
    match &resolver.way {
        Way::Launch {
            service,
            job: (plan_id, job_id),
            dependencies,
        } => {
            let dependencies = (!dependencies.is_empty()).then_some(*dependencies);
            let answer = service
                .resolve_actions(source.client, plan_id, job_id, &to_resolve, dependencies)
                .await
                .map_err(|e| PrepareActionError::Step(e.to_string()))?;
            for (k, info) in answer {
                hide_token(out, info.token.as_ref())?;
                resolved_cache.insert(k.to_ascii_lowercase(), info);
            }
            Ok(())
        }
        Way::Gitea(actions) => {
            if let Some(credentials) = actions.credentials() {
                out.hide(&credentials)?;
            }
            resolve_gitea(source, actions, to_resolve, resolved_cache, store)
                .await
                .map_err(PrepareActionError::Step)
        }
    }
}

/// Gets the actions `references` of a job of a Gitea server into the cache,
/// several at the same time.
async fn resolve_gitea(
    source: ActionSource<'_>,
    actions: &GiteaActions,
    references: Vec<ActionReference>,
    resolved_cache: &mut HashMap<String, ActionDownloadInfo>,
    store: &mut ActionStore,
) -> Result<(), String> {
    let mut fetches = Vec::new();
    for reference in references {
        let key = lookup_key(&reference).to_ascii_lowercase();
        let wanted = actions.wanted(source, reference, &mut store.lease)?;
        let fetch = actions.fetch(source, wanted, &store.actions_dir);
        fetches.push(async move { fetch.await.map(|(cached, info)| (key, cached, info)) });
    }
    let mut running = stream::iter(fetches).buffer_unordered(PARALLEL_DOWNLOADS);
    while let Some(fetched) = running.next().await {
        let (key, cached, info) = fetched?;
        store.lease.pin(&cached);
        resolved_cache.insert(key, info);
    }
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "download and manifest inspection helper"
)]
async fn download_and_inspect(
    out: &mut dyn PrepLogger,
    source: ActionSource<'_>,
    downloads: &mut Downloads<'_>,
    item: &PendingRepoRef,
    depth: usize,
    resolved_cache: &HashMap<String, ActionDownloadInfo>,
    store: &mut ActionStore,
    visited_dirs: &mut HashSet<PathBuf>,
    next_level: &mut Vec<PendingRepoRef>,
) -> Result<(), PrepareActionError> {
    let key_lower = item.lookup_key.to_ascii_lowercase();
    let info = resolved_cache.get(&key_lower).ok_or_else(|| {
        PrepareActionError::Step(format!("Missing download info for {}", item.lookup_key))
    })?;
    let repo_dest =
        repo_dest(&store.actions_dir, &item.reference).map_err(PrepareActionError::Step)?;
    ensure_materialized(out, source, downloads, item, info, &repo_dest, store).await?;

    let action_dir = match item.reference.path.as_deref().filter(|p| !p.is_empty()) {
        Some(rel) => join_safe_rel(&repo_dest, rel).map_err(PrepareActionError::Step)?,
        None => repo_dest,
    };
    let manifest = load_or_parse_manifest(&action_dir, store).map_err(PrepareActionError::Step)?;
    inspect_nested_actions(
        store,
        &item.reference,
        action_dir,
        depth,
        &manifest,
        visited_dirs,
        next_level,
    )
    .map_err(PrepareActionError::Step)
}

fn inspect_nested_actions(
    store: &mut ActionStore,
    reference: &ActionReference,
    action_dir: PathBuf,
    depth: usize,
    manifest: &ActionManifest,
    visited_dirs: &mut HashSet<PathBuf>,
    next_level: &mut Vec<PendingRepoRef>,
) -> Result<(), String> {
    if !visited_dirs.insert(action_dir) {
        return Ok(());
    }
    store.needs_image |= matches!(manifest.runs, ActionRuns::Docker(_));
    let ActionRuns::Composite(comp) = &manifest.runs else {
        return Ok(());
    };
    if depth >= MAX_COMPOSITE_DEPTH {
        return Err(too_deep());
    }
    collect_composite_uses(store, reference, &comp.steps, next_level)
}

/// Starts the downloads of the actions of `level` that are neither in the
/// work directory nor in the cache, and pins all actions of `level`. An
/// action that cannot be used is left out; its turn tells why.
fn start_downloads<'a>(
    source: ActionSource<'a>,
    level: &[PendingRepoRef],
    resolved_cache: &'a HashMap<String, ActionDownloadInfo>,
    store: &mut ActionStore,
) -> Downloads<'a> {
    let mut seen = HashSet::new();
    let mut wanted = Vec::new();
    for item in level {
        let Some(info) = resolved_cache.get(&item.lookup_key.to_ascii_lowercase()) else {
            continue;
        };
        let Ok(key) = ActionCacheKey::new(&info.resolved_name_with_owner, &info.resolved_sha)
        else {
            continue;
        };
        store.lease.pin(&key);
        if needs_download(source.settings, &store.actions_dir, item, info, &key)
            && seen.insert(key.clone())
        {
            wanted.push((key, info));
        }
    }
    Downloads::new(source, &store.actions_dir, wanted)
}

fn needs_download(
    settings: &JobSettings,
    actions_dir: &Path,
    item: &PendingRepoRef,
    info: &ActionDownloadInfo,
    key: &ActionCacheKey,
) -> bool {
    let dest = repo_dest(actions_dir, &item.reference);
    let is_there = |dest: PathBuf| {
        is_already_materialized(&dest, &sidecar_path(&dest, ".sha"), &info.resolved_sha)
    };
    dest.is_ok_and(|dest| !is_there(dest)) && settings.cache.cached_action_dir(key).is_none()
}

async fn ensure_materialized(
    out: &mut dyn PrepLogger,
    source: ActionSource<'_>,
    downloads: &mut Downloads<'_>,
    item: &PendingRepoRef,
    info: &ActionDownloadInfo,
    repo_dest: &Path,
    store: &mut ActionStore,
) -> Result<(), PrepareActionError> {
    let cache_key = ActionCacheKey::new(&info.resolved_name_with_owner, &info.resolved_sha)
        .map_err(|e| PrepareActionError::Step(e.to_string()))?;
    let sha_marker = sidecar_path(repo_dest, ".sha");
    if is_already_materialized(repo_dest, &sha_marker, &info.resolved_sha) {
        out.debug(&format!(
            "Action '{}@{}' already downloaded at '{}'.",
            item.reference.name_with_owner,
            item.reference.git_ref,
            repo_dest.display()
        ))?;
        return Ok(());
    }

    log_download(out, &item.reference, info)?;
    let cached_dir = cached_dir(source, downloads, info, &cache_key, &store.actions_dir).await?;
    let dest = repo_dest.to_path_buf();
    off_thread(move || materialize_action(&cached_dir, &dest))
        .await
        .map_err(|e| PrepareActionError::Step(e.to_string()))?;
    fs::write(&sha_marker, &info.resolved_sha)
        .map_err(|e| PrepareActionError::Step(e.to_string()))?;
    Ok(())
}

/// The directory of the action in the cache: from the download that was
/// started for it, from the cache, or from a download of its own.
async fn cached_dir(
    source: ActionSource<'_>,
    downloads: &mut Downloads<'_>,
    info: &ActionDownloadInfo,
    key: &ActionCacheKey,
    actions_dir: &Path,
) -> Result<PathBuf, PrepareActionError> {
    let fetched = match downloads.take(key).await {
        Some(fetched) => fetched,
        None => match source.settings.cache.cached_action_dir(key) {
            Some(dir) => Ok(dir),
            None => source.fetch(info, key, actions_dir).await,
        },
    };
    fetched.map_err(PrepareActionError::Step)
}

fn is_already_materialized(repo_dest: &Path, sha_marker: &Path, expected_sha: &str) -> bool {
    let completed_marker = sidecar_path(repo_dest, ".completed");
    repo_dest.is_dir()
        && completed_marker.is_file()
        && fs::read_to_string(sha_marker).is_ok_and(|saved| saved.trim() == expected_sha)
}

fn sidecar_path(base: &Path, suffix: &str) -> PathBuf {
    let mut os = base.as_os_str().to_os_string();
    os.push(suffix);
    PathBuf::from(os)
}

fn log_download(
    out: &mut dyn PrepLogger,
    reference: &ActionReference,
    info: &ActionDownloadInfo,
) -> Result<(), PrepareActionError> {
    if let Some(details) = &info.package_details {
        out.output(&format!(
            "##[group]Download immutable action package '{}@{}'",
            reference.name_with_owner, reference.git_ref
        ))?;
        out.output(&format!(
            "Version: {}",
            details.version.as_deref().unwrap_or_default()
        ))?;
        out.output(&format!(
            "Digest: {}",
            details.manifest_digest.as_deref().unwrap_or_default()
        ))?;
        out.output(&format!("Source commit SHA: {}", info.resolved_sha))?;
        out.output("##[endgroup]")?;
    } else {
        out.output(&format!(
            "Download action repository '{}@{}' (SHA:{})",
            reference.name_with_owner, reference.git_ref, info.resolved_sha
        ))?;
    }
    Ok(())
}

/// Loads an action directory and manifest for `reference`.
///
/// # Errors
///
/// Fails when `reference` cannot be resolved or no valid manifest or Dockerfile exists.
pub fn load_action(
    store: &mut ActionStore,
    reference: &StepReference,
    workspace: &Path,
) -> Result<LoadedAction, String> {
    match reference {
        StepReference::ContainerRegistry { image } => {
            let img = image
                .as_deref()
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "Container action image cannot be empty".to_owned())?;
            Ok(LoadedAction {
                action_dir: workspace.to_path_buf(),
                manifest: synthetic_docker_manifest(&format!("docker://{img}")),
                origin: None,
                is_local: false,
            })
        }
        StepReference::Repository {
            repository_type: Some(kind),
            path,
            ..
        } if kind.eq_ignore_ascii_case("self") => {
            load_local_action(store, workspace, path.as_deref().unwrap_or_default())
        }
        StepReference::Repository {
            server,
            name,
            git_ref,
            path,
            ..
        } => {
            let present = |text: &Option<String>| text.clone().filter(|text| !text.is_empty());
            let origin = ActionReference {
                server: server.clone(),
                name_with_owner: present(name)
                    .ok_or_else(|| "Repository action is missing name".to_owned())?,
                git_ref: present(git_ref)
                    .ok_or_else(|| "Repository action is missing ref".to_owned())?,
                path: present(path),
            };
            load_remote_action(store, origin)
        }
        StepReference::Script => Err("Cannot load action manifest for a script step".to_owned()),
    }
}

fn load_local_action(
    store: &ActionStore,
    workspace: &Path,
    rel: &str,
) -> Result<LoadedAction, String> {
    // The job can start any program in that place itself, so the path may
    // lead out of the workspace. The steps before can change the action, so it
    // is read each time.
    let dir = workspace.join(rel.replace('\\', "/"));
    let dir: PathBuf = dir.components().collect();
    let manifest = parse_manifest_from_dir(&dir, store.self_repository.gitea().is_some())?;
    Ok(LoadedAction {
        action_dir: dir,
        manifest,
        origin: None,
        is_local: true,
    })
}

fn load_remote_action(
    store: &mut ActionStore,
    origin: ActionReference,
) -> Result<LoadedAction, String> {
    let repo_dir = repo_dest(&store.actions_dir, &origin)?;
    let action_dir = match origin.path.as_deref() {
        Some(rel) => join_safe_rel(&repo_dir, rel)?,
        None => repo_dir,
    };
    let manifest = load_or_parse_manifest(&action_dir, store)?;
    Ok(LoadedAction {
        action_dir,
        manifest,
        origin: Some(origin),
        is_local: false,
    })
}

fn load_or_parse_manifest(
    action_dir: &Path,
    store: &mut ActionStore,
) -> Result<ActionManifest, String> {
    if let Some(manifest) = store.manifests.get(action_dir) {
        return Ok(manifest.clone());
    }
    let is_gitea = store.self_repository.gitea().is_some();
    let manifest = parse_manifest_from_dir(action_dir, is_gitea)?;
    let manifests = &mut store.manifests;
    manifests.insert(action_dir.to_path_buf(), manifest.clone());
    Ok(manifest)
}

fn parse_manifest_from_dir(action_dir: &Path, is_gitea: bool) -> Result<ActionManifest, String> {
    let parse = if is_gitea {
        parse_gitea_action_manifest
    } else {
        parse_action_manifest
    };
    for candidate in ["action.yml", "action.yaml"] {
        let path = action_dir.join(candidate);
        if path.is_file() {
            let contents =
                fs::read(&path).map_err(|e| format!("Failed to read {}: {e}", path.display()))?;
            return parse(&file_text(&contents), None)
                .map_err(|e| format!("Failed to load {candidate}: {e}"));
        }
    }
    for dockerfile in ["Dockerfile", "dockerfile"] {
        if action_dir.join(dockerfile).is_file() {
            return Ok(synthetic_docker_manifest(dockerfile));
        }
    }
    Err(format!(
        "Can't find 'action.yml', 'action.yaml' or 'Dockerfile' under '{}'. Did you forget to run actions/checkout before running your local action?",
        action_dir.display()
    ))
}

fn synthetic_docker_manifest(image: &str) -> ActionManifest {
    ActionManifest {
        name: String::new(),
        description: String::new(),
        inputs: Vec::new(),
        outputs: None,
        runs: ActionRuns::Docker(DockerRuns {
            image: image.to_owned(),
            entrypoint: None,
            args: None,
            env: None,
            pre_entrypoint: None,
            pre_if: "always()".to_owned(),
            post_entrypoint: None,
            post_if: "always()".to_owned(),
        }),
    }
}

fn collect_remote_steps(
    steps: &[Step],
    display_names: &[StepDisplayName],
) -> Result<Vec<PendingRepoRef>, PrepareActionError> {
    let mut out = Vec::new();
    for (idx, step) in steps.iter().enumerate() {
        let display = display_names.get(idx).map_or_else(
            || StepDisplayName::new(step).name().to_owned(),
            |d| d.name().to_owned(),
        );
        out.extend(to_pending(step, display).map_err(PrepareActionError::Step)?);
    }
    Ok(out)
}

/// Adds the actions that the composite action `parent` uses in `steps`.
fn collect_composite_uses(
    store: &mut ActionStore,
    parent: &ActionReference,
    steps: &[openrunner_template::CompositeStep],
    out: &mut Vec<PendingRepoRef>,
) -> Result<(), String> {
    for cstep in steps {
        let CompositeStepKind::Uses { uses, .. } = &cstep.kind else {
            continue;
        };
        store.note_image(uses);
        let Some(reference) = store.remote_use(uses, Some(parent))? else {
            continue;
        };
        let note = self_repository::path_of(uses).map(|_| self_repository::note(&reference));
        out.push(PendingRepoRef::nested(reference, note));
    }
    Ok(())
}

fn synthetic_repo_step(reference: &ActionReference) -> Step {
    Step {
        id: String::new(),
        name: None,
        context_name: None,
        environment: None,
        inputs: None,
        condition: "success()".to_owned(),
        continue_on_error: None,
        timeout_in_minutes: None,
        background: false,
        display_name: None,
        display_name_token: None,
        reference: self_repository::remote(reference.clone()),
    }
}

/// Whether `uses` names an image or an action in the workspace.
fn is_image_or_local(uses: &str) -> bool {
    uses.starts_with("docker://") || uses.starts_with("./") || uses.starts_with(".\\")
}

/// Parses a `uses:` string from a composite step that names an action of a repository.
///
/// # Errors
///
/// Fails when a repository `uses:` string is malformed.
fn parse_uses_reference(uses: &str) -> Result<ActionReference, String> {
    let Some((target, git_ref)) = uses.split_once('@') else {
        return Err(format!(
            "Expected format '{{owner}}/{{repo}}[/@{{ref}}]': {uses}"
        ));
    };
    let clean = target.replace('\\', "/");
    let parts: Vec<&str> = clean.split('/').filter(|s| !s.is_empty()).collect();
    if parts.len() < 2 || git_ref.is_empty() {
        return Err(format!("Invalid uses reference '{uses}'"));
    }
    let name_with_owner = format!("{}/{}", parts[0], parts[1]);
    let path = (parts.len() > 2).then(|| parts[2..].join("/"));
    Ok(ActionReference {
        server: None,
        name_with_owner,
        git_ref: git_ref.to_owned(),
        path,
    })
}

fn to_pending(step: &Step, display_name: String) -> Result<Option<PendingRepoRef>, String> {
    let StepReference::Repository {
        server,
        name,
        git_ref,
        repository_type,
        path,
    } = &step.reference
    else {
        return Ok(None);
    };
    if let Some(repo_type) = repository_type {
        if repo_type.eq_ignore_ascii_case("self") {
            return Ok(None);
        }
        if self_repository::is_type(repo_type) {
            return Err(self_repository::UNRESOLVED.to_owned());
        }
        if !repo_type.eq_ignore_ascii_case("GitHub") {
            return Err(format!("Unsupported action repository type '{repo_type}'"));
        }
    }
    let Some(name) = name.clone().filter(|s| !s.is_empty()) else {
        return Err("Action repository reference is missing name".to_owned());
    };
    let Some(git_ref) = git_ref.clone().filter(|s| !s.is_empty()) else {
        return Err(format!("Action '{name}' is missing git ref"));
    };
    let reference = ActionReference {
        server: server.clone(),
        name_with_owner: name,
        git_ref,
        path: path.clone(),
    };
    Ok(Some(PendingRepoRef {
        lookup_key: lookup_key(&reference),
        reference,
        step: step.clone(),
        display_name,
        note: None,
    }))
}

fn launch_access_token(body: &JobBody) -> Result<Secret, PrepareActionError> {
    let conn = script::system_connection(body)
        .map_err(|e| PrepareActionError::Step(e.error().unwrap_or_default()))?;
    conn.parameters
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("AccessToken"))
        .map(|(_, v)| v.clone())
        .ok_or_else(|| PrepareActionError::Step("Missing AccessToken for Launch".to_owned()))
}

/// The directory of the repository of `reference`. The repositories of a named
/// server have one of their own, because another server can have the same names.
fn repo_dest(actions_dir: &Path, reference: &ActionReference) -> Result<PathBuf, String> {
    let server = reference
        .server
        .as_deref()
        .map(gitea_uses::server_directory);
    let base = server.map_or_else(|| actions_dir.to_path_buf(), |dir| actions_dir.join(dir));
    let base = join_safe_rel(&base, &reference.name_with_owner)?;
    join_safe_rel(&base, &reference.git_ref)
}

fn join_safe_rel(base: &Path, raw: &str) -> Result<PathBuf, String> {
    let normalized = raw.replace('\\', "/");
    let trimmed = normalized.trim_start_matches("./");
    if trimmed.is_empty() || trimmed == "." {
        return Ok(base.to_path_buf());
    }
    let mut path = base.to_path_buf();
    let mut pushed = false;
    for comp in Path::new(trimmed).components() {
        match comp {
            Component::Normal(part) => {
                path.push(part);
                pushed = true;
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(format!("Invalid action path component in '{raw}'"));
            }
        }
    }
    if !pushed {
        return Err(format!("Invalid empty action path '{raw}'"));
    }
    Ok(path)
}

#[cfg(test)]
#[path = "actions_tests.rs"]
pub(crate) mod tests;
