//! The runner service of a Gitea server: registration, the declaration of a
//! registration, the tasks, their logs and their state.
//!
//! Each call is one `POST` of the Connect protocol with a JSON body, sent
//! once: the caller decides when to try again.

use std::collections::BTreeMap;
use std::fmt::{self, Display};
use std::time::{Duration, SystemTime};

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD as BASE64, URL_SAFE_NO_PAD as BASE64_URL};
use reqwest::header::{CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue, LOCATION};
use reqwest::{Client, StatusCode, Url};
use serde::de::{DeserializeOwned, Error as _};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};

use crate::github::Secret;
use crate::http::{self, HttpError, MAX_BODY_BYTES};
use crate::timestamp;

/// The timeout of a call other than [`Gitea::fetch_task`].
pub const CALL_TIMEOUT: Duration = Duration::from_secs(60);

/// The timeout of [`Gitea::fetch_task`]: the server answers at once, also
/// without a task.
pub const FETCH_TIMEOUT: Duration = Duration::from_secs(5);

/// The largest task read. A task carries the event payload and the workflow.
pub const MAX_TASK_BYTES: usize = 64 * 1024 * 1024;

/// The timeout of [`Gitea::put_summary`].
const SUMMARY_TIMEOUT: Duration = Duration::from_secs(5);

/// The longest name and the longest value of an output that the server takes.
pub const MAX_OUTPUT_NAME_BYTES: usize = 255;
pub const MAX_OUTPUT_BYTES: usize = 1024 * 1024;

/// The ability of a server that takes the summaries of steps.
const SUMMARY_CAPABILITY: &str = "job-summary";

/// The abilities that a registration names to the server: a cancelled task
/// stays in the state "cancelling" until its last report.
const CAPABILITIES: &[&str] = &["cancelling"];

const RUNNER: &str = "runner.v1.RunnerService";
const PING: &str = "ping.v1.PingService";

const UUID_HEADER: HeaderName = HeaderName::from_static("x-runner-uuid");
const TOKEN_HEADER: HeaderName = HeaderName::from_static("x-runner-token");
/// The number of a question for a task. The same number again brings the same
/// answer again.
const KEY_HEADER: HeaderName = HeaderName::from_static("x-runner-request-key");
const VERSION_HEADER: (&str, &str) = ("connect-protocol-version", "1");
const CAPABILITIES_HEADER: &str = "x-gitea-actions-capabilities";

/// The end of the message with which the server itself refuses a
/// registration. It comes with status 500 and the code `unknown`.
const UNREGISTERED: &str = "unregistered runner";

/// The codes of a refusal that the same call gets again.
const LASTING: [&str; 4] = [
    "unauthenticated",
    "unimplemented",
    "permission_denied",
    "invalid_argument",
];

#[derive(Debug, thiserror::Error)]
pub enum GiteaError {
    /// The address is not quoted, because it can hold a password.
    #[error("the address of the Gitea server is refused: {0}")]
    Address(&'static str),
    #[error(transparent)]
    Http(#[from] HttpError),
    /// The server does not know the registration, for example because it was
    /// deleted there.
    #[error("{url} does not know this registration")]
    Unregistered { url: String },
    /// A redirect is never followed, because the request carries a token.
    #[error("{url} leads to {to}; register with the address that the server has now")]
    Moved { url: String, to: String },
    #[error("{url} answered {status} ({code}): {message}")]
    Refused {
        url: String,
        status: StatusCode,
        code: String,
        message: String,
    },
    /// Only the place is kept: an answer carries secrets, and a parser error
    /// can quote a value.
    #[error("the answer from {url} is not the expected JSON (line {line}, column {column})")]
    Body {
        url: String,
        line: usize,
        column: usize,
    },
    #[error("the answer from {url} is refused: {reason}")]
    Invalid { url: String, reason: &'static str },
    #[error("the {0} of the registration holds characters a header cannot carry")]
    Header(&'static str),
    #[error("the request to {url} cannot be written as JSON")]
    Request { url: String },
}

impl GiteaError {
    /// Whether the same call can work later without a change here: the server
    /// could not be reached or has a fault of its own.
    #[must_use]
    pub fn is_transient(&self) -> bool {
        match self {
            Self::Http(HttpError::Status { status, .. }) => {
                status.is_server_error()
                    || matches!(
                        *status,
                        StatusCode::REQUEST_TIMEOUT | StatusCode::TOO_MANY_REQUESTS
                    )
            }
            Self::Http(error) => error.is_unreachable(),
            Self::Refused { code, .. } => !LASTING.contains(&code.as_str()),
            _ => false,
        }
    }
}

/// The kind of a server with this runner service.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ServerType {
    Gitea,
    Forgejo,
}

impl ServerType {
    /// The further names of the `github` context in a job of the server.
    #[must_use]
    pub fn context_names(self) -> &'static [&'static str] {
        match self {
            Self::Gitea => &["gitea"],
            Self::Forgejo => &["forgejo", "forge"],
        }
    }

    /// How the variables of the server start.
    #[must_use]
    pub fn prefix(self) -> &'static str {
        match self {
            Self::Gitea => "GITEA",
            Self::Forgejo => "FORGEJO",
        }
    }
}

impl Display for ServerType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Gitea => "Gitea",
            Self::Forgejo => "Forgejo",
        })
    }
}

/// The identity of a registration, sent with every call but
/// [`Gitea::ping`], [`Gitea::server_type`] and [`Gitea::register`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    pub uuid: String,
    pub token: Secret,
}

/// What a new registration tells the server.
#[derive(Clone, Copy, Debug)]
pub struct NewRegistration<'a> {
    pub name: &'a str,
    /// The registration token of the server, a repository or an owner.
    pub token: &'a Secret,
    pub version: &'a str,
    pub labels: &'a [String],
    pub ephemeral: bool,
}

/// A registration as the server made it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Registered {
    pub id: i64,
    pub name: String,
    pub identity: Identity,
    /// False from a server that does not support it.
    pub ephemeral: bool,
}

/// What a server answers to a declaration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Declared {
    /// What the server can do, as it lists it.
    pub capabilities: Option<String>,
    /// The number, the name and the kind of the registration there.
    pub id: i64,
    pub name: String,
    pub ephemeral: bool,
}

/// The result of a task, a step or a needed job.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TaskResult {
    /// No result yet.
    #[default]
    #[serde(rename = "RESULT_UNSPECIFIED")]
    Unspecified,
    #[serde(rename = "RESULT_SUCCESS")]
    Success,
    #[serde(rename = "RESULT_FAILURE")]
    Failure,
    #[serde(rename = "RESULT_CANCELLED")]
    Cancelled,
    #[serde(rename = "RESULT_SKIPPED")]
    Skipped,
}

/// A job that the task needs.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Need {
    #[serde(deserialize_with = "or_default")]
    pub outputs: BTreeMap<String, String>,
    #[serde(deserialize_with = "or_default")]
    pub result: TaskResult,
}

/// A job that the server gave to the registration.
#[derive(Clone, PartialEq)]
pub struct Task {
    pub id: i64,
    /// A workflow in YAML with this job alone.
    pub workflow: String,
    /// The `github` context, with the tokens of the job.
    pub context: Map<String, Value>,
    pub secrets: BTreeMap<String, Secret>,
    pub needs: BTreeMap<String, Need>,
    pub vars: BTreeMap<String, String>,
}

impl fmt::Debug for Task {
    /// Leaves out everything that can hold a secret.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Task")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

/// The answer to [`Gitea::fetch_task`].
#[derive(Clone, Debug, PartialEq)]
pub struct Fetched {
    pub task: Option<Task>,
    /// Goes into the next call. The server looks for a task only when its own
    /// number is another one.
    pub tasks_version: i64,
}

/// A time as the service reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Utc(pub SystemTime);

impl Serialize for Utc {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&timestamp::round_trip_utc(self.0))
    }
}

/// One line of the log of a task.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LogRow {
    pub time: Utc,
    pub content: String,
}

/// The state of a step.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StepState {
    /// The place of the step in the workflow, from 0 on.
    #[serde(serialize_with = "int64")]
    pub id: i64,
    pub result: TaskResult,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stopped_at: Option<Utc>,
    /// The first line of the step in the log of the task.
    #[serde(serialize_with = "int64")]
    pub log_index: i64,
    #[serde(serialize_with = "int64")]
    pub log_length: i64,
}

/// The state of a task.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskState {
    #[serde(serialize_with = "int64")]
    pub id: i64,
    /// [`TaskResult::Unspecified`] while the task runs.
    pub result: TaskResult,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stopped_at: Option<Utc>,
    pub steps: Vec<StepState>,
}

/// Lines of the log of a task.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LogPart<'a> {
    #[serde(serialize_with = "int64")]
    pub task_id: i64,
    /// The number of the first line of `rows`.
    #[serde(serialize_with = "int64")]
    pub index: i64,
    pub rows: &'a [LogRow],
    /// Ends the log.
    pub no_more: bool,
}

/// Where the summaries of the steps of a job go.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SummaryPlace {
    /// An address of its own below the run.
    Run {
        run_id: String,
        job_id: i64,
        token: Secret,
    },
    /// The task, by a call of the runner service.
    Task { identity: Identity, id: i64 },
}

impl SummaryPlace {
    /// The place for the job that `token`, the token for the services of the
    /// run `run_id`, names. None when a server with `capabilities` takes no
    /// summaries, or when the token names no job.
    #[must_use]
    pub fn of(capabilities: Option<&str>, run_id: &str, token: &Secret) -> Option<Self> {
        let is_separator = |c: char| c == ',' || c.is_whitespace();
        let mut capabilities = capabilities?.split(is_separator);
        if run_id.is_empty() || !capabilities.any(|name| name == SUMMARY_CAPABILITY) {
            return None;
        }
        let mut parts = token.expose().split('.');
        let (Some(_), Some(claims), Some(_), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return None;
        };
        let claims = BASE64_URL.decode(claims).ok()?;
        let claims: Claims = serde_json::from_slice(&claims).ok()?;
        (claims.job_id > 0).then(|| Self::Run {
            run_id: run_id.to_owned(),
            job_id: claims.job_id,
            token: token.clone(),
        })
    }
}

/// The claims of the token for the services of a job.
#[derive(Deserialize)]
struct Claims {
    #[serde(rename = "JobID")]
    job_id: i64,
}

/// The answer to [`Gitea::update_task`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskAnswer {
    /// A result other than [`TaskResult::Unspecified`] ends the task, for
    /// example after a cancellation.
    pub result: TaskResult,
    /// The names of all outputs that the server has.
    pub sent_outputs: Vec<String>,
}

#[derive(Serialize)]
struct PingRequest<'a> {
    data: &'a str,
}

#[derive(Serialize)]
struct RegisterRequest<'a> {
    name: &'a str,
    token: &'a str,
    version: &'a str,
    labels: &'a [String],
    ephemeral: bool,
    capabilities: &'a [&'a str],
}

#[derive(Serialize)]
struct DeclareRequest<'a> {
    version: &'a str,
    labels: &'a [String],
    capabilities: &'a [&'a str],
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FetchTaskRequest {
    #[serde(serialize_with = "int64")]
    tasks_version: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct UpdateStepSummaryRequest<'a> {
    #[serde(serialize_with = "int64")]
    task_id: i64,
    summaries: [StepSummary<'a>; 1],
}

/// The whole summary of a step.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct StepSummary<'a> {
    #[serde(serialize_with = "int64")]
    step_number: i64,
    content: &'a str,
}

#[derive(Serialize)]
struct UpdateTaskRequest<'a> {
    state: &'a TaskState,
    outputs: &'a BTreeMap<String, String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct PingAnswer {
    #[serde(deserialize_with = "or_default")]
    data: String,
}

/// The answer to a registration and to a declaration.
#[derive(Deserialize)]
struct RegistrationAnswer {
    runner: Option<RunnerAnswer>,
}

/// A member that is missing or null has its zero value.
#[derive(Default, Deserialize)]
#[serde(default)]
pub(crate) struct RunnerAnswer {
    #[serde(deserialize_with = "read_int64")]
    id: i64,
    #[serde(deserialize_with = "or_default")]
    uuid: String,
    #[serde(deserialize_with = "or_default")]
    token: String,
    #[serde(deserialize_with = "or_default")]
    name: String,
    #[serde(deserialize_with = "or_default")]
    ephemeral: bool,
}

impl RunnerAnswer {
    /// The registration; none without a UUID or a token.
    pub(crate) fn registered(self) -> Option<Registered> {
        let is_whole = !self.uuid.is_empty() && !self.token.is_empty();
        is_whole.then(|| Registered {
            id: self.id,
            name: self.name,
            identity: Identity {
                uuid: self.uuid,
                token: Secret::new(self.token),
            },
            ephemeral: self.ephemeral,
        })
    }
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct FetchTaskAnswer {
    task: Option<TaskMessage>,
    #[serde(deserialize_with = "read_int64")]
    tasks_version: i64,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct TaskMessage {
    #[serde(deserialize_with = "read_int64")]
    id: i64,
    #[serde(deserialize_with = "or_default")]
    workflow_payload: String,
    #[serde(deserialize_with = "or_default")]
    context: Map<String, Value>,
    #[serde(deserialize_with = "or_default")]
    secrets: BTreeMap<String, String>,
    #[serde(deserialize_with = "or_default")]
    needs: BTreeMap<String, Need>,
    #[serde(deserialize_with = "or_default")]
    vars: BTreeMap<String, String>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct UpdateLogAnswer {
    #[serde(deserialize_with = "read_int64")]
    ack_index: i64,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct UpdateTaskAnswer {
    #[serde(deserialize_with = "or_default")]
    state: StateAnswer,
    #[serde(deserialize_with = "or_default")]
    sent_outputs: Vec<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct StateAnswer {
    #[serde(deserialize_with = "or_default")]
    result: TaskResult,
}

/// The body of an answer that is not a success.
#[derive(Deserialize)]
struct ErrorAnswer {
    code: String,
    #[serde(default)]
    message: String,
}

/// One call: its name and the limits of its answer.
struct Call {
    service: &'static str,
    name: &'static str,
    timeout: Duration,
    limit: usize,
    key: Option<HeaderValue>,
}

impl Call {
    const fn new(service: &'static str, name: &'static str) -> Self {
        Self {
            service,
            name,
            timeout: CALL_TIMEOUT,
            limit: MAX_BODY_BYTES,
            key: None,
        }
    }
}

/// The answer to one call.
struct Answer {
    status: StatusCode,
    headers: HeaderMap,
    body: Vec<u8>,
}

/// Why an answer that should hold a new registration is refused.
pub(crate) const NO_IDENTITY: &str = "it has no registration with a UUID and a token";

/// The runner service of one Gitea server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gitea {
    base: Url,
}

impl Gitea {
    /// The service of the server at `address`, which can be in a directory
    /// (`https://example.com/gitea`).
    ///
    /// # Errors
    ///
    /// Refuses an address that is not `https`, and one with a login, a query
    /// or a fragment.
    pub fn new(address: &str) -> Result<Self, GiteaError> {
        Self::reached(address, false)
    }

    /// The same for a server that may be asked without encryption when
    /// `allow_http` is set.
    ///
    /// # Errors
    ///
    /// Refuses what [`Gitea::new`] refuses, except such an `http` address.
    pub fn reached(address: &str, allow_http: bool) -> Result<Self, GiteaError> {
        let mut base = Url::parse(address).map_err(|_| GiteaError::Address("it is not a URL"))?;
        match base.scheme() {
            "https" => {}
            "http" if allow_http => {}
            "http" => {
                let reason = "it is not encrypted, which only --allow-http permits";
                return Err(GiteaError::Address(reason));
            }
            _ => return Err(GiteaError::Address("it is not an https URL")),
        }
        if !base.username().is_empty() || base.password().is_some() {
            return Err(GiteaError::Address("it holds a login"));
        }
        if base.query().is_some() || base.fragment().is_some() {
            return Err(GiteaError::Address("it holds a query or a fragment"));
        }
        let path = format!("{}/api/actions/", base.path().trim_end_matches('/'));
        base.set_path(&path);
        Ok(Self { base })
    }

    /// Asks whether the runner service of the server answers.
    ///
    /// # Errors
    ///
    /// Fails when the call fails or its answer is not one to a ping.
    pub async fn ping(&self, client: &Client, name: &str) -> Result<(), GiteaError> {
        let call = Call::new(PING, "Ping");
        let request = PingRequest { data: name };
        let (answer, _): (PingAnswer, _) = self.call(client, &call, None, &request).await?;
        // Another service can answer every path with some JSON object.
        if answer.data.is_empty() {
            return Err(self.invalid(&call, "it does not answer the ping"));
        }
        Ok(())
    }

    /// Makes a registration.
    ///
    /// # Errors
    ///
    /// Fails when the call fails and when the answer lacks the UUID or the
    /// token.
    pub async fn register(
        &self,
        client: &Client,
        new: &NewRegistration<'_>,
    ) -> Result<Registered, GiteaError> {
        let call = Call::new(RUNNER, "Register");
        let request = RegisterRequest {
            name: new.name,
            token: new.token.expose(),
            version: new.version,
            labels: new.labels,
            ephemeral: new.ephemeral,
            capabilities: CAPABILITIES,
        };
        let (answer, _): (RegistrationAnswer, _) = self.call(client, &call, None, &request).await?;
        let registered = answer.runner.and_then(RunnerAnswer::registered);
        registered.ok_or_else(|| self.invalid(&call, NO_IDENTITY))
    }

    /// The kind of the server, told by a call that only one kind has: that
    /// one refuses it for the missing identity, the other one does not know
    /// it.
    ///
    /// # Errors
    ///
    /// Fails when the server cannot be reached and when its answer is
    /// neither of the two.
    pub async fn server_type(&self, client: &Client) -> Result<ServerType, GiteaError> {
        let call = Call::new(RUNNER, "FetchSingleTask");
        let request = FetchTaskRequest { tasks_version: 0 };
        let answer = self.send(client, &call, None, &request).await?;
        let refusal = serde_json::from_slice::<ErrorAnswer>(&answer.body);
        match (answer.status, refusal) {
            (StatusCode::UNAUTHORIZED, Ok(refusal)) if refusal.code == "unauthenticated" => {
                Ok(ServerType::Forgejo)
            }
            (StatusCode::NOT_FOUND, _) => Ok(ServerType::Gitea),
            _ => Err(self.invalid(&call, "it does not tell the kind of the server")),
        }
    }

    /// Tells the server the version and the labels of the registration, and
    /// returns what the server knows of it.
    ///
    /// # Errors
    ///
    /// Fails when the call fails.
    pub async fn declare(
        &self,
        client: &Client,
        identity: &Identity,
        version: &str,
        labels: &[String],
    ) -> Result<Declared, GiteaError> {
        let call = Call::new(RUNNER, "Declare");
        let request = DeclareRequest {
            version,
            labels,
            capabilities: CAPABILITIES,
        };
        let (answer, headers): (RegistrationAnswer, _) =
            self.call(client, &call, Some(identity), &request).await?;
        let capabilities = headers
            .get(CAPABILITIES_HEADER)
            .and_then(|value| value.to_str().ok())
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty());
        let runner = answer.runner.unwrap_or_default();
        Ok(Declared {
            capabilities,
            id: runner.id,
            name: runner.name,
            ephemeral: runner.ephemeral,
        })
    }

    /// Asks for a task. The server gives it to the registration with this
    /// answer; there is no second step that accepts it. A question with the
    /// `key` of one whose answer was lost brings the same task again, on a
    /// server that knows keys.
    ///
    /// # Errors
    ///
    /// Fails when the call fails and when the task has no number or no
    /// readable workflow.
    pub async fn fetch_task(
        &self,
        client: &Client,
        identity: &Identity,
        tasks_version: i64,
        key: Option<&str>,
    ) -> Result<Fetched, GiteaError> {
        let key = key.map(HeaderValue::from_str).transpose();
        let call = Call {
            key: key.map_err(|_| GiteaError::Header("request key"))?,
            timeout: FETCH_TIMEOUT,
            limit: MAX_TASK_BYTES,
            ..Call::new(RUNNER, "FetchTask")
        };
        let request = FetchTaskRequest { tasks_version };
        let (answer, _): (FetchTaskAnswer, _) =
            self.call(client, &call, Some(identity), &request).await?;
        let task = answer
            .task
            .map(|message| read_task(message).map_err(|reason| self.invalid(&call, reason)))
            .transpose()?;
        Ok(Fetched {
            task,
            tasks_version: answer.tasks_version,
        })
    }

    /// Sends lines of the log of a task, and returns the number of the first
    /// line that the server does not have.
    ///
    /// # Errors
    ///
    /// Fails when the call fails.
    pub async fn update_log(
        &self,
        client: &Client,
        identity: &Identity,
        part: &LogPart<'_>,
    ) -> Result<i64, GiteaError> {
        let call = Call::new(RUNNER, "UpdateLog");
        let (answer, _): (UpdateLogAnswer, _) =
            self.call(client, &call, Some(identity), part).await?;
        Ok(answer.ack_index)
    }

    /// Sends the state of a task and those outputs of the job that the server
    /// does not have.
    ///
    /// # Errors
    ///
    /// Fails when the call fails.
    pub async fn update_task(
        &self,
        client: &Client,
        identity: &Identity,
        state: &TaskState,
        outputs: &BTreeMap<String, String>,
    ) -> Result<TaskAnswer, GiteaError> {
        let call = Call::new(RUNNER, "UpdateTask");
        let request = UpdateTaskRequest { state, outputs };
        let (answer, _): (UpdateTaskAnswer, _) =
            self.call(client, &call, Some(identity), &request).await?;
        Ok(TaskAnswer {
            result: answer.state.result,
            sent_outputs: answer.sent_outputs,
        })
    }

    /// Puts `text` in the place of the summary that the step `step` of the
    /// workflow, from 0 on, has at the server.
    ///
    /// # Errors
    ///
    /// Fails when the call fails, and when the server takes no summary of this
    /// step or of this length.
    pub async fn put_summary(
        &self,
        client: &Client,
        place: &SummaryPlace,
        step: usize,
        text: String,
    ) -> Result<(), GiteaError> {
        match place {
            SummaryPlace::Run {
                run_id,
                job_id,
                token,
            } => {
                let url = self.summary_url(run_id, *job_id, step)?;
                put_text(client, url, token, text).await
            }
            SummaryPlace::Task { identity, id } => {
                self.update_step_summary(client, identity, *id, step, &text)
                    .await
            }
        }
    }

    /// A server that does not know the call has no summaries, which is no
    /// failure.
    async fn update_step_summary(
        &self,
        client: &Client,
        identity: &Identity,
        task_id: i64,
        step: usize,
        content: &str,
    ) -> Result<(), GiteaError> {
        let call = Call {
            timeout: SUMMARY_TIMEOUT,
            ..Call::new(RUNNER, "UpdateStepSummary")
        };
        let step_number = i64::try_from(step).unwrap_or(i64::MAX);
        let request = UpdateStepSummaryRequest {
            task_id,
            summaries: [StepSummary {
                step_number,
                content,
            }],
        };
        let answer = self.send(client, &call, Some(identity), &request).await?;
        match answer.status {
            StatusCode::OK | StatusCode::NOT_FOUND => Ok(()),
            status => Err(refusal(self.url(&call), status, &answer.body)),
        }
    }

    fn summary_url(&self, run_id: &str, job_id: i64, step: usize) -> Result<Url, GiteaError> {
        let mut url = self.base.clone();
        let (job_id, step) = (job_id.to_string(), step.to_string());
        // The base ends with `actions/`.
        url.path_segments_mut()
            .map_err(|()| GiteaError::Address("it has no path"))?
            .pop_if_empty()
            .pop()
            .extend(["actions_pipeline", "_apis", "pipelines", "workflows"])
            .extend([run_id, "jobs", &job_id, "steps", &step, "summary"]);
        Ok(url)
    }

    fn url(&self, call: &Call) -> String {
        format!("{}{}/{}", self.base, call.service, call.name)
    }

    fn invalid(&self, call: &Call, reason: &'static str) -> GiteaError {
        GiteaError::Invalid {
            url: self.url(call),
            reason,
        }
    }

    async fn call<A: DeserializeOwned>(
        &self,
        client: &Client,
        call: &Call,
        identity: Option<&Identity>,
        request: &impl Serialize,
    ) -> Result<(A, HeaderMap), GiteaError> {
        let url = self.url(call);
        let Answer {
            status,
            headers,
            body,
        } = self.send(client, call, identity, request).await?;
        if status != StatusCode::OK {
            return Err(refusal(url, status, &body));
        }
        let answer = serde_json::from_slice(&body).map_err(|error| GiteaError::Body {
            url,
            line: error.line(),
            column: error.column(),
        })?;
        Ok((answer, headers))
    }

    /// Sends one call and returns its answer, whatever its status is. A
    /// redirect is refused.
    async fn send(
        &self,
        client: &Client,
        call: &Call,
        identity: Option<&Identity>,
        request: &impl Serialize,
    ) -> Result<Answer, GiteaError> {
        let url = self.url(call);
        let body =
            serde_json::to_string(request).map_err(|_| GiteaError::Request { url: url.clone() })?;
        let identity = identity.map(identity_headers).transpose()?;
        let key = call.key.iter().map(|key| (KEY_HEADER, key.clone()));
        let response = client
            .post(&url)
            .timeout(call.timeout)
            .header(CONTENT_TYPE, "application/json")
            .header(VERSION_HEADER.0, VERSION_HEADER.1)
            .headers(identity.unwrap_or_default())
            .headers(key.collect())
            .body(body)
            .send()
            .await
            .map_err(|source| HttpError::Transport {
                url: url.clone(),
                source,
            })?;
        let status = response.status();
        let headers = response.headers().clone();
        refuse_redirect(&url, status, &headers)?;
        let body = http::body_within(response, &url, call.limit).await?;
        Ok(Answer {
            status,
            headers,
            body,
        })
    }
}

/// Puts `text` at `url`, for the bearer of `token`.
async fn put_text(
    client: &Client,
    url: Url,
    token: &Secret,
    text: String,
) -> Result<(), GiteaError> {
    let response = client
        .put(url.clone())
        .timeout(SUMMARY_TIMEOUT)
        .bearer_auth(token.expose())
        .header(CONTENT_TYPE, "text/markdown; charset=utf-8")
        .body(text)
        .send()
        .await;
    let url = String::from(url);
    let response = response.map_err(|source| HttpError::Transport {
        url: url.clone(),
        source,
    })?;
    let status = response.status();
    if status.is_success() {
        return Ok(());
    }
    refuse_redirect(&url, status, response.headers())?;
    let body = http::body_within(response, &url, MAX_BODY_BYTES).await?;
    let body = String::from_utf8_lossy(&body).into_owned();
    Err(HttpError::Status { url, status, body }.into())
}

/// The most characters of an address from an answer that are shown.
const MAX_SHOWN: usize = 200;

/// Fails when the answer of `url` leads to another address. The error names
/// the address of that server without the path of the call.
pub(crate) fn refuse_redirect(
    url: &str,
    status: StatusCode,
    headers: &HeaderMap,
) -> Result<(), GiteaError> {
    let location = headers.get(LOCATION).filter(|_| status.is_redirection());
    let Some(location) = location else {
        return Ok(());
    };
    let to =
        Url::parse(url).and_then(|url| url.join(&String::from_utf8_lossy(location.as_bytes())));
    let to = to.map_or_else(|_| "an address that is no URL".to_owned(), |to| shown(&to));
    let url = url.to_owned();
    Err(GiteaError::Moved { url, to })
}

/// `address` as far as it names a server: a login and a query can be secret.
fn shown(address: &Url) -> String {
    let path = address.path();
    let end = path.find("/api/").unwrap_or(path.len());
    let origin = address.origin().ascii_serialization();
    let text = format!("{origin}{}", path[..end].trim_end_matches('/'));
    text.chars().take(MAX_SHOWN).collect()
}

fn identity_headers(identity: &Identity) -> Result<HeaderMap, GiteaError> {
    let uuid = HeaderValue::from_str(&identity.uuid).map_err(|_| GiteaError::Header("UUID"))?;
    let mut token =
        HeaderValue::from_str(identity.token.expose()).map_err(|_| GiteaError::Header("token"))?;
    token.set_sensitive(true);
    Ok(HeaderMap::from_iter([
        (UUID_HEADER, uuid),
        (TOKEN_HEADER, token),
    ]))
}

/// The error of an answer with `status`. Only an error of the service itself
/// can say that the registration is unknown: a proxy in front of the server
/// answers 401 and 404 for reasons of its own.
fn refusal(url: String, status: StatusCode, body: &[u8]) -> GiteaError {
    match serde_json::from_slice::<ErrorAnswer>(body) {
        Ok(answer) if answer.message.ends_with(UNREGISTERED) => GiteaError::Unregistered { url },
        Ok(answer) => GiteaError::Refused {
            url,
            status,
            code: answer.code,
            message: answer.message,
        },
        Err(_) => HttpError::Status {
            url,
            status,
            body: String::from_utf8_lossy(body).into_owned(),
        }
        .into(),
    }
}

fn read_task(message: TaskMessage) -> Result<Task, &'static str> {
    if message.id == 0 {
        return Err("its task has no number");
    }
    let workflow = BASE64
        .decode(&message.workflow_payload)
        .map_err(|_| "the workflow of its task is not Base64")?;
    let workflow =
        String::from_utf8(workflow).map_err(|_| "the workflow of its task is not UTF-8 text")?;
    if workflow.is_empty() {
        return Err("its task has no workflow");
    }
    Ok(Task {
        id: message.id,
        workflow,
        context: message.context,
        secrets: message
            .secrets
            .into_iter()
            .map(|(name, value)| (name, Secret::new(value)))
            .collect(),
        needs: message.needs,
        vars: message.vars,
    })
}

/// A member that can be null, which stands for its zero value.
fn or_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::deserialize(deserializer)?.unwrap_or_default())
}

/// A 64-bit number, which is a string in most answers.
fn read_int64<'de, D: Deserializer<'de>>(deserializer: D) -> Result<i64, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Int64 {
        Number(i64),
        Text(String),
    }
    match Option::deserialize(deserializer)? {
        None => Ok(0),
        Some(Int64::Number(number)) => Ok(number),
        Some(Int64::Text(text)) => text
            .parse()
            .map_err(|_| D::Error::custom("not a 64-bit number")),
    }
}

/// Writes a 64-bit number as the string that the service reads.
fn int64<S: Serializer>(value: &impl Display, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_str(value)
}

#[cfg(test)]
#[path = "gitea_tests.rs"]
mod tests;
