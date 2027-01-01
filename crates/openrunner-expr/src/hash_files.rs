//! Hashing workspace files matching glob patterns with SHA-256.

use std::borrow::Cow;
use std::cell::RefCell;
use std::fs::{self, File};
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use aws_lc_rs::digest::{Context, SHA256};

use crate::casing::eq_ignore_case;
use crate::error::EvalError;
use crate::eval::Evaluator;
use crate::glob::{GlobOptions, glob_paths};
use crate::glob_path::HOST;
use crate::node::Node;
use crate::trace::{Trace, note};
use crate::value::{Data, DataKind, Value};

const HASH_TIMEOUT: Duration = Duration::from_secs(120);
const CHUNK_BYTES: usize = 65_536;
const HEX: &[u8; 16] = b"0123456789abcdef";

impl<'v, 'd: 'v, D: Data<'d>> Evaluator<'v, '_, D> {
    /// Evaluates `hashFiles(pattern, ...)` over files under `github.workspace`.
    pub(crate) fn eval_hash_files(
        &mut self,
        arguments: &'v [Node],
        level: usize,
    ) -> Result<Value<'v, D>, EvalError> {
        let workspace = self.workspace_root()?;
        let (follow_symlinks, patterns) = self.read_hash_args(arguments, level)?;
        let trace = self.tracer.as_ref().map(|tracer| tracer.out);
        let search = HashSearch {
            workspace,
            follow_symlinks,
            patterns,
            keeps_lines: trace.is_some(),
        };
        let found = match self.searches {
            Some(searches) => searches.found(&search)?,
            None => search.run(&AtomicBool::new(false)),
        };
        note_search(trace, &search);
        for line in &found.lines {
            note(trace, format_args!("{line}"));
        }
        let digest = found.digest?;
        note(trace, format_args!("Hash result: '{digest}'"));
        note(trace, format_args!("undefined"));
        Ok(Value::String(Cow::Owned(digest)))
    }

    fn workspace_root(&self) -> Result<String, EvalError> {
        let github = self
            .contexts
            .iter()
            .find(|(name, _)| eq_ignore_case(name, "github"))
            .map(|&(_, data)| data)
            .ok_or_else(|| EvalError::HashFiles("missing github context".to_owned()))?;
        let candidate = match github.member("host-workspace")? {
            Some(host) => Some(host),
            None => github.member("workspace")?,
        };
        let Some(ws) = candidate else {
            return Err(EvalError::HashFiles("missing github.workspace".to_owned()));
        };
        match ws.kind() {
            DataKind::String(text) if !text.is_empty() => Ok(text.to_owned()),
            _ => Err(EvalError::HashFiles("invalid github.workspace".to_owned())),
        }
    }

    fn read_hash_args(
        &mut self,
        arguments: &'v [Node],
        level: usize,
    ) -> Result<(bool, Vec<String>), EvalError> {
        let mut follow_symlinks = false;
        let mut patterns = Vec::with_capacity(arguments.len());
        for (idx, arg) in arguments.iter().enumerate() {
            let text = self.evaluate(arg, level)?.value.to_text().into_owned();
            if idx == 0 && text.starts_with("--") {
                if eq_ignore_case(&text, "--follow-symbolic-links") {
                    follow_symlinks = true;
                    continue;
                }
                return Err(EvalError::HashFiles(format!(
                    "Invalid glob option {text}, avaliable option: '--follow-symbolic-links'."
                )));
            }
            patterns.push(text);
        }
        Ok((follow_symlinks, patterns))
    }
}

/// A search of `hashFiles`, which needs nothing of the evaluation that wants
/// it, so that it can run on another thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HashSearch {
    pub(crate) workspace: String,
    pub(crate) follow_symlinks: bool,
    pub(crate) patterns: Vec<String>,
    /// Whether the lines about the files are wanted.
    pub(crate) keeps_lines: bool,
}

/// What a [`HashSearch`] found.
#[derive(Clone, Debug)]
pub struct HashFound {
    lines: Vec<String>,
    pub(crate) digest: Result<String, EvalError>,
}

impl HashSearch {
    /// Searches and hashes the files. It ends after 120 seconds, and soon
    /// after `stopped` turns true.
    #[must_use]
    pub fn run(&self, stopped: &AtomicBool) -> HashFound {
        self.run_within(HASH_TIMEOUT, stopped)
    }

    pub(crate) fn run_within(&self, time: Duration, stopped: &AtomicBool) -> HashFound {
        let options = GlobOptions {
            follow_symlinks: self.follow_symlinks,
            root: self.workspace.clone(),
            home: std::env::home_dir().map(|home| home.to_string_lossy().into_owned()),
            paths: HOST,
        };
        let limit = Limit {
            deadline: Instant::now() + time,
            stopped,
            patterns: &self.patterns,
        };
        let lines = Lines::default();
        let trace = self.keeps_lines.then_some(&lines as &dyn Trace);
        let digest = hash_workspace(&options, &limit, trace);
        HashFound {
            lines: lines.0.into_inner(),
            digest,
        }
    }

    /// The result of a search that did not come to its end.
    #[must_use]
    pub fn failed(&self) -> HashFound {
        HashFound {
            lines: Vec::new(),
            digest: Err(fail_error(&self.patterns, &self.workspace)),
        }
    }
}

/// The lines of a search until the evaluation writes them.
#[derive(Default)]
struct Lines(RefCell<Vec<String>>);

impl Trace for Lines {
    fn mask(&self, text: &str) -> String {
        text.to_owned()
    }

    fn line(&self, text: &str) {
        self.0.borrow_mut().push(text.to_owned());
    }
}

/// The searches that the evaluations of one template want. An evaluation that
/// needs a search without a result fails and leaves it here. The caller runs
/// it and evaluates again.
#[derive(Default)]
pub struct Searches(RefCell<SearchState>);

#[derive(Default)]
struct SearchState {
    wanted: Vec<HashSearch>,
    found: Vec<(HashSearch, HashFound)>,
}

impl Searches {
    fn found(&self, search: &HashSearch) -> Result<HashFound, EvalError> {
        let mut state = self.0.borrow_mut();
        if let Some((_, found)) = state.found.iter().find(|(known, _)| known == search) {
            return Ok(found.clone());
        }
        if !state.wanted.contains(search) {
            state.wanted.push(search.clone());
        }
        Err(fail_error(&search.patterns, &search.workspace))
    }

    /// Takes the searches that the last evaluation had no result for.
    #[must_use]
    pub fn take_wanted(&self) -> Vec<HashSearch> {
        std::mem::take(&mut self.0.borrow_mut().wanted)
    }

    /// Forgets every result: the files can be others the next time.
    pub fn clear(&self) {
        self.0.replace(SearchState::default());
    }

    /// Keeps the result of `search` for the next evaluation.
    pub fn give(&self, search: HashSearch, found: HashFound) {
        self.0.borrow_mut().found.push((search, found));
    }
}

/// When a search ends at the latest.
pub(crate) struct Limit<'a> {
    pub deadline: Instant,
    pub stopped: &'a AtomicBool,
    pub patterns: &'a [String],
}

impl Limit<'_> {
    pub(crate) fn check(&self) -> Result<(), EvalError> {
        if self.stopped.load(Ordering::Relaxed) || Instant::now() > self.deadline {
            return Err(timeout_error(self.patterns));
        }
        Ok(())
    }
}

/// The lines before a search: where it looks and for what.
fn note_search(trace: Option<&dyn Trace>, search: &HashSearch) {
    let HashSearch {
        workspace,
        follow_symlinks,
        patterns,
        ..
    } = search;
    note(trace, format_args!("Search root directory: '{workspace}'"));
    let listed = patterns.join(", ");
    note(trace, format_args!("Search pattern: '{listed}'"));
    if *follow_symlinks {
        note(trace, format_args!("Follow symbolic links"));
    }
    let given = patterns.join("\n");
    note(trace, format_args!("Match Pattern: {given}"));
}

pub(crate) fn hash_workspace(
    options: &GlobOptions,
    limit: &Limit<'_>,
    trace: Option<&dyn Trace>,
) -> Result<String, EvalError> {
    let patterns = limit.patterns;
    let workspace = &options.root;
    let joined = patterns.join("\n");
    // The comparison with it looks at the case, also on Windows.
    let mut boundary = HOST.shown(HOST.trimmed(&HOST.plain(workspace)));
    if !boundary.ends_with(HOST.separator()) {
        boundary.push(HOST.separator());
    }
    let paths = glob_paths(&joined, options, limit)?;
    let mut outer = Context::new(&SHA256);
    let mut count = 0_usize;
    let mut buffer = vec![0_u8; CHUNK_BYTES];
    for file in paths {
        limit.check()?;
        note(trace, format_args!("{file}"));
        if !file.starts_with(&boundary) {
            let reason = "since it is not under GITHUB_WORKSPACE.";
            note(trace, format_args!("Ignore '{file}' {reason}"));
            continue;
        }
        if hash_one_file(&file, &mut buffer, &mut outer, workspace, limit)? {
            count += 1;
        } else {
            note(trace, format_args!("Skip directory '{file}'."));
        }
    }
    if count == 0 {
        return Ok(String::new());
    }
    note(trace, format_args!("Found {count} files to hash."));
    Ok(hex_lower(outer.finish().as_ref()))
}

fn hash_one_file(
    path: &str,
    buffer: &mut [u8],
    outer: &mut Context,
    workspace: &str,
    limit: &Limit<'_>,
) -> Result<bool, EvalError> {
    let patterns = limit.patterns;
    let on_disk = HOST.on_disk(path);
    let meta = fs::metadata(&on_disk).map_err(|_| fail_error(patterns, workspace))?;
    if meta.is_dir() {
        return Ok(false);
    }
    // To open it waits for a program that writes to it.
    if is_pipe(&meta) {
        return Err(fail_error(patterns, workspace));
    }
    let mut file = File::open(on_disk).map_err(|_| fail_error(patterns, workspace))?;
    let mut inner = Context::new(&SHA256);
    loop {
        limit.check()?;
        let read = file
            .read(buffer)
            .map_err(|_| fail_error(patterns, workspace))?;
        if read == 0 {
            break;
        }
        inner.update(&buffer[..read]);
    }
    outer.update(inner.finish().as_ref());
    Ok(true)
}

#[cfg(unix)]
fn is_pipe(meta: &fs::Metadata) -> bool {
    std::os::unix::fs::FileTypeExt::is_fifo(&meta.file_type())
}

#[cfg(not(unix))]
fn is_pipe(_: &fs::Metadata) -> bool {
    false
}

fn fail_error(patterns: &[String], workspace: &str) -> EvalError {
    let joined = patterns.join(", ").replace('\'', "''");
    EvalError::HashFiles(format!(
        "hashFiles('{joined}') failed. Fail to hash files under directory '{workspace}'"
    ))
}

fn timeout_error(patterns: &[String]) -> EvalError {
    let joined = patterns.join(", ").replace('\'', "''");
    EvalError::HashFiles(format!(
        "hashFiles('{joined}') couldn't finish within 120 seconds."
    ))
}

fn hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(char::from(HEX[usize::from(byte >> 4)]));
        out.push(char::from(HEX[usize::from(byte & 0x0F)]));
    }
    out
}
