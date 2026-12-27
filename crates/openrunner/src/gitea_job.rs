//! Turns the workflow that a Gitea server sends as a task into the job body
//! that the steps run from.

use std::str::Chars;

use openrunner_protocol::guid::{RandomError, new_guid};
use openrunner_protocol::job_message::{JobBody, Step, StepReference, Token, TokenValue};
use openrunner_template::{
    ManifestError, WorkflowInput, WorkflowJob, WorkflowStep, WorkflowStepKind, parse_workflow_job,
};
use openrunner_worker::containers::escape;

use crate::gitea_uses::{self, UsesError, leaves};
use crate::self_repository;

/// A task as a job. What is not part of a job body is beside it.
#[derive(Clone, Debug, PartialEq)]
pub struct GiteaJob {
    /// The name of the workflow, if it has one.
    pub workflow: Option<String>,
    pub dispatch_inputs: Vec<WorkflowInput>,
    pub call_inputs: Vec<WorkflowInput>,
    /// The names in `runs-on`.
    pub runs_on: Vec<String>,
    /// The key of the job in its workflow.
    pub id: String,
    pub name: Token,
    /// The expression that decides whether the job runs.
    pub condition: String,
    pub timeout_minutes: Option<Token>,
    pub continue_on_error: Option<Token>,
    pub strategy: Option<Token>,
    /// What the workflow lets the job do with dependency caches.
    pub cache_mode: Option<String>,
    /// The steps and the settings of the job, without variables, endpoints
    /// and contexts.
    pub body: JobBody,
}

/// Why a task gives no job.
#[derive(Debug, thiserror::Error)]
pub enum JobError {
    #[error("the workflow cannot be read: {0}")]
    Workflow(#[from] ManifestError),
    #[error(transparent)]
    Uses(#[from] UsesError),
    #[error("the 'cmd' of the service '{0}' has to be a list of texts without expressions")]
    List(String),
    #[error("the 'command' of the service '{0}' has a quote or a '\\' without an end")]
    Command(String),
    #[error("the matrix of the job is not one combination, which the server has to choose")]
    Matrix,
    #[error(transparent)]
    Random(#[from] RandomError),
}

/// Reads the one job of the workflow `yaml` that the server at `server_url`
/// sent.
///
/// # Errors
///
/// Fails when the workflow cannot be read, holds no job or several, or uses
/// what a job body cannot hold.
pub fn translate(yaml: &str, server_url: &str) -> Result<GiteaJob, JobError> {
    let WorkflowJob {
        workflow,
        dispatch_inputs,
        call_inputs,
        runs_on,
        id,
        name,
        condition,
        steps,
        env,
        defaults_run,
        container,
        services,
        outputs,
        strategy,
        timeout_minutes,
        continue_on_error,
        cache_mode,
    } = parse_workflow_job(yaml)?;
    let defaults = defaults_run.map(|run| mapping([("run", Some(run))]));
    let steps = steps.into_iter().map(|parts| step(parts, server_url));
    let body = JobBody {
        steps: steps.collect::<Result<_, _>>()?,
        environment_variables: env,
        defaults: defaults.into_iter().collect(),
        job_container: container,
        service_containers: services.map(with_commands).transpose()?,
        job_outputs: outputs,
        ..JobBody::default()
    };
    Ok(GiteaJob {
        workflow,
        dispatch_inputs,
        call_inputs,
        runs_on,
        id,
        name,
        condition,
        timeout_minutes,
        continue_on_error,
        strategy,
        cache_mode,
        body,
    })
}

fn step(step: WorkflowStep, server_url: &str) -> Result<Step, JobError> {
    let (reference, inputs) = match step.kind {
        WorkflowStepKind::Run {
            script,
            shell,
            working_directory,
        } => {
            let inputs = mapping([
                ("script", Some(script)),
                ("shell", shell),
                ("workingDirectory", working_directory),
            ]);
            (StepReference::Script, Some(inputs))
        }
        WorkflowStepKind::Uses { uses, with } => (reference(&uses, server_url)?, with),
    };
    Ok(Step {
        id: new_guid()?,
        name: Some(step.id.clone()),
        display_name: None,
        display_name_token: step.name,
        condition: step.condition,
        continue_on_error: step.continue_on_error,
        timeout_in_minutes: step.timeout_minutes,
        reference,
        context_name: Some(step.id),
        environment: step.env,
        inputs,
        background: false,
    })
}

fn reference(uses: &str, server_url: &str) -> Result<StepReference, UsesError> {
    if let Some(image) = uses.strip_prefix("docker://") {
        return Ok(StepReference::ContainerRegistry {
            image: Some(image.to_owned()),
        });
    }
    if uses.starts_with("./") {
        return Ok(StepReference::Repository {
            server: None,
            name: None,
            git_ref: None,
            repository_type: Some("self".to_owned()),
            path: Some(uses.to_owned()),
        });
    }
    if let Some(path) = self_repository::path_of(uses) {
        let path = Some(path).filter(|path| !path.contains('@') && !leaves(path));
        let resolved = path.map(self_repository::unresolved);
        return resolved.ok_or_else(|| UsesError::Malformed(uses.to_owned()));
    }
    gitea_uses::remote(uses, server_url).map(self_repository::remote)
}

/// The services with one `command` text each, in which every argument is
/// quoted. The list `cmd` wins over a `command` beside it.
fn with_commands(mut services: Token) -> Result<Token, JobError> {
    let TokenValue::Mapping(members) = &mut services.value else {
        return Ok(services);
    };
    for (id, service) in members {
        let TokenValue::Mapping(fields) = &mut service.value else {
            continue;
        };
        let mut take = |name: &str| {
            let at = fields.iter().position(|(key, _)| is(key, name))?;
            Some(fields.remove(at).1)
        };
        let (cmd, command) = (take("cmd"), take("command"));
        let refused = |error: fn(String) -> JobError| error(text(id).to_owned());
        let list = cmd.map(|cmd| list(&cmd).ok_or_else(|| refused(JobError::List)));
        let command = match (list.transpose()?, command) {
            (Some(list), _) if !list.is_empty() => literal(&list),
            (
                _,
                Some(Token {
                    value: TokenValue::String(command),
                    ..
                }),
            ) => {
                let words = words(&command).ok_or_else(|| refused(JobError::Command))?;
                literal(&quoted(&words))
            }
            (_, Some(command)) => command,
            (_, None) => continue,
        };
        fields.push((literal("command"), command));
    }
    Ok(services)
}

/// The arguments in the list `cmd` as one text; none when one is not a plain
/// text.
fn list(cmd: &Token) -> Option<String> {
    let TokenValue::Sequence(items) = &cmd.value else {
        return None;
    };
    let texts = items.iter().map(|item| match &item.value {
        TokenValue::String(text) => Some(text.clone()),
        _ => None,
    });
    Some(quoted(&texts.collect::<Option<Vec<_>>>()?))
}

fn quoted(arguments: &[String]) -> String {
    let quoted: Vec<String> = arguments.iter().map(|text| escape(text)).collect();
    quoted.join(" ")
}

/// The words of `text` by the quoting rules of a shell, without any
/// expansion; none when a quote or a backslash has no end.
fn words(text: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut rest = text.chars();
    while let Some(c) = rest.next() {
        match c {
            ' ' | '\t' | '\n' => words.extend(word.take()),
            '\'' => {
                let word = word.get_or_insert_default();
                loop {
                    match rest.next()? {
                        '\'' => break,
                        c => word.push(c),
                    }
                }
            }
            '"' => double_quoted(&mut rest, word.get_or_insert_default())?,
            '\\' => match rest.next()? {
                '\n' => {}
                c => word.get_or_insert_default().push(c),
            },
            c => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    Some(words)
}

/// Adds the text up to the closing `"` to `word`.
fn double_quoted(rest: &mut Chars<'_>, word: &mut String) -> Option<()> {
    loop {
        match rest.next()? {
            '"' => return Some(()),
            '\\' => match rest.next()? {
                '\n' => {}
                c @ ('$' | '`' | '"' | '\\') => word.push(c),
                c => word.extend(['\\', c]),
            },
            c => word.push(c),
        }
    }
}

fn is(key: &Token, name: &str) -> bool {
    text(key) == name
}

fn text(token: &Token) -> &str {
    match &token.value {
        TokenValue::String(text) => text,
        _ => "",
    }
}

fn literal(text: &str) -> Token {
    Token::new(TokenValue::String(text.to_owned()))
}

/// A mapping of the members that have a value.
fn mapping<const N: usize>(members: [(&str, Option<Token>); N]) -> Token {
    let given = members
        .into_iter()
        .filter_map(|(key, value)| Some((literal(key), value?)));
    Token::new(TokenValue::Mapping(given.collect()))
}

#[cfg(test)]
#[path = "gitea_job_tests.rs"]
mod tests;
