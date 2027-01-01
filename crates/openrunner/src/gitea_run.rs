//! Runs one task of a Gitea server from its start to its last report.
//!
//! The server gives a task to the registration for good, so every way through
//! here ends with a result for it, also when the job cannot start.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::convert::Infallible;
use std::future::pending;
use std::io;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use openrunner_expr::JobStatus;
use openrunner_protocol::gitea::{Gitea, Identity, Need, ServerType, Task, TaskResult};
use openrunner_protocol::github::Secret;
use openrunner_protocol::guid::new_guid;
use openrunner_protocol::job_message::{JobBody, Token, TokenValue, VariableValue};
use openrunner_protocol::run_service::Conclusion;
use openrunner_template::{Contexts, Functions, Templates};
use openrunner_worker::gitea_report::{GiteaSender, GiteaTask};
use openrunner_worker::queue::{QueueError, Queues};
use openrunner_worker::timeline::Timeline;
use tokio::sync::watch;

use crate::config::LogLevel;
use crate::expression_log::searched;
use crate::gitea_cache::CacheUse;
use crate::gitea_contexts::{self, job_of};
use crate::gitea_job::GiteaJob;
use crate::gitea_place::settle;
use crate::history::{Recorded, Recorder};
use crate::job::{
    self, Canceller, JobInputs, Outcome, RunningJobGuard, SHUTDOWN_SIGNAL, Stop, conclusion_of,
    printable, result_name, signalled,
};
use crate::listener::Output;
use crate::service_log::JobEvent;
use crate::setup::{self, CACHE_MODE, Failures, JobNames, Ran, Reached, SetupError};

/// The time that the steps after a cancellation have, such as those with
/// `always()`.
const CANCEL_LIMIT: Duration = Duration::from_mins(5);

/// The same time when the process ends: it is killed soon after, and the last
/// report has to be sent before. A job that was cancelled before keeps its
/// first stop, so whoever ends the process has to shorten its time.
pub(crate) const SHUTDOWN_LIMIT: Duration = Duration::ZERO;

/// The variable that lists what the server can do.
const CAPABILITIES: &str = "GITEA_ACTIONS_CAPABILITIES";

/// A task and the registration that it was given to.
pub struct GivenTask {
    pub gitea: Gitea,
    pub server_type: ServerType,
    /// The address of the server.
    pub server_url: String,
    pub identity: Identity,
    /// The labels of the registration.
    pub labels: Vec<String>,
    /// What the server can do, as it lists it.
    pub capabilities: Option<String>,
    pub task: Task,
}

/// A job that can start.
struct Ready {
    body: JobBody,
    limit: Option<Limit>,
    /// Why it does not use the local cache server although it should.
    warning: Option<(LogLevel, String)>,
}

/// How long the job may take.
struct Limit {
    time: Duration,
    minutes: i32,
}

/// Why a job does not start.
#[derive(Debug, PartialEq, Eq)]
struct Refusal {
    conclusion: Conclusion,
    reason: Option<String>,
}

impl Refusal {
    fn failed(reason: &impl ToString) -> Self {
        Self {
            conclusion: Conclusion::Failed,
            reason: Some(reason.to_string()),
        }
    }
}

/// How a task ended.
struct Ended {
    conclusion: Conclusion,
    images: BTreeSet<String>,
}

/// Runs `given` until it ends or `stop` tells it to, and reports it to its
/// server.
///
/// # Errors
///
/// Fails when a line cannot be written; the task is reported before.
pub async fn run<O: Output>(
    mut inputs: JobInputs<O>,
    given: &GivenTask,
    mut stop: watch::Receiver<Stop>,
) -> io::Result<()> {
    let (display_name, steps, mut ready) = prepare(&mut inputs, given).await;
    let warning = ready.as_mut().ok().and_then(|ready| ready.warning.take());
    let names = JobNames {
        plan_id: new_guid().map_err(io::Error::other)?,
        job_id: new_guid().map_err(io::Error::other)?,
        display_name,
    };
    let name = printable(&names.display_name);
    let event = |result| JobEvent {
        name: &names.display_name,
        result,
    };
    let line = format!("Running job: {name}");
    let started = inputs.output.log_job(LogLevel::Info, event(None), &line);
    let guard = RunningJobGuard::start(Rc::clone(&inputs.settings.metrics));
    let body = ready.as_ref().ok().map(|ready| &ready.body);
    let server = Some((given.server_type, given.server_url.as_str()));
    let (recorder, kept) = job::start_history(&mut inputs, &names, body, server).await;
    let mut failures: Failures = warning.into_iter().collect();
    // Boxed, so the future of the job holds a pointer to it.
    let ended = Box::pin(report(
        &inputs,
        given,
        (&names, &steps, ready),
        &mut stop,
        recorder.as_ref(),
        &mut failures,
    ));
    let ended = ended.await;
    failures.extend(setup::cache_failures(&inputs.settings));
    let outcome = Outcome::Completed(ended.conclusion);
    guard.finish(job::metric_result(outcome));
    started?;
    kept?;
    for (level, failure) in failures {
        inputs.output.log(level, &printable(&failure))?;
    }
    job::finish_history(&mut inputs, recorder, outcome).await?;
    Box::pin(job::remove_old_images(
        &mut inputs,
        &ended.images,
        &mut stop,
    ))
    .await?;
    let result = result_name(ended.conclusion);
    let line = format!("Job {name} completed with result: {result}");
    let event = event(Some(result));
    inputs.output.log_job(LogLevel::Info, event, &line)
}

/// The name of the job, the records of its steps, and what it starts with. The
/// settings of `inputs` become those of the place where it runs.
async fn prepare<O>(
    inputs: &mut JobInputs<O>,
    given: &GivenTask,
) -> (String, Vec<String>, Result<Ready, Refusal>) {
    let job = match job_of(&given.task, given.server_type, &given.server_url) {
        Ok(job) => job,
        Err(error) => {
            let id = given.task.context.get("job");
            let id = id.and_then(|id| id.as_str()).unwrap_or_default();
            return (id.to_owned(), Vec::new(), Err(Refusal::failed(&error)));
        }
    };
    let contexts = job.body.context_data.iter();
    let contexts = Contexts::new(contexts.map(|(name, value)| (name.as_str(), value.as_ref())));
    let templates = Templates::new(&job.body.file_table, &contexts, Functions::Job);
    let name = templates.step_display_name(Some(&job.name)).ok().flatten();
    let name = name.filter(|name| !name.trim().is_empty());
    let name = name.unwrap_or_else(|| job.id.clone());
    let unit = inputs.settings.step_timeout_unit;
    let limit = check(&job, &given.task.needs, &contexts, unit).await;
    let ready = async {
        let limit = limit?;
        let place = (inputs.work_name.as_str(), given.labels.as_slice());
        let settings = settle(Rc::clone(&inputs.settings), place, &job).await;
        inputs.settings = settings.map_err(|error| Refusal::failed(&error))?;
        let mut body = job.body.clone();
        if let Some(capabilities) = &given.capabilities {
            let variable = gitea_contexts::literals([(CAPABILITIES, capabilities.as_str())]);
            body.environment_variables.push(variable);
        }
        let mode = job.cache_mode.as_deref();
        let warning = begin_cache_use(inputs, given, mode, &mut body).await;
        Ok(Ready {
            body,
            limit,
            warning,
        })
    };
    let ready = ready.await;
    let steps = job.body.steps.iter().map(|step| step.id.clone());
    (name, steps.collect(), ready)
}

/// Gives the job the use of the local cache server, unless a setting turns
/// it off: its own server keeps no caches. `body` gets the mode of the
/// caches. Returns the warning when the server cannot be used.
async fn begin_cache_use<O>(
    inputs: &mut JobInputs<O>,
    given: &GivenTask,
    mode: Option<&str>,
    body: &mut JobBody,
) -> Option<(LogLevel, String)> {
    let settings = Rc::clone(&inputs.settings);
    let server = settings.cache_server.server_for(&inputs.work_name, true)?;
    let context = gitea_contexts::restored(&given.task.context);
    let opened = match CacheUse::of(&given.server_url, &context, mode) {
        Ok(caches) => {
            let mode = VariableValue::Plain(caches.mode);
            body.variables.push((CACHE_MODE.to_owned(), mode));
            server.open_for(caches.access, &settings.env).await
        }
        Err(reason) => Err(reason),
    };
    setup::use_lease(inputs, opened)
}

/// Whether `job` runs, and how long it may take.
async fn check(
    job: &GiteaJob,
    needs: &BTreeMap<String, Need>,
    contexts: &Contexts<'_>,
    unit: Duration,
) -> Result<Option<Limit>, Refusal> {
    let files = &job.body.file_table;
    let condition = Token::new(TokenValue::Expression(job.condition.clone()));
    let templates = Templates::new(files, contexts, Functions::Step);
    let evaluate = || templates.step_if(Some(&condition), status_of(needs));
    let is_wanted = searched(contexts, None, evaluate).await;
    let is_wanted = is_wanted.map_err(|error| Refusal {
        conclusion: Conclusion::Skipped,
        reason: Some(format!(
            "Error when evaluating 'if' for job '{}'. {error}",
            job.id
        )),
    })?;
    if !is_wanted {
        return Err(Refusal {
            conclusion: Conclusion::Skipped,
            reason: None,
        });
    }
    let minutes = Templates::new(files, contexts, Functions::Job)
        .step_timeout(job.timeout_minutes.as_ref())
        .map_err(|error| {
            Refusal::failed(&format!(
                "Error when evaluating 'timeout-minutes' for job '{}'. {error}",
                job.id
            ))
        })?;
    let times = u32::try_from(minutes).ok().filter(|times| *times > 0);
    Ok(times.map(|times| Limit {
        time: unit.saturating_mul(times),
        minutes,
    }))
}

/// What the status functions in the `if` of a job read: whether the jobs that
/// it needs succeeded.
fn status_of(needs: &BTreeMap<String, Need>) -> JobStatus {
    let mut results = needs.values().map(|need| need.result);
    if results.clone().any(|result| result == TaskResult::Failure) {
        JobStatus::Failure
    } else if results.all(|result| result == TaskResult::Success) {
        JobStatus::Success
    } else {
        JobStatus::Skipped
    }
}

/// Runs a job that is ready, or writes why it is not, and sends the log and
/// the state of the task until the server has its end.
async fn report<O: Output>(
    inputs: &JobInputs<O>,
    given: &GivenTask,
    (names, steps, ready): (&JobNames, &[String], Result<Ready, Refusal>),
    stop: &mut watch::Receiver<Stop>,
    recorder: Option<&Rc<Recorder>>,
    failures: &mut Failures,
) -> Ended {
    let settings = &inputs.settings;
    let noted = Rc::new(RefCell::new(Failures::new()));
    // Without a directory the task has no log, but still a result.
    let (dir, ready) = match setup::log_dir(settings, recorder) {
        Ok(dir) => (dir, ready),
        Err(error) => {
            noted.borrow_mut().push(failed_to_run(&error));
            (settings.pages.clone(), Err(Refusal::failed(&error)))
        }
    };
    let canceller = Canceller::new(settings.cancel_timeout);
    let told = canceller.subscribe();
    let ended = Rc::new(Cell::new(TaskResult::Unspecified));
    let sender = GiteaSender::new(GiteaTask {
        client: settings.own_client(&inputs.client).clone(),
        gitea: given.gitea.clone(),
        identity: given.identity.clone(),
        id: given.task.id,
        dir: dir.clone(),
        job_id: names.job_id.clone(),
        steps: steps.to_vec(),
        summaries: gitea_contexts::summary_place(
            &given.task,
            given.server_type,
            &given.identity,
            given.capabilities.as_deref(),
        ),
        keep_step_logs: recorder.is_some(),
        pause: settings.pause,
        report: note_in(&noted),
        ended: {
            let (ended, canceller) = (Rc::clone(&ended), canceller.clone());
            Box::new(move |result| {
                ended.set(result);
                canceller.cancel(CANCEL_LIMIT);
            })
        },
    });
    let queues = Queues::new(Recorded {
        inner: sender,
        recorder: recorder.cloned(),
    });
    let ran = RefCell::new(Ran::new(Reached::NotSetUp));
    let limit = ready.as_ref().ok().and_then(|ready| ready.limit.as_ref());
    let beside = async {
        let watching = watch_over(stop, limit, &canceller, &ran);
        tokio::join!(queues.sender().inner.run(), watching);
        pending::<Infallible>().await
    };
    let place = (&queues, dir.as_path());
    let steps = async {
        let refusal = match &ready {
            Ok(ready) => {
                let job = (names, &ready.body);
                let ran = setup::run_in(inputs, job, place, &noted, (&told, &ran));
                return Box::pin(ran).await;
            }
            Err(refusal) => refusal,
        };
        let errors = write_refusal(inputs, given, names, place, refusal.reason.as_deref());
        ran.borrow_mut().job_errors = errors.await?;
        Ok(())
    };
    let written = tokio::select! {
        biased;
        written = steps => written,
        never = beside => match never {},
    };
    if let Err(error) = written {
        noted.borrow_mut().push(failed_to_run(&error));
    }
    let ran = ran.into_inner();
    let conclusion = match (ended.get(), &ready) {
        (TaskResult::Unspecified, Ok(_)) => concluded(&ran, *told.borrow()),
        (TaskResult::Unspecified, Err(refusal)) => refusal.conclusion,
        (result, _) => conclusion_from(result),
    };
    let outputs = ran.job_outputs.into_iter();
    let outputs = outputs.map(|(name, output)| (name, output.value)).collect();
    let now = (settings.clock)();
    let sender = &queues.sender().inner;
    if let Err(error) = sender.finish(result_from(conclusion), &outputs, now).await {
        let line = format!("The end of the job was not reported: {error}");
        noted.borrow_mut().push((LogLevel::Error, line));
    }
    if let Err(error) = setup::remove_if_empty(&dir) {
        noted
            .borrow_mut()
            .push((LogLevel::Error, error.to_string()));
    }
    if let Some(recorder) = recorder {
        recorder.set_errors(ran.job_errors);
    }
    failures.append(&mut noted.borrow_mut());
    Ended {
        conclusion,
        images: ran.images,
    }
}

fn failed_to_run(error: &SetupError) -> (LogLevel, String) {
    let line = format!("The steps of the job were not run: {error}");
    (LogLevel::Error, line)
}

/// Puts each failure of a call into `noted`.
fn note_in(noted: &Rc<RefCell<Failures>>) -> Box<dyn Fn(&QueueError)> {
    let noted = Rc::clone(noted);
    Box::new(move |error| {
        let line = format!("A call for the log of a job failed: {error}");
        noted.borrow_mut().push((setup::level_of(error), line));
    })
}

/// Cancels the steps when `stop` tells the job to stop or its time is over.
async fn watch_over(
    stop: &mut watch::Receiver<Stop>,
    limit: Option<&Limit>,
    canceller: &Canceller,
    ran: &RefCell<Ran>,
) {
    let over = async {
        match limit {
            Some(limit) => {
                tokio::time::sleep(limit.time).await;
                limit.minutes
            }
            None => pending().await,
        }
    };
    tokio::select! {
        biased;
        () = signalled(stop) => {}
        minutes = over => {
            let reason = format!(
                "The job has exceeded the maximum execution time of {minutes} minutes."
            );
            ran.borrow_mut().stopped = Some(reason);
            canceller.cancel(CANCEL_LIMIT);
            signalled(stop).await;
        }
    }
    canceller.cancel(CANCEL_LIMIT);
    let told = *stop.borrow();
    if told == Stop::Shutdown {
        ran.borrow_mut()
            .stopped
            .get_or_insert_with(|| SHUTDOWN_SIGNAL.to_owned());
        canceller.shorten(SHUTDOWN_LIMIT).await;
    } else if stop
        .wait_for(|stop| *stop == Stop::CancelTimeout)
        .await
        .is_ok()
    {
        canceller.cut();
    }
}

/// Writes the log of a job that does not start: its reason, or that its `if` is
/// false. Returns the errors in it, without the secrets of the task.
async fn write_refusal<O>(
    inputs: &JobInputs<O>,
    given: &GivenTask,
    names: &JobNames,
    (queues, dir): (&Queues<Recorded<GiteaSender>>, &Path),
    reason: Option<&str>,
) -> Result<Vec<String>, SetupError> {
    let settings = &inputs.settings;
    let secrets = given.task.secrets.values().map(Secret::expose);
    let secrets = secrets.filter(|secret| !secret.is_empty());
    let mut hidden = settings.host_secrets.clone();
    hidden.extend(secrets.map(str::to_owned));
    let masker = setup::masker(&JobBody::default(), &hidden).await?;
    let written = queues.serve(async {
        let mut timeline = Timeline::new(queues, masker, dir, &names.job_id, settings.clock)?;
        if let Some(reason) = reason {
            timeline.job_error(reason)?;
        } else {
            let name = &names.display_name;
            timeline.job_output(&format!("Skipping job '{name}': its 'if' is false."))?;
        }
        timeline.end()
    });
    let annotations = written.await?.job_annotations.into_iter();
    Ok(annotations.map(|annotation| annotation.message).collect())
}

/// The conclusion of a job that ran as far as `ran`. A stop that came after
/// the last step does not change it.
fn concluded(ran: &Ran, told: Stop) -> Conclusion {
    match (ran.stop.unwrap_or(told), ran.reached) {
        (Stop::Run, Reached::Completed(result)) => conclusion_of(result),
        (Stop::Run, _) => Conclusion::Failed,
        _ => Conclusion::Canceled,
    }
}

const fn result_from(conclusion: Conclusion) -> TaskResult {
    match conclusion {
        Conclusion::Succeeded | Conclusion::SucceededWithIssues => TaskResult::Success,
        Conclusion::Failed | Conclusion::Abandoned => TaskResult::Failure,
        Conclusion::Canceled => TaskResult::Cancelled,
        Conclusion::Skipped => TaskResult::Skipped,
    }
}

/// The conclusion that the server gave a task.
const fn conclusion_from(result: TaskResult) -> Conclusion {
    match result {
        TaskResult::Success => Conclusion::Succeeded,
        TaskResult::Failure | TaskResult::Unspecified => Conclusion::Failed,
        TaskResult::Cancelled => Conclusion::Canceled,
        TaskResult::Skipped => Conclusion::Skipped,
    }
}

#[cfg(test)]
#[path = "gitea_run_tests.rs"]
mod tests;
