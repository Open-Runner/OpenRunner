//! Writes how the expressions of a template came to their results to the log
//! of a step, as debug lines.

use std::cell::RefCell;
use std::fmt::Display;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use openrunner_template::{Contexts, HashFound, HashSearch, Trace};
use openrunner_worker::log::LogError;
use openrunner_worker::process::Cancel;
use openrunner_worker::queue::Sender;
use openrunner_worker::timeline::{StepRun, Timeline};

use crate::script::{Outcome, Sink, error};
use crate::steps::ScriptSink;

/// The log of a step while its templates are evaluated.
pub(crate) struct ExpressionLog<'l> {
    wanted: bool,
    log: RefCell<&'l mut dyn Sink>,
    /// The lines of the evaluation that runs now. An evaluation that has to
    /// run again drops them.
    lines: RefCell<Vec<String>>,
}

impl<'l> ExpressionLog<'l> {
    pub(crate) fn new(log: &'l mut dyn Sink) -> Self {
        Self {
            wanted: log.writes_debug(),
            log: RefCell::new(log),
            lines: RefCell::default(),
        }
    }

    /// The trace of the templates; none when the log drops debug lines.
    pub(crate) fn trace(&self) -> Option<&dyn Trace> {
        if self.wanted { Some(self) } else { None }
    }

    /// Writes the lines that wait.
    fn flush(&self) {
        for line in self.lines.take() {
            self.log.borrow_mut().debug(&line);
        }
    }
}

impl Drop for ExpressionLog<'_> {
    fn drop(&mut self) {
        self.flush();
    }
}

impl Trace for ExpressionLog<'_> {
    fn mask(&self, text: &str) -> String {
        self.log.borrow().mask(text)
    }

    fn line(&self, text: &str) {
        self.lines.borrow_mut().push(text.to_owned());
    }
}

/// The result of `evaluate`, whose templates write to the log of `step`.
///
/// # Errors
///
/// The first line that cannot be written.
pub(crate) fn traced<S: Sender, T>(
    timeline: &mut Timeline<'_, S>,
    step: &mut StepRun,
    evaluate: impl FnOnce(&ExpressionLog<'_>) -> T,
) -> Result<T, LogError> {
    let mut sink = ScriptSink::new(timeline, step);
    let value = evaluate(&ExpressionLog::new(&mut sink));
    sink.finish().map(|()| value)
}

/// The result of `evaluate`, which reads `values` and writes to `log`. Each
/// search of a `hashFiles` in it runs on another thread, because this one
/// serves every job; then `evaluate` runs again with the result.
pub(crate) async fn searched<T>(
    values: &Contexts<'_>,
    log: Option<&ExpressionLog<'_>>,
    mut evaluate: impl FnMut() -> T,
) -> T {
    if let Some(log) = log {
        log.flush();
    }
    loop {
        values.defer_searches();
        let value = evaluate();
        let wanted = values.wanted_searches();
        if wanted.is_empty() {
            return value;
        }
        if let Some(log) = log {
            log.lines.take();
        }
        for search in wanted {
            let found = found(search.clone()).await;
            values.give_search(search, found);
        }
    }
}

/// Does the work of [`searched`] until `cancel` fires, and ends the search
/// then.
///
/// # Errors
///
/// [`Outcome::Canceled`] when it fired, and the error of `evaluate`.
pub(crate) async fn searched_until<T, E: Display>(
    cancel: &mut Cancel<'_>,
    values: &Contexts<'_>,
    log: &ExpressionLog<'_>,
    evaluate: impl FnMut() -> Result<T, E>,
) -> Result<T, Outcome> {
    let evaluated = async {
        let value = searched(values, Some(log), evaluate).await;
        value.map_err(|failure| error(&failure))
    };
    tokio::select! {
        biased;
        value = evaluated => value,
        () = cancel.wait() => Err(Outcome::Canceled),
    }
}

/// Ends a search when nobody waits for it any more.
struct StopOnDrop(Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

async fn found(search: HashSearch) -> HashFound {
    let guard = StopOnDrop(Arc::default());
    let stopped = Arc::clone(&guard.0);
    let running = search.clone();
    let found = tokio::task::spawn_blocking(move || running.run(&stopped)).await;
    drop(guard);
    found.unwrap_or_else(|_| search.failed())
}

/// Does the work of [`traced`] for an expression of a step, which can search
/// files.
///
/// # Errors
///
/// The first line that cannot be written.
pub(crate) async fn traced_step<S: Sender, T>(
    timeline: &mut Timeline<'_, S>,
    step: &mut StepRun,
    values: &Contexts<'_>,
    mut evaluate: impl FnMut(&ExpressionLog<'_>) -> T,
) -> Result<T, LogError> {
    let mut sink = ScriptSink::new(timeline, step);
    let value = {
        let log = ExpressionLog::new(&mut sink);
        searched(values, Some(&log), || evaluate(&log)).await
    };
    sink.finish().map(|()| value)
}
