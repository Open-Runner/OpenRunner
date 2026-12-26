//! Turns the workflow that a Gitea server sends as a task into the job body
//! that the steps run from.

use std::str::Chars;

use openrunner_protocol::guid::{RandomError, new_guid};
use openrunner_protocol::job_message::{JobBody, Step, StepReference, Token, TokenValue};
use openrunner_template::{
    DispatchInput, ManifestError, WorkflowJob, WorkflowStep, WorkflowStepKind, parse_workflow_job,
};
use openrunner_worker::containers::escape;

use crate::self_repository;

/// A task as a job. What is not part of a job body is beside it.
#[derive(Clone, Debug, PartialEq)]
pub struct GiteaJob {
    /// The name of the workflow, if it has one.
    pub workflow: Option<String>,
    pub dispatch_inputs: Vec<DispatchInput>,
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
    /// The steps and the settings of the job, without variables, endpoints
    /// and contexts.
    pub body: JobBody,
}

/// Why a task gives no job.
#[derive(Debug, thiserror::Error)]
pub enum JobError {
    #[error("the workflow cannot be read: {0}")]
    Workflow(#[from] ManifestError),
    #[error(
        "'uses: {0}' names no action; it needs {{owner}}/{{repository}}[/{{path}}]@{{ref}}, ./{{path}}, $/{{path}} or docker://{{image}}"
    )]
    Uses(String),
    #[error("'uses: {0}' names an action by the address of its server, which is not supported")]
    Address(String),
    #[error("the 'cmd' of the service '{0}' has to be a list of texts without expressions")]
    List(String),
    #[error("the 'command' of the service '{0}' has a quote or a '\\' without an end")]
    Command(String),
    #[error("the matrix of the job is not one combination, which the server has to choose")]
    Matrix,
    #[error(transparent)]
    Random(#[from] RandomError),
}

/// Reads the one job of the workflow `yaml`.
///
/// # Errors
///
/// Fails when the workflow cannot be read, holds no job or several, or uses
/// what a job body cannot hold.
pub fn translate(yaml: &str) -> Result<GiteaJob, JobError> {
    let WorkflowJob {
        workflow,
        dispatch_inputs,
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
    } = parse_workflow_job(yaml)?;
    let defaults = defaults_run.map(|run| mapping([("run", Some(run))]));
    let body = JobBody {
        steps: steps.into_iter().map(step).collect::<Result<_, _>>()?,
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
        runs_on,
        id,
        name,
        condition,
        timeout_minutes,
        continue_on_error,
        strategy,
        body,
    })
}

fn step(step: WorkflowStep) -> Result<Step, JobError> {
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
        WorkflowStepKind::Uses { uses, with } => (reference(&uses)?, with),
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

fn reference(uses: &str) -> Result<StepReference, JobError> {
    let malformed = || JobError::Uses(uses.to_owned());
    if let Some(image) = uses.strip_prefix("docker://") {
        return Ok(StepReference::ContainerRegistry {
            image: Some(image.to_owned()),
        });
    }
    if uses.starts_with("./") {
        return Ok(StepReference::Repository {
            name: None,
            git_ref: None,
            repository_type: Some("self".to_owned()),
            path: Some(uses.to_owned()),
        });
    }
    if let Some(path) = self_repository::path_of(uses) {
        let path = Some(path).filter(|path| !path.contains('@') && !leaves(path));
        return path.map(self_repository::unresolved).ok_or_else(malformed);
    }
    if uses.contains("://") || uses.starts_with("self:") {
        return Err(JobError::Address(uses.to_owned()));
    }
    remote(uses).ok_or_else(malformed)
}

/// The reference to an action of another repository.
fn remote(uses: &str) -> Option<StepReference> {
    let (target, git_ref) = uses.split_once('@')?;
    if git_ref.is_empty() || leaves(target) {
        return None;
    }
    let mut parts = target.splitn(3, '/');
    let mut name = || parts.next().filter(|part| !part.is_empty() && *part != ".");
    let (owner, repository) = (name()?, name()?);
    let path = parts.next().filter(|path| !path.is_empty());
    Some(StepReference::Repository {
        name: Some(format!("{owner}/{repository}")),
        git_ref: Some(git_ref.to_owned()),
        repository_type: Some("GitHub".to_owned()),
        path: path.map(str::to_owned),
    })
}

/// Whether `path` can name a place outside the directory it starts in.
fn leaves(path: &str) -> bool {
    path.split(['/', '\\']).any(|part| part == "..")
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
