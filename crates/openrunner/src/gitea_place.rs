//! Where the job of a Gitea server runs: its `runs-on` picks a label of the
//! registration, and the label names the host or an image.

use std::rc::Rc;
use std::time::Duration;

use openrunner_expr::eq_ignore_case;

use crate::config::ExecutionPolicy;
use crate::doctor;
use crate::gitea_job::GiteaJob;
use crate::gitea_labels::{self, Label, Place};
use crate::setup::JobSettings;

/// How long the docker engine has to answer whether it is there.
const DOCKER_LIMIT: Duration = Duration::from_secs(5);

/// Why a job has no place.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PlaceError {
    #[error(
        "The label '{0}' runs its jobs on the host, but execution_mode of this registration is 'container'"
    )]
    Host(String),
    #[error(
        "The label '{0}' runs its jobs in a container, but execution_mode of this registration is 'host'"
    )]
    Container(String),
}

/// `settings` for `job`, a job of the registration `work_name` with `labels`.
/// An execution mode other than `auto` is a limit that no label passes.
///
/// # Errors
///
/// Fails when the label of the job names a place that the execution mode
/// does not allow.
pub async fn settle(
    settings: Rc<JobSettings>,
    (work_name, labels): (&str, &[String]),
    job: &GiteaJob,
) -> Result<Rc<JobSettings>, PlaceError> {
    let env = &settings.env;
    let has_docker = async || !cfg!(windows) && doctor::has_engine(env, DOCKER_LIMIT).await;
    let policy = settings.execution_policy(work_name);
    let (policy, image) = place(policy, labels, job, has_docker).await?;
    let mut own = JobSettings::clone(&settings);
    own.registration_execution_modes
        .insert(work_name.to_owned(), policy);
    if let Some(image) = image {
        own.image = image;
    }
    Ok(Rc::new(own))
}

/// The execution mode of `job`, and the image of its container when a label
/// names one.
async fn place(
    policy: ExecutionPolicy,
    labels: &[String],
    job: &GiteaJob,
    has_docker: impl AsyncFnOnce() -> bool,
) -> Result<(ExecutionPolicy, Option<String>), PlaceError> {
    let labels = labels
        .iter()
        .filter_map(|text| gitea_labels::parse(text).ok());
    let labels: Vec<Label> = labels.collect();
    let Some(label) = picked(&labels, &job.runs_on) else {
        return Ok((without_label(policy, &labels, has_docker).await, None));
    };
    match (&label.place, policy) {
        (Place::Container(_), ExecutionPolicy::Host) => {
            Err(PlaceError::Container(label.name.clone()))
        }
        (Place::Container(image), _) => Ok((ExecutionPolicy::Container, Some(image.clone()))),
        // A job with a container of its own runs in it under every label.
        (Place::Host, ExecutionPolicy::Container) if job.body.job_container.is_none() => {
            Err(PlaceError::Host(label.name.clone()))
        }
        (Place::Host, _) => Ok((policy, None)),
    }
}

/// The label that `runs_on` names: the first name with a label of the same
/// case, else the first with one of another case. Of two labels with one name
/// the last counts.
fn picked<'a>(labels: &'a [Label], runs_on: &[String]) -> Option<&'a Label> {
    let find = |same: fn(&str, &str) -> bool| {
        let label = |name: &String| labels.iter().rev().find(|label| same(&label.name, name));
        runs_on.iter().find_map(label)
    };
    find(|label, name| label == name).or_else(|| find(eq_ignore_case))
}

/// The execution mode of a job that names no label: a container if the
/// registration has a label for containers or the machine has docker.
async fn without_label(
    policy: ExecutionPolicy,
    labels: &[Label],
    has_docker: impl AsyncFnOnce() -> bool,
) -> ExecutionPolicy {
    let in_container = |label: &Label| matches!(label.place, Place::Container(_));
    if policy != ExecutionPolicy::Auto {
        return policy;
    }
    if labels.iter().any(in_container) || has_docker().await {
        return ExecutionPolicy::Container;
    }
    policy
}

#[cfg(test)]
#[path = "gitea_place_tests.rs"]
mod tests;
