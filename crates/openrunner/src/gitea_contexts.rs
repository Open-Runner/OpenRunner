//! The contexts, the secrets and the service addresses of the task of a Gitea
//! server, in the form in which a job body holds them.

use std::collections::BTreeMap;

use openrunner_protocol::gitea::{Identity, Need, ServerType, SummaryPlace, Task, TaskResult};
use openrunner_protocol::github::Secret;
use openrunner_protocol::job_message::{ContextData, Endpoint, Token, TokenValue, VariableValue};
use openrunner_template::{InputType, WorkflowInput};
use serde_json::{Map, Value};

use crate::action_exec::{PIPELINES_URL, RESULTS_URL};
use crate::contexts::{GITHUB_TOKEN, RUNNER_ENVIRONMENT};
use crate::gitea_actions::{DEFAULT_SERVER, REPORTED_SERVER};
use crate::gitea_job::{self, GiteaJob, JobError};
use crate::script::{ACCESS_TOKEN, ID_TOKEN_ACCESS, ID_TOKEN_URL, SYSTEM_CONNECTION};
use crate::setup::SERVICE_COMMAND;

/// The members of the task context that become the `github` context. The
/// others, such as the tokens of the services, stay out of it.
const GITHUB_KEYS: [&str; 27] = [
    "run_id",
    "run_number",
    "run_attempt",
    "actor",
    "actor_id",
    "triggering_actor",
    "repository",
    "repository_id",
    "repository_owner",
    "repository_owner_id",
    "repositoryUrl",
    "event_name",
    "sha",
    "ref",
    "ref_name",
    "ref_type",
    "ref_protected",
    "head_ref",
    "base_ref",
    "job",
    "job_name",
    "retention_days",
    "secret_source",
    "workflow",
    "workflow_ref",
    "workflow_sha",
    "event",
];

/// The member that tells how a called workflow was started.
const WORKFLOW_CALL: &str = "gitea_workflow_call";

type Pairs = Vec<(String, Option<ContextData>)>;

/// The job of `task`, which the server of the kind `server_type` at
/// `server_url` sent.
///
/// # Errors
///
/// Fails when the workflow of the task cannot be read, or when its matrix is
/// not the one combination of this job.
pub fn job_of(
    task: &Task,
    server_type: ServerType,
    server_url: &str,
) -> Result<GiteaJob, JobError> {
    let mut job = gitea_job::translate(&task.workflow, server_url)?;
    let matrix = matrix(job.strategy.as_ref())?;
    let context = restored(&task.context);
    let github = github(&context, job.workflow.as_deref(), server_url);
    let inputs = match server_type {
        ServerType::Forgejo if text(&context, "event_name") == "workflow_call" => {
            job.call_inputs.iter().map(call_input).collect()
        }
        _ => inputs(&task.context, &context, &job.dispatch_inputs),
    };
    let strategy = strategy(job.strategy.as_ref(), !matrix.is_empty());
    let vars = task.vars.iter().map(|(name, value)| pair(name, value));
    let body = &mut job.body;
    body.server = Some(server_type);
    body.context_data = [
        ("github", github),
        ("inputs", inputs),
        ("job", Pairs::new()),
        ("matrix", matrix),
        ("needs", needs(&task.needs)),
        ("strategy", strategy),
        ("vars", vars.collect()),
    ]
    .map(|(name, pairs)| (name.to_owned(), Some(ContextData::Dictionary(pairs))))
    .into();
    body.variables = variables(task, server_type);
    body.endpoints = vec![connection(task, server_type, server_url)];
    if server_type == ServerType::Forgejo {
        // The first ones, so that the workflow can give them another value.
        body.environment_variables.insert(0, token_variables());
    }
    body.environment_variables
        .push(marks(&task.context, server_type));
    Ok(job)
}

fn pair(name: &str, value: &str) -> (String, Option<ContextData>) {
    (name.to_owned(), Some(ContextData::String(value.to_owned())))
}

/// `value` as context data; none for null.
fn data(value: &Value) -> Option<ContextData> {
    Some(match value {
        Value::Null => return None,
        Value::Bool(value) => ContextData::Boolean(*value),
        Value::Number(value) => ContextData::Number(value.as_f64()?),
        Value::String(value) => ContextData::String(value.clone()),
        Value::Array(items) => ContextData::Array(items.iter().map(data).collect()),
        Value::Object(members) => ContextData::Dictionary(dictionary(members)),
    })
}

fn dictionary(members: &Map<String, Value>) -> Pairs {
    let members = members.iter();
    members
        .map(|(key, value)| (key.clone(), data(value)))
        .collect()
}

/// The text of the member `name`; empty when it is missing or no text.
pub(crate) fn text<'a>(context: &'a Map<String, Value>, name: &str) -> &'a str {
    context
        .get(name)
        .and_then(Value::as_str)
        .unwrap_or_default()
}

/// `context` with the event that started the workflow around a called one.
pub(crate) fn restored(context: &Map<String, Value>) -> Map<String, Value> {
    let mut context = context.clone();
    let Some(Value::Object(call)) = context.remove(WORKFLOW_CALL) else {
        return context;
    };
    let name = call.get("original_event_name").cloned();
    context.insert("event_name".to_owned(), name.unwrap_or_default());
    if let Some(Value::Object(event)) = context.get_mut("event") {
        match call.get("original_event_inputs") {
            Some(inputs) => event.insert("inputs".to_owned(), inputs.clone()),
            None => event.remove("inputs"),
        };
    }
    context
}

fn github(context: &Map<String, Value>, workflow: Option<&str>, server_url: &str) -> Pairs {
    let known = GITHUB_KEYS.iter().filter_map(|key| {
        let value = data(context.get(*key)?)?;
        Some(((*key).to_owned(), Some(value)))
    });
    let mut github: Pairs = known.collect();
    if let Some(workflow) = workflow.filter(|name| !name.is_empty()) {
        github.retain(|(key, _)| key != "workflow");
        github.push(pair("workflow", workflow));
    }
    github.push(pair("server_url", server_url));
    github.push(pair("api_url", &format!("{server_url}/api/v1")));
    github.push(pair("graphql_url", ""));
    github
}

/// The inputs of a called workflow, or those of a workflow that a person
/// started.
fn inputs(
    task: &Map<String, Value>,
    context: &Map<String, Value>,
    declared: &[WorkflowInput],
) -> Pairs {
    if let Some(call) = task.get(WORKFLOW_CALL) {
        let inputs = call.get("inputs").and_then(Value::as_object);
        return inputs.map_or_default(dictionary);
    }
    if text(context, "event_name") != "workflow_dispatch" {
        return Pairs::new();
    }
    let given = context.get("event").and_then(|event| event.get("inputs"));
    let read = |input: &WorkflowInput| {
        let given = given.and_then(|given| given.get(&input.name));
        (input.name.clone(), dispatch_input(input, given))
    };
    declared.iter().map(read).collect()
}

fn dispatch_input(input: &WorkflowInput, given: Option<&Value>) -> Option<ContextData> {
    let value = given.and_then(data);
    let default = input.default.as_deref().unwrap_or_default();
    if input.input_type != InputType::Boolean {
        return value.or_else(|| Some(ContextData::String(default.to_owned())));
    }
    match value {
        Some(ContextData::String(text)) if text == "true" => Some(ContextData::Boolean(true)),
        Some(ContextData::String(text)) if text == "false" => Some(ContextData::Boolean(false)),
        None => boolean(default).map(ContextData::Boolean),
        value => value,
    }
}

/// The value that the server wrote as the default of an input of a called
/// workflow. A text that is no value of the type stays a text.
fn call_input(input: &WorkflowInput) -> (String, Option<ContextData>) {
    let text = input.default.as_deref();
    let value = match input.input_type {
        InputType::Boolean => boolean(text.unwrap_or_default()).map(ContextData::Boolean),
        InputType::Number => {
            let number = text.and_then(|text| text.parse().ok());
            number.map(ContextData::Number)
        }
        InputType::Text => None,
    };
    let value = value.or_else(|| text.map(|text| ContextData::String(text.to_owned())));
    (input.name.clone(), value)
}

/// The boolean that a default is written as; an empty one is false.
fn boolean(text: &str) -> Option<bool> {
    match text {
        "1" | "t" | "T" | "TRUE" | "true" | "True" => Some(true),
        "" | "0" | "f" | "F" | "FALSE" | "false" | "False" => Some(false),
        _ => None,
    }
}

fn needs(needs: &BTreeMap<String, Need>) -> Pairs {
    let read = |(id, need): (&String, &Need)| {
        let outputs = need.outputs.iter().map(|(name, value)| pair(name, value));
        let outputs = ContextData::Dictionary(outputs.collect());
        let result = match need.result {
            TaskResult::Success => "success",
            TaskResult::Failure => "failure",
            TaskResult::Cancelled => "cancelled",
            TaskResult::Skipped => "skipped",
            TaskResult::Unspecified => "",
        };
        let need = vec![
            ("outputs".to_owned(), Some(outputs)),
            pair("result", result),
        ];
        (id.clone(), Some(ContextData::Dictionary(need)))
    };
    needs.iter().map(read).collect()
}

/// The member `name` of a mapping token.
fn member<'a>(token: Option<&'a Token>, name: &str) -> Option<&'a Token> {
    let TokenValue::Mapping(members) = &token?.value else {
        return None;
    };
    let is_name = |key: &Token| matches!(&key.value, TokenValue::String(key) if key == name);
    let found = members.iter().find(|(key, _)| is_name(key));
    found.map(|(_, value)| value)
}

/// The one combination in the matrix of `strategy`: each axis has one value.
fn matrix(strategy: Option<&Token>) -> Result<Pairs, JobError> {
    let Some(matrix) = member(strategy, "matrix") else {
        return Ok(Pairs::new());
    };
    let TokenValue::Mapping(axes) = &matrix.value else {
        return match matrix.value {
            TokenValue::Null => Ok(Pairs::new()),
            _ => Err(JobError::Matrix),
        };
    };
    let read = |(name, values): &(Token, Token)| {
        let (TokenValue::String(name), TokenValue::Sequence(values)) = (&name.value, &values.value)
        else {
            return Err(JobError::Matrix);
        };
        match values.as_slice() {
            [value] if name != "include" && name != "exclude" => Ok((name.clone(), plain(value)?)),
            _ => Err(JobError::Matrix),
        }
    };
    axes.iter().map(read).collect()
}

/// A token without expressions as context data.
fn plain(token: &Token) -> Result<Option<ContextData>, JobError> {
    Ok(Some(match &token.value {
        TokenValue::Null => return Ok(None),
        TokenValue::Boolean(value) => ContextData::Boolean(*value),
        TokenValue::Number(value) => ContextData::Number(*value),
        TokenValue::String(value) => ContextData::String(value.clone()),
        TokenValue::Sequence(items) => {
            ContextData::Array(items.iter().map(plain).collect::<Result<_, _>>()?)
        }
        TokenValue::Mapping(members) => {
            let read = |(key, value): &(Token, Token)| match plain(key)? {
                Some(ContextData::String(key)) => Ok((key, plain(value)?)),
                _ => Err(JobError::Matrix),
            };
            ContextData::Dictionary(members.iter().map(read).collect::<Result<_, _>>()?)
        }
        TokenValue::Expression(_) | TokenValue::Insert => return Err(JobError::Matrix),
    }))
}

/// The `strategy` context. A job of a matrix has the place that the server
/// wrote; without one it has neither `job-index` nor `job-total`.
fn strategy(strategy: Option<&Token>, has_matrix: bool) -> Pairs {
    let number = |name: &str| match member(strategy, name).map(|token| &token.value) {
        Some(TokenValue::Number(value)) => *value,
        _ => 0.0,
    };
    let fail_fast = member(strategy, "fail-fast").map(|token| &token.value);
    let fail_fast = fail_fast != Some(&TokenValue::Boolean(false));
    let mut limit = number("max-parallel");
    let (index, total) = if has_matrix {
        (number("job-index"), number("job-total"))
    } else {
        (0.0, 1.0)
    };
    let mut context = vec![(
        "fail-fast".to_owned(),
        Some(ContextData::Boolean(fail_fast)),
    )];
    let mut add = |name: &str, value| {
        context.push((name.to_owned(), Some(ContextData::Number(value))));
    };
    if total > 0.0 {
        add("job-index", index);
        add("job-total", total);
        if limit <= 0.0 || !has_matrix {
            limit = total;
        }
    }
    if limit > 0.0 {
        add("max-parallel", limit);
    }
    context
}

/// The token of the job, by which it reads and writes on the server.
fn job_token(task: &Task) -> &str {
    let secret = |name: &str| task.secrets.get(name).map(Secret::expose);
    let secrets = secret("GITEA_TOKEN").or_else(|| secret("GITHUB_TOKEN"));
    let given = secrets.filter(|token| !token.is_empty());
    given.unwrap_or_else(|| text(&task.context, "token"))
}

/// The member `name` of the task context that begins with the name of the
/// server.
fn own<'a>(task: &'a Task, server_type: ServerType, name: &str) -> &'a str {
    let server = server_type.prefix().to_ascii_lowercase();
    text(&task.context, &format!("{server}_{name}"))
}

fn variables(task: &Task, server_type: ServerType) -> Vec<(String, VariableValue)> {
    let plain = |name: &str, value: &str| {
        let value = VariableValue::Plain(value.to_owned());
        (name.to_owned(), value)
    };
    let token = VariableValue::Secret(Secret::new(job_token(task).to_owned()));
    let secrets = task.secrets.iter();
    let secrets = secrets.map(|(name, value)| (name.clone(), VariableValue::Secret(value.clone())));
    // A secret can have the name of a variable, so the variables come first.
    let own = [
        plain(RUNNER_ENVIRONMENT, "self-hosted"),
        plain(SERVICE_COMMAND, "true"),
        plain(
            DEFAULT_SERVER,
            own(task, server_type, "default_actions_url"),
        ),
        plain(REPORTED_SERVER, text(&task.context, "server_url")),
        (GITHUB_TOKEN.to_owned(), token),
    ];
    own.into_iter().chain(secrets).collect()
}

/// The services that the actions of the job call, with their tokens.
fn connection(task: &Task, server_type: ServerType, server_url: &str) -> Endpoint {
    let runtime = runtime_token(task, server_type);
    let mut parameters = vec![(ACCESS_TOKEN.to_owned(), Secret::new(runtime.to_owned()))];
    let mut data = vec![
        (
            PIPELINES_URL.to_owned(),
            format!("{server_url}/api/actions_pipeline/"),
        ),
        (RESULTS_URL.to_owned(), server_url.to_owned()),
    ];
    let id_token_url = text(&task.context, "actions_id_token_request_url");
    if !id_token_url.is_empty() {
        let token = text(&task.context, "actions_id_token_request_token");
        parameters.push((ID_TOKEN_ACCESS.to_owned(), Secret::new(token.to_owned())));
        data.push((ID_TOKEN_URL.to_owned(), id_token_url.to_owned()));
    }
    Endpoint {
        name: Some(SYSTEM_CONNECTION.to_owned()),
        url: Some(server_url.to_owned()),
        scheme: None,
        parameters,
        data,
    }
}

/// The variables that have the token of the job. They name its place, so the
/// token itself is not in the body a second time.
fn token_variables() -> Token {
    let variables = ["FORGEJO_TOKEN", "GITHUB_TOKEN"].map(|name| {
        let place = TokenValue::Expression("github.token".to_owned());
        (
            Token::new(TokenValue::String(name.to_owned())),
            Token::new(place),
        )
    });
    Token::new(TokenValue::Mapping(variables.into()))
}

/// The variables by which a workflow finds out where it runs; they win over
/// the `env` of the workflow.
fn marks(context: &Map<String, Value>, server_type: ServerType) -> Token {
    let own = |name: &str| format!("{}_{name}", server_type.prefix());
    let marks = [
        ("ACT".to_owned(), "true"),
        (own("ACTIONS"), "true"),
        (own("ACTIONS_RUNNER_VERSION"), env!("CARGO_PKG_VERSION")),
        (own("RUN_ID"), text(context, "run_id")),
    ];
    let marks = marks.iter().map(|(name, value)| (name.as_str(), *value));
    literals(marks.filter(|(_, value)| !value.is_empty()))
}

/// Environment variables without expressions.
pub fn literals<'a>(variables: impl IntoIterator<Item = (&'a str, &'a str)>) -> Token {
    let literal = |text: &str| Token::new(TokenValue::String(text.to_owned()));
    let variables = variables.into_iter();
    let variables = variables.map(|(name, value)| (literal(name), literal(value)));
    Token::new(TokenValue::Mapping(variables.collect()))
}

/// Where the summaries of the steps of `task`, which was given to `identity`,
/// go on a server with `capabilities`; none for one that takes no summaries.
#[must_use]
pub fn summary_place(
    task: &Task,
    server_type: ServerType,
    identity: &Identity,
    capabilities: Option<&str>,
) -> Option<SummaryPlace> {
    if server_type == ServerType::Forgejo {
        let identity = identity.clone();
        return Some(SummaryPlace::Task {
            identity,
            id: task.id,
        });
    }
    let token = Secret::new(runtime_token(task, server_type).to_owned());
    SummaryPlace::of(capabilities, text(&task.context, "run_id"), &token)
}

/// The token for the services that the actions of the job call.
fn runtime_token(task: &Task, server_type: ServerType) -> &str {
    match own(task, server_type, "runtime_token") {
        "" => job_token(task),
        token => token,
    }
}

#[cfg(test)]
#[path = "gitea_contexts_tests.rs"]
mod tests;
