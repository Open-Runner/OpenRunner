//! What becomes of the workspace between two jobs of a registration.
//!
//! A job that keeps its workspace finds the files of the job before it. Every
//! other job starts and ends with an empty one. A [`MARKER`] beside the
//! workspace tells that the last job was not to keep it, so its files go also
//! when that job did not come to its end.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use openrunner_worker::log::LogError;
use openrunner_worker::prepare::{self, MARKER};
use openrunner_worker::queue::Sender;
use openrunner_worker::timeline::{StepRun, Timeline};

use crate::set_up::Prepared;

/// Who finds the files that stay after the end of a job.
const NEXT_JOB: &str = "The next job";
const THIS_JOB: &str = "This job";

/// How many of the paths that stay a warning names.
const NAMED: usize = 5;

/// Gives the job its workspace: with the files of the job before it when both
/// keep theirs, else empty. The inner error is the text for "Set up job".
///
/// # Errors
///
/// The log could not be written.
pub(crate) async fn begin<S: Sender>(
    timeline: &mut Timeline<'_, S>,
    step: &mut StepRun,
    prepared: &Prepared,
) -> Result<Result<(), String>, LogError> {
    let marker = prepared.pipeline_dir.join(MARKER);
    let keeps = prepared.keeps_workspace();
    if keeps && !marker.exists() {
        return Ok(Ok(()));
    }
    let is_empty = empty(timeline, step, &prepared.workspace, THIS_JOB).await?;
    let result = match (keeps, is_empty) {
        (false, _) => fs::write(&marker, ""),
        (true, true) => fs::remove_file(&marker),
        // The next job tries it again.
        (true, false) => Ok(()),
    };
    Ok(result.map_err(|error| not_marked(&marker, &error)))
}

fn not_marked(marker: &Path, error: &io::Error) -> String {
    let marker = marker.display();
    format!("The workspace could not be prepared: '{marker}': {error}")
}

/// Empties the workspace `used` that a job on the host does not keep.
///
/// # Errors
///
/// The log could not be written.
pub(crate) async fn finish<S: Sender>(
    timeline: &mut Timeline<'_, S>,
    step: &mut StepRun,
    used: Option<&Path>,
) -> Result<(), LogError> {
    if let Some(used) = used {
        empty(timeline, step, used, NEXT_JOB).await?;
    }
    Ok(())
}

/// Empties `workspace`; returns whether nothing is left in it. What cannot be
/// removed is a warning of `step`, since the job that `finder` names finds
/// it, and does not change the result of the job.
async fn empty<S: Sender>(
    timeline: &mut Timeline<'_, S>,
    step: &mut StepRun,
    workspace: &Path,
    finder: &str,
) -> Result<bool, LogError> {
    let shown = workspace.display();
    timeline.debug(step, &format!("Cleaning the workspace: {shown}"))?;
    let left = match prepare::empty(workspace).await {
        Ok(left) if left.is_empty() => return Ok(true),
        Ok(left) => left,
        Err(error) => {
            let text = format!("The workspace '{shown}' could not be cleaned: {error}");
            timeline.warning(step, &text)?;
            return Ok(false);
        }
    };
    let names = names(&left, workspace);
    let text = format!(
        "The workspace holds files that could not be removed. {finder} can find them: {names}"
    );
    timeline.warning(step, &text)?;
    Ok(false)
}

/// The first of the paths `left` in `dir`, for a warning.
pub(crate) fn names(left: &[PathBuf], dir: &Path) -> String {
    let names = left.iter().take(NAMED).map(|path| {
        let inside = path.strip_prefix(dir).unwrap_or(path);
        format!("'{}'", inside.display())
    });
    let names = names.collect::<Vec<_>>().join(", ");
    let more = if left.len() > NAMED { ", ..." } else { "" };
    format!("{names}{more}")
}
