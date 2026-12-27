//! Reads a workflow with one job, which a server sends as the task of a
//! registration, into the template tokens of the job and its steps.
//!
//! The server read the workflow before, so a key that is not known is passed
//! over. A value of `env`, `with` or `outputs` is the text that is written.

use std::collections::HashSet;

use openrunner_expr::{Function, parse as parse_expr};
use openrunner_protocol::job_message::{Token, TokenValue};

use crate::manifest::{
    ExprRule, coerce_literal_to_string, default_id_segment, err, expect_mapping, parse_scalar,
    parse_string_mapping, parse_string_token,
};
use crate::yaml::{ManifestError, Reading, parse_yaml_as};

/// The contexts of a workflow; one that has no value where it is read fails
/// there.
const CONTEXTS: &[&str] = &[
    "github", "gitea", "forgejo", "forge", "needs", "strategy", "matrix", "secrets", "vars",
    "inputs", "steps", "job", "runner", "env",
];
/// A status function is read everywhere. Outside a condition it fails the part
/// that uses it, not the whole job.
const VALUE: ExprRule = ExprRule {
    contexts: CONTEXTS,
    functions: &[
        Function::Always,
        Function::Failure,
        Function::Cancelled,
        Function::Success,
        Function::HashFiles,
    ],
    allow_insert: false,
};
const PAIRS: ExprRule = ExprRule {
    allow_insert: true,
    ..VALUE
};
const NO_STATUS: &[Function] = &[Function::HashFiles];

/// The keys of a job container that are read.
const CONTAINER_KEYS: &[&str] = &["image", "env", "ports", "volumes", "options", "credentials"];
/// The further keys of a service container.
const SERVICE_KEYS: &[&str] = &["entrypoint", "command", "cmd"];

/// The values of `cache-mode`.
pub const CACHE_MODES: [&str; 4] = ["read", "write", "write-only", "none"];

/// The condition of a job or a step that names none.
const SUCCESS: &str = "success()";

/// An input that the workflow declares for one of its triggers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkflowInput {
    pub name: String,
    pub input_type: InputType,
    /// The default as it is written, if there is one.
    pub default: Option<String>,
}

/// What the value of an input is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputType {
    Boolean,
    Number,
    /// A text, or one of the types whose value is one.
    Text,
}

/// The job of a workflow.
#[derive(Clone, Debug, PartialEq)]
pub struct WorkflowJob {
    /// The name of the workflow, if it has one.
    pub workflow: Option<String>,
    /// The inputs that a person gives when they start the workflow by hand.
    pub dispatch_inputs: Vec<WorkflowInput>,
    /// The inputs that a workflow which calls this one gives.
    pub call_inputs: Vec<WorkflowInput>,
    /// The names in `runs-on`: the labels, then the group.
    pub runs_on: Vec<String>,
    /// The key of the job below `jobs`.
    pub id: String,
    /// The name; the id when the job has none.
    pub name: Token,
    /// The expression that decides whether the job runs.
    pub condition: String,
    pub steps: Vec<WorkflowStep>,
    /// The `env` of the workflow, then the one of the job.
    pub env: Vec<Token>,
    /// The `run` defaults of the workflow and the job; a key of the job wins.
    pub defaults_run: Option<Token>,
    pub container: Option<Token>,
    pub services: Option<Token>,
    pub outputs: Option<Token>,
    /// The `strategy`, whose booleans and numbers keep their types.
    pub strategy: Option<Token>,
    pub timeout_minutes: Option<Token>,
    pub continue_on_error: Option<Token>,
    /// What the job may do with dependency caches, one of [`CACHE_MODES`].
    pub cache_mode: Option<String>,
}

/// One step of the job.
#[derive(Clone, Debug, PartialEq)]
pub struct WorkflowStep {
    /// The id under which the `steps` context has it; one that starts with
    /// `__` when the step names none.
    pub id: String,
    pub name: Option<Token>,
    /// The expression that decides whether the step runs.
    pub condition: String,
    pub env: Option<Token>,
    pub continue_on_error: Option<Token>,
    pub timeout_minutes: Option<Token>,
    pub kind: WorkflowStepKind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum WorkflowStepKind {
    Run {
        script: Token,
        shell: Option<Token>,
        working_directory: Option<Token>,
    },
    Uses {
        uses: String,
        with: Option<Token>,
    },
}

/// Reads the one job of `yaml`.
///
/// # Errors
///
/// Fails when the YAML cannot be read or is over a limit, when it holds no
/// job or several, and when a part of the job cannot be read.
pub fn parse_workflow_job(yaml: &str) -> Result<WorkflowJob, ManifestError> {
    let root = parse_yaml_as(yaml, reading(true))?;
    let workflow = Fields::of(&root, "workflow")?;
    let (id, job) = only_job(workflow.get("jobs"))?;
    let job = Fields::of(job, &format!("jobs.{id}"))?;
    if job.get("uses").is_some() {
        return Err(err(format!(
            "the job '{id}' calls another workflow, which the server has to do"
        )));
    }
    let own = own_parts(id, &job)?;
    Ok(WorkflowJob {
        strategy: strategy(yaml)?,
        runs_on: runs_on(job.get("runs-on"))?,
        ..with_workflow(own, &workflow, &job)?
    })
}

/// `own` with what the job has from the workflow around it.
fn with_workflow(
    own: WorkflowJob,
    workflow: &Fields<'_>,
    job: &Fields<'_>,
) -> Result<WorkflowJob, ManifestError> {
    let env = [workflow.get("env"), job.get("env")];
    let env = env.into_iter().flatten().map(|env| pairs(env, "env"));
    let cache_mode = cache_mode(workflow)?;
    Ok(WorkflowJob {
        cache_mode: own.cache_mode.or(cache_mode),
        workflow: workflow.text("name")?,
        dispatch_inputs: inputs(workflow.get("on"), "workflow_dispatch")?,
        call_inputs: inputs(workflow.get("on"), "workflow_call")?,
        env: env.collect::<Result<_, _>>()?,
        defaults_run: defaults_run(workflow.get("defaults"), job.get("defaults"))?,
        ..own
    })
}

/// How the workflow is read: with each boolean and number as it is written,
/// or as a value of its type.
fn reading(as_written: bool) -> Reading {
    Reading {
        file_id: None,
        no_positions: true,
        as_written,
        aliases: true,
    }
}

/// The parts of the job that need nothing from the workflow around it.
fn own_parts(id: String, job: &Fields<'_>) -> Result<WorkflowJob, ManifestError> {
    let outputs = job.get("outputs");
    Ok(WorkflowJob {
        workflow: None,
        dispatch_inputs: Vec::new(),
        call_inputs: Vec::new(),
        runs_on: Vec::new(),
        name: job_name(&id, job)?,
        id,
        condition: condition(job.get("if"))?,
        steps: steps(job.get("steps"))?,
        env: Vec::new(),
        defaults_run: None,
        container: job.get("container").map(container).transpose()?,
        services: job.get("services").map(services).transpose()?,
        outputs: outputs.map(|token| pairs(token, "outputs")).transpose()?,
        strategy: None,
        timeout_minutes: job.get("timeout-minutes").map(number).transpose()?,
        continue_on_error: job.get("continue-on-error").map(boolean).transpose()?,
        cache_mode: cache_mode(job)?,
    })
}

/// The name of the job; without one it is called by its `id`.
fn job_name(id: &str, job: &Fields<'_>) -> Result<Token, ManifestError> {
    match job.get("name") {
        Some(name) => parse_string_token(name, VALUE, false, "name"),
        None => Ok(Token::new(TokenValue::String(id.to_owned()))),
    }
}

/// The `cache-mode` in `fields`; an empty one is missing.
fn cache_mode(fields: &Fields<'_>) -> Result<Option<String>, ManifestError> {
    let mode = fields.text("cache-mode")?.filter(|mode| !mode.is_empty());
    if let Some(mode) = &mode
        && !CACHE_MODES.contains(&mode.as_str())
    {
        return Err(err(format!(
            "cache-mode: '{mode}' is not read, write, write-only or none"
        )));
    }
    Ok(mode)
}

/// The members of a mapping. A key that is written twice is refused; a
/// member without a value is missing.
struct Fields<'a>(Vec<(String, &'a Token)>);

impl<'a> Fields<'a> {
    fn of(token: &'a Token, what: &str) -> Result<Self, ManifestError> {
        let mut seen = HashSet::new();
        let mut fields = Vec::new();
        for (key, value) in expect_mapping(token, what)? {
            let key = coerce_literal_to_string(&key.value, what)?;
            if !seen.insert(key.clone()) {
                return Err(err(format!("'{key}' is already defined in '{what}'")));
            }
            fields.push((key, value));
        }
        Ok(Self(fields))
    }

    fn get(&self, name: &str) -> Option<&'a Token> {
        let mut fields = self.0.iter();
        let found = fields.find(|(key, _)| key == name).map(|(_, value)| *value);
        found.filter(|value| value.value != TokenValue::Null)
    }

    /// The text of the member `name`, as it is written.
    fn text(&self, name: &str) -> Result<Option<String>, ManifestError> {
        self.get(name)
            .map(|value| coerce_literal_to_string(&value.value, name))
            .transpose()
    }
}

fn runs_on(token: Option<&Token>) -> Result<Vec<String>, ManifestError> {
    let Some(token) = token else {
        return Ok(Vec::new());
    };
    if !matches!(token.value, TokenValue::Mapping(_)) {
        return Ok(names(token));
    }
    let fields = Fields::of(token, "runs-on")?;
    let mut found = fields.get("labels").map_or_default(names);
    found.extend(fields.get("group").and_then(name));
    Ok(found)
}

/// One name or a list of names; none when a part of it is no name.
fn names(token: &Token) -> Vec<String> {
    let found: Option<_> = match &token.value {
        TokenValue::Sequence(items) => items.iter().map(name).collect(),
        _ => name(token).map(|name| vec![name]),
    };
    found.unwrap_or_default()
}

fn name(token: &Token) -> Option<String> {
    coerce_literal_to_string(&token.value, "runs-on").ok()
}

/// The inputs of `trigger` in the triggers `on`.
fn inputs(on: Option<&Token>, trigger: &str) -> Result<Vec<WorkflowInput>, ManifestError> {
    let member = |token: Option<&Token>, name: &str| match token {
        Some(token) if matches!(token.value, TokenValue::Mapping(_)) => {
            Ok(Fields::of(token, name)?.get(name).cloned())
        }
        _ => Ok::<_, ManifestError>(None),
    };
    let trigger = member(on, trigger)?;
    let Some(inputs) = member(trigger.as_ref(), "inputs")? else {
        return Ok(Vec::new());
    };
    let inputs = Fields::of(&inputs, "inputs")?.0;
    let read = |(name, input)| workflow_input(name, input);
    inputs.into_iter().map(read).collect()
}

fn workflow_input(name: String, input: &Token) -> Result<WorkflowInput, ManifestError> {
    let fields = match input.value {
        TokenValue::Null => Fields(Vec::new()),
        _ => Fields::of(input, &name)?,
    };
    Ok(WorkflowInput {
        name,
        input_type: match fields.text("type")?.as_deref() {
            Some("boolean") => InputType::Boolean,
            Some("number") => InputType::Number,
            _ => InputType::Text,
        },
        default: fields.text("default")?,
    })
}

fn only_job(jobs: Option<&Token>) -> Result<(String, &Token), ManifestError> {
    let Some(jobs) = jobs else {
        return Err(err("the workflow holds no job"));
    };
    let mut jobs = Fields::of(jobs, "jobs")?.0;
    match (jobs.pop(), jobs.len()) {
        (Some((id, job)), 0) => Ok((id, job)),
        (None, _) => Err(err("the workflow holds no job")),
        (Some(_), others) => Err(err(format!(
            "the workflow holds {} jobs, but a task has one",
            others + 1
        ))),
    }
}

/// The `strategy` of the job in `yaml`, with typed values.
fn strategy(yaml: &str) -> Result<Option<Token>, ManifestError> {
    let root = parse_yaml_as(yaml, reading(false))?;
    let workflow = Fields::of(&root, "workflow")?;
    let (id, job) = only_job(workflow.get("jobs"))?;
    let job = Fields::of(job, &id)?;
    job.get("strategy").map(deep).transpose()
}

fn steps(token: Option<&Token>) -> Result<Vec<WorkflowStep>, ManifestError> {
    let Some(token) = token else {
        return Ok(Vec::new());
    };
    let TokenValue::Sequence(items) = &token.value else {
        return Err(err("expected sequence for 'steps'"));
    };
    let mut steps = items.iter().map(step).collect::<Result<Vec<_>, _>>()?;
    let given = steps.iter().filter(|step| !step.id.is_empty());
    let mut seen: HashSet<String> = given.map(|step| step.id.to_ascii_lowercase()).collect();
    for step in steps.iter_mut().filter(|step| step.id.is_empty()) {
        let uses = match &step.kind {
            WorkflowStepKind::Uses { uses, .. } => Some(uses.as_str()),
            WorkflowStepKind::Run { .. } => None,
        };
        let base = format!("__{}", default_id_segment(uses));
        let later = (2_u32..).map(|number| format!("{base}_{number}"));
        let mut candidates = std::iter::once(base.clone()).chain(later);
        let free = candidates.find(|id| seen.insert(id.to_ascii_lowercase()));
        step.id = free.unwrap_or(base);
    }
    Ok(steps)
}

fn step(token: &Token) -> Result<WorkflowStep, ManifestError> {
    let fields = Fields::of(token, "steps item")?;
    let text = |name: &str| {
        let value = fields.get(name);
        value
            .map(|value| parse_string_token(value, VALUE, false, name))
            .transpose()
    };
    let id = fields
        .get("id")
        .map(|id| coerce_literal_to_string(&id.value, "id"))
        .transpose()?;
    Ok(WorkflowStep {
        id: id.unwrap_or_default(),
        name: text("name")?.filter(|name| !is_empty(name)),
        condition: condition(fields.get("if"))?,
        env: fields.get("env").map(|env| pairs(env, "env")).transpose()?,
        continue_on_error: fields.get("continue-on-error").map(boolean).transpose()?,
        timeout_minutes: fields.get("timeout-minutes").map(number).transpose()?,
        kind: kind(&fields, text)?,
    })
}

fn kind(
    fields: &Fields<'_>,
    text: impl Fn(&str) -> Result<Option<Token>, ManifestError>,
) -> Result<WorkflowStepKind, ManifestError> {
    let script = text("run")?.filter(|script| !is_empty(script));
    let uses = fields
        .get("uses")
        .map(|uses| coerce_literal_to_string(&uses.value, "uses"))
        .transpose()?
        .filter(|uses| !uses.is_empty());
    match (script, uses) {
        (Some(script), None) => Ok(WorkflowStepKind::Run {
            script,
            shell: text("shell")?,
            working_directory: text("working-directory")?,
        }),
        (None, Some(uses)) => Ok(WorkflowStepKind::Uses {
            uses,
            with: fields
                .get("with")
                .map(|with| pairs(with, "with"))
                .transpose()?,
        }),
        (Some(_), Some(_)) => Err(err("a step cannot have both 'run' and 'uses'")),
        (None, None) => Err(err("a step needs 'run' or 'uses'")),
    }
}

fn is_empty(token: &Token) -> bool {
    matches!(&token.value, TokenValue::String(text) if text.is_empty())
}

/// The text of an `if`, with or without `${{ }}`. One that asks for no
/// status holds only while nothing failed.
fn condition(token: Option<&Token>) -> Result<String, ManifestError> {
    let Some(token) = token else {
        return Ok(SUCCESS.to_owned());
    };
    let text = match parse_scalar(token, VALUE)?.value {
        TokenValue::Expression(text) => text,
        value => coerce_literal_to_string(&value, "if")?,
    };
    if text.trim().is_empty() {
        return Ok(SUCCESS.to_owned());
    }
    parse_expr(&text, CONTEXTS, VALUE.functions)
        .map_err(|error| err(format!("invalid 'if' expression: {error}")))?;
    // Without the status functions the text can be read only when it has none.
    if parse_expr(&text, CONTEXTS, NO_STATUS).is_ok() {
        return Ok(format!("{SUCCESS} && ({text})"));
    }
    Ok(text)
}

/// A mapping of texts, or an expression that gives one.
fn pairs(token: &Token, what: &str) -> Result<Token, ManifestError> {
    let parsed = parse_scalar(token, VALUE)?;
    if matches!(parsed.value, TokenValue::Expression(_)) {
        return Ok(parsed);
    }
    parse_string_mapping(token, PAIRS, what)
}

/// The `run` defaults: a member of `job` wins over the one of `workflow`.
fn defaults_run(
    workflow: Option<&Token>,
    job: Option<&Token>,
) -> Result<Option<Token>, ManifestError> {
    let mut members: Vec<(Token, Token)> = Vec::new();
    for defaults in [workflow, job].into_iter().flatten() {
        let defaults = Fields::of(defaults, "defaults")?;
        let Some(run) = defaults.get("run") else {
            continue;
        };
        let fields = Fields::of(run, "defaults.run")?;
        for name in ["shell", "working-directory"] {
            let Some(value) = fields.get(name) else {
                continue;
            };
            let value = parse_string_token(value, VALUE, false, name)?;
            if is_empty(&value) {
                continue;
            }
            let key = Token::new(TokenValue::String(name.to_owned()));
            members.retain(|(known, _)| *known != key);
            members.push((key, value));
        }
    }
    let given = !members.is_empty();
    Ok(given.then(|| Token::new(TokenValue::Mapping(members))))
}

fn container(token: &Token) -> Result<Token, ManifestError> {
    let known = |key: &str| CONTAINER_KEYS.contains(&key);
    Ok(with_keys(deep(token)?, known))
}

fn services(token: &Token) -> Result<Token, ManifestError> {
    let known = |key: &str| CONTAINER_KEYS.contains(&key) || SERVICE_KEYS.contains(&key);
    let mut services = deep(token)?;
    if let TokenValue::Mapping(members) = services.value {
        let read = |(id, service)| (id, with_keys(service, known));
        services.value = TokenValue::Mapping(members.into_iter().map(read).collect());
    }
    Ok(services)
}

/// `container` without the members that have no value and the ones that are
/// not `known`.
fn with_keys(mut container: Token, known: impl Fn(&str) -> bool) -> Token {
    if let TokenValue::Mapping(members) = &mut container.value {
        members.retain(|(key, value)| {
            let read = !matches!(&key.value, TokenValue::String(key) if !known(key));
            read && value.value != TokenValue::Null
        });
    }
    container
}

/// `token` with the expressions in every text of it read.
fn deep(token: &Token) -> Result<Token, ManifestError> {
    let value = match &token.value {
        TokenValue::Sequence(items) => {
            TokenValue::Sequence(items.iter().map(deep).collect::<Result<_, _>>()?)
        }
        TokenValue::Mapping(members) => {
            let read =
                |(key, value): &(Token, Token)| Ok((parse_scalar(key, PAIRS)?, deep(value)?));
            TokenValue::Mapping(members.iter().map(read).collect::<Result<_, _>>()?)
        }
        _ => return parse_scalar(token, VALUE),
    };
    Ok(Token {
        value,
        position: token.position,
    })
}

fn boolean(token: &Token) -> Result<Token, ManifestError> {
    let mut parsed = parse_scalar(token, VALUE)?;
    if let TokenValue::String(text) = &parsed.value {
        parsed.value = match text.as_str() {
            "" => TokenValue::Null,
            "true" | "True" | "TRUE" => TokenValue::Boolean(true),
            "false" | "False" | "FALSE" => TokenValue::Boolean(false),
            _ => return Err(err("expected a boolean for 'continue-on-error'")),
        };
    }
    Ok(parsed)
}

fn number(token: &Token) -> Result<Token, ManifestError> {
    let mut parsed = parse_scalar(token, VALUE)?;
    if let TokenValue::String(text) = &parsed.value {
        parsed.value = match text.parse::<f64>() {
            _ if text.is_empty() => TokenValue::Null,
            Ok(number) if number.is_finite() => TokenValue::Number(number),
            _ => return Err(err("expected a number for 'timeout-minutes'")),
        };
    }
    Ok(parsed)
}

#[cfg(test)]
#[path = "workflow_tests.rs"]
mod tests;
