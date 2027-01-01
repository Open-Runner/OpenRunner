//! Sends the log and the state of a task to a Gitea server while the job runs.
//!
//! The log of a task is one stream of numbered lines, and the state of each
//! step names its place there. Lines that the server does not have yet wait in
//! the block files of the job log, so an outage takes no memory. A block file
//! goes once the server has all its lines.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::future::ready;
use std::io::{self, BufRead as _, BufReader, Read as _, Seek as _, SeekFrom, Write as _};
use std::ops::Range;
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use openrunner_protocol::gitea::{
    Gitea, GiteaError, Identity, LogPart, LogRow, StepState, SummaryPlace, TaskResult, TaskState,
    Utc,
};
use openrunner_protocol::results::Step;
use openrunner_protocol::retry::random_millis;
use openrunner_protocol::timestamp::parse_utc;
use reqwest::Client;
use tokio::sync::Notify;
use tokio::time::Instant;

use crate::blocking::off_thread;
use crate::file_commands::SUMMARY_SIZE_LIMIT;
use crate::log::BOM;
use crate::queue::{self, QueueError, Record, RecordState, Sender, Upload, UploadKind};

/// The most bytes of JSON in one request with log lines.
pub const MAX_PART_BYTES: usize = 512 * 1024;

/// The longest line that the server keeps; the rest is cut.
pub const MAX_ROW_BYTES: usize = 64 * 1024;

/// So many waiting lines are sent at once.
pub const PART_LINES: i64 = 100;

/// The longest wait of a line.
pub const LOG_DELAY: Duration = Duration::from_secs(3);

/// The state is sent this often also without a change, because the server
/// gives up a task that is silent. A failed call waits as long.
pub const STATE_INTERVAL: Duration = Duration::from_secs(5);

/// The tries of each part of the last report, and the time in which a new one
/// starts.
const LAST_TRIES: u32 = 10;
const LAST_LIMIT: Duration = Duration::from_secs(30);

/// The wait before a summary is sent once more.
const SUMMARY_RETRY: Duration = Duration::from_secs(1);

/// The end of the name of a file with the summaries of one step.
const SUMMARIES: &str = ".summaries";

/// The end of a summary that is cut.
const CUT_NOTE: &str =
    "\n\n---\n\n*Job summary truncated: it exceeded the maximum allowed size.*\n";

/// Room for what is around the lines in a request.
const PART_FRAME: usize = 256;

/// The length of the time before a line in a block file.
const TIME_LENGTH: usize = 28;

/// A task and the place of its log.
pub struct GiteaTask {
    pub client: Client,
    pub gitea: Gitea,
    pub identity: Identity,
    pub id: i64,
    /// The directory of the block files, and the record that names those of
    /// the job log.
    pub dir: PathBuf,
    pub job_id: String,
    /// The records of the steps of the workflow, in their order there.
    pub steps: Vec<String>,
    /// Where the summaries of the steps go; none for a server without them.
    pub summaries: Option<SummaryPlace>,
    /// Whether the block files of the step logs stay.
    pub keep_step_logs: bool,
    pub pause: fn(Duration) -> Duration,
    /// Where a failure goes.
    pub report: Box<dyn Fn(&QueueError)>,
    /// Hears once that the server ended the task, and how.
    pub ended: Box<dyn Fn(TaskResult)>,
}

/// The place after a line in the block files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Cursor {
    file: u32,
    offset: u64,
    /// The time of the line, which counts for a line without one.
    time: SystemTime,
}

/// The next lines of the log.
struct Part {
    rows: Vec<LogRow>,
    /// The place after each row.
    after: Vec<Cursor>,
    end: Cursor,
    /// Whether there is more to read already.
    is_cut: bool,
}

/// What the server has to know, and what it knows.
struct Progress {
    task: TaskState,
    /// The step whose lines came last.
    last_step: Option<usize>,
    /// The lines written, and those that the server has.
    lines: i64,
    sent: i64,
    cursor: Cursor,
    waiting_since: Option<Instant>,
    changed: bool,
    urgent: bool,
    reported_at: Instant,
}

/// Reports one task. [`Self::run`] goes on beside the steps, and
/// [`Self::finish`] comes after them.
pub struct GiteaSender {
    task: GiteaTask,
    progress: RefCell<Progress>,
    wake: Notify,
    failing: Cell<bool>,
    ended: Cell<TaskResult>,
}

impl GiteaSender {
    #[must_use]
    pub fn new(task: GiteaTask) -> Self {
        let state = TaskState {
            id: task.id,
            result: TaskResult::Unspecified,
            started_at: None,
            stopped_at: None,
            steps: (0..).zip(&task.steps).map(|(id, _)| waiting(id)).collect(),
        };
        let progress = Progress {
            task: state,
            last_step: None,
            lines: 0,
            sent: 0,
            cursor: Cursor {
                file: 1,
                offset: 0,
                time: UNIX_EPOCH,
            },
            waiting_since: None,
            changed: false,
            urgent: false,
            reported_at: Instant::now(),
        };
        Self {
            task,
            progress: RefCell::new(progress),
            wake: Notify::new(),
            failing: Cell::new(false),
            ended: Cell::new(TaskResult::Unspecified),
        }
    }

    /// Sends what is new until the caller drops it, or until the server ends
    /// the task. It can stop at any point: the server answers with the lines
    /// that it has.
    pub async fn run(&self) {
        while self.ended.get() == TaskResult::Unspecified {
            self.wait().await;
            let sent = self.send_news().await;
            self.note(sent);
        }
        std::future::pending::<()>().await;
    }

    /// Sends the rest of the log, then `outputs` and the state with `result`,
    /// or with the one that the server gave the task.
    ///
    /// # Errors
    ///
    /// The last failure of the part that never arrived.
    pub async fn finish(
        &self,
        result: TaskResult,
        outputs: &BTreeMap<String, String>,
        now: SystemTime,
    ) -> Result<(), QueueError> {
        let summaries = self.remove_summaries().await;
        let result = match self.ended.get() {
            TaskResult::Unspecified => result,
            ended => ended,
        };
        close(&mut self.progress.borrow_mut().task, result, Utc(now));
        let log = self.persist(async || self.send_rest().await).await;
        let state = self
            .persist(async || self.send_state(outputs).await.map(drop))
            .await;
        log.and(state).and(summaries)
    }

    /// Waits until something has to be sent.
    async fn wait(&self) {
        loop {
            let woken = self.wake.notified();
            let deadline = {
                let mut progress = self.progress.borrow_mut();
                let is_urgent = !self.failing.get() && progress.urgent;
                if is_urgent || progress.deadline(self.failing.get()) <= Instant::now() {
                    progress.urgent = false;
                    return;
                }
                progress.deadline(self.failing.get())
            };
            tokio::select! {
                () = woken => {}
                () = tokio::time::sleep_until(deadline) => {}
            }
        }
    }

    /// Every new line, and the state after each part of them: only the state
    /// tells the server which step the lines belong to. It is sent also when
    /// the lines are refused, because only its answer tells that the server
    /// ended the task, and such a server takes no line any more.
    async fn send_news(&self) -> Result<(), QueueError> {
        loop {
            self.progress.borrow_mut().waiting_since = None;
            let sent = self.send_next().await;
            if self.progress.borrow().needs_report() {
                let told = self.send_running().await;
                // The refused lines are the cause that is reported.
                if sent.is_ok() {
                    told?;
                }
            }
            if !sent? || self.ended.get() != TaskResult::Unspecified {
                return Ok(());
            }
        }
    }

    /// The next part of the new lines; whether there is more to read already.
    async fn send_next(&self) -> Result<bool, QueueError> {
        let part = self.read().await?;
        let is_cut = part.is_cut;
        if !part.rows.is_empty() {
            self.send_part(part, false).await?;
        }
        Ok(is_cut)
    }

    async fn send_rest(&self) -> Result<(), QueueError> {
        loop {
            let part = self.read().await?;
            let is_last = !part.is_cut;
            if self.send_part(part, is_last).await? && is_last {
                let cursor = self.progress.borrow().cursor;
                return self.remove(cursor.file..cursor.file + 1).await;
            }
        }
    }

    async fn read(&self) -> Result<Part, QueueError> {
        let (dir, job_id) = (self.task.dir.clone(), self.task.job_id.clone());
        let cursor = self.progress.borrow().cursor;
        let part = off_thread(move || read_part(&dir, &job_id, cursor)).await;
        part.map_err(QueueError::Read)
    }

    /// Sends `part` and goes past the lines that the server has then; whether
    /// these are all.
    async fn send_part(&self, part: Part, is_last: bool) -> Result<bool, QueueError> {
        let index = self.progress.borrow().sent;
        let request = LogPart {
            task_id: self.task.id,
            index,
            rows: &part.rows,
            no_more: is_last,
        };
        let task = &self.task;
        let call = task
            .gitea
            .update_log(&task.client, &task.identity, &request);
        let taken = call.await? - index;
        if taken < 0 || (taken == 0 && !part.rows.is_empty()) {
            return Err(QueueError::LogRefused);
        }
        let taken = usize::try_from(taken).map_or(part.rows.len(), |n| n.min(part.rows.len()));
        let is_whole = taken == part.rows.len();
        let cursor = if is_whole {
            part.end
        } else {
            part.after[taken - 1]
        };
        let old = {
            let mut progress = self.progress.borrow_mut();
            progress.sent += i64::try_from(taken).unwrap_or(i64::MAX);
            progress.changed = true;
            std::mem::replace(&mut progress.cursor, cursor)
        };
        self.remove(old.file..cursor.file).await?;
        Ok(is_whole)
    }

    /// Removes block files of the job log that are not needed any more.
    async fn remove(&self, files: Range<u32>) -> Result<(), QueueError> {
        for file in files {
            self.remove_file(block_path(&self.task.dir, &self.task.job_id, file))
                .await?;
        }
        Ok(())
    }

    async fn remove_file(&self, path: PathBuf) -> Result<(), QueueError> {
        let removed = off_thread(move || match fs::remove_file(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            removed => removed,
        });
        removed.await.map_err(QueueError::Remove)
    }

    async fn send_running(&self) -> Result<(), QueueError> {
        let result = self.send_state(&BTreeMap::new()).await?;
        if result != TaskResult::Unspecified && self.ended.get() == TaskResult::Unspecified {
            self.ended.set(result);
            (self.task.ended)(result);
        }
        Ok(())
    }

    /// Sends the state and `outputs`, of which the server has to take all;
    /// the result that the server has for the task.
    async fn send_state(
        &self,
        outputs: &BTreeMap<String, String>,
    ) -> Result<TaskResult, QueueError> {
        let (state, started) = {
            let mut progress = self.progress.borrow_mut();
            progress.changed = false;
            (progress.task.clone(), Instant::now())
        };
        let task = &self.task;
        let call = task
            .gitea
            .update_task(&task.client, &task.identity, &state, outputs);
        let answer = call.await;
        let mut progress = self.progress.borrow_mut();
        match answer {
            Ok(answer) => {
                progress.reported_at = started;
                let taken = answer.sent_outputs;
                let missing = outputs.keys().filter(|name| !taken.contains(name));
                let missing: Vec<String> = missing.cloned().collect();
                if !missing.is_empty() {
                    return Err(QueueError::OutputsRefused(missing));
                }
                Ok(answer.result)
            }
            Err(error) => {
                progress.changed = true;
                Err(error.into())
            }
        }
    }

    /// Reports the first failure of an outage; the next pass tries again.
    fn note(&self, sent: Result<(), QueueError>) {
        let is_first = !self.failing.replace(sent.is_err());
        if let Err(error) = sent {
            self.progress.borrow_mut().reported_at = Instant::now();
            if is_first {
                (self.task.report)(&QueueError::Later(Box::new(error)));
            }
        }
    }

    async fn persist(
        &self,
        report: impl AsyncFn() -> Result<(), QueueError>,
    ) -> Result<(), QueueError> {
        let end = Instant::now() + LAST_LIMIT;
        let mut tried = 0;
        loop {
            let sent = report().await;
            tried += 1;
            if sent.is_ok() || tried == LAST_TRIES || Instant::now() >= end {
                return sent;
            }
            let wait = (100 << (tried - 1)) + random_millis(0..100);
            tokio::time::sleep((self.task.pause)(Duration::from_millis(wait))).await;
        }
    }

    /// Sends the summary in `upload` with those that its step had before: the
    /// server keeps one text for each step of the workflow.
    async fn send_summary(&self, upload: &Upload) -> Result<(), QueueError> {
        let (Some(place), Some(step)) = (&self.task.summaries, self.step(&upload.step)) else {
            return Ok(());
        };
        let kept = self.summary_path(step);
        let new = upload.block.path.clone();
        let text = off_thread(move || add_summary(&kept, &new)).await;
        let text = text.map_err(QueueError::Read)?;
        let task = &self.task;
        let put = || {
            task.gitea
                .put_summary(&task.client, place, step, text.clone())
        };
        match put().await {
            Err(error) if error.is_transient() => {
                tokio::time::sleep((task.pause)(SUMMARY_RETRY)).await;
                Ok(put().await?)
            }
            sent => Ok(sent?),
        }
    }

    fn summary_path(&self, step: usize) -> PathBuf {
        let name = format!("{}.{step}{SUMMARIES}", self.task.job_id);
        self.task.dir.join(name)
    }

    async fn remove_summaries(&self) -> Result<(), QueueError> {
        if self.task.summaries.is_some() {
            for step in 0..self.task.steps.len() {
                self.remove_file(self.summary_path(step)).await?;
            }
        }
        Ok(())
    }

    fn step(&self, record_id: &str) -> Option<usize> {
        self.task.steps.iter().position(|id| id == record_id)
    }
}

impl Sender for GiteaSender {
    /// Sends a summary and removes its file, and any other file that the
    /// server does not get. The job log is read from its files, which go when
    /// their lines are sent.
    async fn upload(&self, upload: &Upload) -> Result<(), QueueError> {
        let is_log = upload.kind == UploadKind::Log;
        if is_log && (upload.record_id == self.task.job_id || self.task.keep_step_logs) {
            return Ok(());
        }
        let sent = match upload.kind {
            UploadKind::Summary => self.send_summary(upload).await,
            UploadKind::Log | UploadKind::DiagLog => Ok(()),
        };
        sent.and(self.remove_file(upload.block.path.clone()).await)
    }

    fn update(&self, _: &str, _: &[Step<'_>]) -> impl Future<Output = Result<(), QueueError>> {
        ready(Ok(()))
    }

    fn start_feed(&self) -> impl Future<Output = Vec<QueueError>> {
        ready(Vec::new())
    }

    fn feed(&self, _: &str, _: &[&str], _: i64) -> impl Future<Output = Vec<QueueError>> {
        ready(Vec::new())
    }

    fn close_feed(&self) -> Option<QueueError> {
        None
    }

    fn failed(&self, error: &QueueError) {
        (self.task.report)(error);
    }

    fn reads_job_log(&self) -> bool {
        true
    }

    fn logged(&self, record_id: &str, lines: Range<u64>) {
        let step = self.step(record_id);
        if self.progress.borrow_mut().logged(step, &lines) {
            self.wake.notify_one();
        }
    }

    fn recorded(&self, record: &Record) {
        let step = self.step(&record.id);
        if self.progress.borrow_mut().recorded(step, record) {
            self.wake.notify_one();
        }
    }
}

impl Progress {
    /// When the next report is due.
    fn deadline(&self, is_failing: bool) -> Instant {
        let state = self.reported_at + STATE_INTERVAL;
        match self.waiting_since {
            Some(since) if !is_failing => state.min(since + LOG_DELAY),
            _ => state,
        }
    }

    fn needs_report(&self) -> bool {
        self.changed || self.reported_at.elapsed() >= STATE_INTERVAL
    }

    /// Adds `lines` of the log, which belong to `step` when it is one of the
    /// workflow. The server adds up the lengths of the steps to find the lines
    /// after them, so the ranges of the steps have no gap between them.
    /// Returns whether the deadline is another one now.
    fn logged(&mut self, step: Option<usize>, lines: &Range<u64>) -> bool {
        let (start, end) = (count(lines.start), count(lines.end));
        self.lines = end;
        self.changed = true;
        match step {
            Some(step) => self.extend(step, start, end),
            None => self.extend_running(end),
        }
        if end - self.sent >= PART_LINES {
            return !std::mem::replace(&mut self.urgent, true);
        }
        let is_first = self.waiting_since.is_none();
        self.waiting_since.get_or_insert_with(Instant::now);
        is_first
    }

    fn extend(&mut self, step: usize, start: i64, end: i64) {
        if self.task.steps[step].log_length == 0 {
            if let Some(last) = self.last_step {
                let last = &mut self.task.steps[last];
                last.log_length = start - last.log_index;
            }
            self.task.steps[step].log_index = start;
        }
        self.last_step = Some(step);
        let state = &mut self.task.steps[step];
        state.log_length = end - state.log_index;
    }

    /// A line of the job itself is inside the step that runs.
    fn extend_running(&mut self, end: i64) {
        let last = self.last_step.map(|last| &mut self.task.steps[last]);
        if let Some(last) = last.filter(|last| last.result == TaskResult::Unspecified) {
            last.log_length = end - last.log_index;
        }
    }

    /// Takes over the start and the end of a step; whether there was one.
    fn recorded(&mut self, step: Option<usize>, record: &Record) -> bool {
        if record.state == RecordState::Pending {
            return false;
        }
        let started = record.start_time.map(Utc);
        self.task.started_at = self.task.started_at.or(started);
        let Some(step) = step else {
            return false;
        };
        let state = &mut self.task.steps[step];
        state.started_at = started;
        if let Some(result) = record.result {
            if state.log_length == 0 {
                state.log_index = self.lines;
            }
            state.result = result_of(result);
            state.stopped_at = record.finish_time.map(Utc);
        }
        self.changed = true;
        self.urgent = true;
        true
    }
}

/// Gives `task` its `result`; a step that has none was not reached.
fn close(task: &mut TaskState, result: TaskResult, now: Utc) {
    task.result = result;
    task.started_at.get_or_insert(now);
    task.stopped_at = Some(now);
    let unreached = match result {
        TaskResult::Skipped => TaskResult::Skipped,
        _ => TaskResult::Cancelled,
    };
    for step in &mut task.steps {
        if step.result == TaskResult::Unspecified {
            step.result = unreached;
        }
    }
}

fn waiting(id: i64) -> StepState {
    StepState {
        id,
        result: TaskResult::Unspecified,
        started_at: None,
        stopped_at: None,
        log_index: 0,
        log_length: 0,
    }
}

fn count(lines: u64) -> i64 {
    i64::try_from(lines).unwrap_or(i64::MAX)
}

fn result_of(result: queue::TaskResult) -> TaskResult {
    use queue::TaskResult as Result;
    match result {
        Result::Succeeded | Result::SucceededWithIssues => TaskResult::Success,
        Result::Failed | Result::Abandoned => TaskResult::Failure,
        Result::Canceled => TaskResult::Cancelled,
        Result::Skipped => TaskResult::Skipped,
    }
}

impl From<GiteaError> for QueueError {
    fn from(error: GiteaError) -> Self {
        Self::Gitea(Box::new(error))
    }
}

fn block_path(dir: &Path, job_id: &str, file: u32) -> PathBuf {
    dir.join(format!("{job_id}.{file}"))
}

/// Adds the text of `new` to `kept`, and returns the start of all that is
/// there.
fn add_summary(kept: &Path, new: &Path) -> io::Result<String> {
    let mut options = OpenOptions::new();
    options.read(true).append(true).create(true);
    #[cfg(unix)]
    options.mode(0o600);
    let mut file = options.open(kept)?;
    if file.metadata()?.len() > 0 {
        file.write_all(b"\n")?;
    }
    io::copy(&mut File::open(new)?, &mut file)?;
    file.rewind()?;
    let mut text = Vec::new();
    file.take(SUMMARY_SIZE_LIMIT + 1).read_to_end(&mut text)?;
    Ok(cut_summary(String::from_utf8_lossy(&text).into_owned()))
}

/// `text`, or its start and a note when it is longer than a summary may be.
fn cut_summary(mut text: String) -> String {
    if text.len() as u64 > SUMMARY_SIZE_LIMIT {
        let length = usize::try_from(SUMMARY_SIZE_LIMIT).unwrap_or(usize::MAX) - CUT_NOTE.len();
        text.truncate(text.floor_char_boundary(length));
        text.push_str(CUT_NOTE);
    }
    text
}

/// Reads the whole lines after `cursor`, up to [`MAX_PART_BYTES`].
fn read_part(dir: &Path, job_id: &str, cursor: Cursor) -> io::Result<Part> {
    let mut part = Part {
        rows: Vec::new(),
        after: Vec::new(),
        end: cursor,
        is_cut: false,
    };
    let mut size = PART_FRAME;
    loop {
        // Looked up before the file is read: a file gets no line after the
        // next one is there.
        let next = part.end.file + 1;
        let is_closed = block_path(dir, job_id, next).try_exists()?;
        let file = match File::open(block_path(dir, job_id, part.end.file)) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(part),
            file => file?,
        };
        read_file(file, &mut part, &mut size)?;
        if part.is_cut || !is_closed {
            return Ok(part);
        }
        (part.end.file, part.end.offset) = (next, 0);
    }
}

fn read_file(mut file: File, part: &mut Part, size: &mut usize) -> io::Result<()> {
    file.seek(SeekFrom::Start(part.end.offset))?;
    let mut reader = BufReader::new(file);
    let mut line = Vec::new();
    loop {
        line.clear();
        let read = reader.read_until(b'\n', &mut line)?;
        // A line without its end is still being written.
        if line.pop() != Some(b'\n') {
            return Ok(());
        }
        let text = match part.end.offset {
            0 => line.strip_prefix(BOM).unwrap_or(&line),
            _ => &line,
        };
        let row = row_of(&String::from_utf8_lossy(text), part.end.time);
        *size += serde_json::to_string(&row)?.len() + 1;
        if *size > MAX_PART_BYTES && !part.rows.is_empty() {
            part.is_cut = true;
            return Ok(());
        }
        part.end.offset += read as u64;
        part.end.time = row.time.0;
        part.rows.push(row);
        part.after.push(part.end);
    }
}

/// The line `text` of a block file. Only the first line of a message starts
/// with its time; the others have `before`, the time of the line before them.
fn row_of(text: &str, before: SystemTime) -> LogRow {
    let timed = text
        .split_once(' ')
        .filter(|(time, _)| time.len() == TIME_LENGTH)
        .and_then(|(time, content)| Some((parse_utc(time)?, content)));
    let (time, content) = timed.unwrap_or((before, text));
    let content = content.trim_end_matches('\r');
    let end = content.floor_char_boundary(MAX_ROW_BYTES);
    LogRow {
        time: Utc(time),
        content: content[..end].to_owned(),
    }
}

#[cfg(test)]
#[path = "gitea_report_tests.rs"]
mod tests;
