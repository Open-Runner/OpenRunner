//! What tells the next start about the jobs whose process died: a file for
//! each running job, named by the tracking ID that all its programs have. The
//! process of the job holds a lock on the file, so a file without one belongs
//! to a job that nobody ends any more.

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use openrunner_worker::modes::open_lock;
use openrunner_worker::orphans;

/// The directory beside the one of the log blocks.
const RUNNING: &str = "running";

const END_LOOKS: u32 = 20;
const END_WAIT: Duration = Duration::from_millis(50);

/// The file of a running job, which goes with the value.
pub(crate) struct RunningJob {
    path: PathBuf,
    _lock: File,
}

impl RunningJob {
    /// Notes that the job with the tracking ID `id` runs; `pages` is the
    /// directory of the log blocks.
    ///
    /// # Errors
    ///
    /// Fails when the file cannot be made or locked.
    pub(crate) fn note(pages: &Path, id: &str) -> io::Result<Self> {
        let path = pages.with_file_name(RUNNING).join(id);
        let lock = open_lock(&path)?;
        lock.try_lock()?;
        Ok(Self { path, _lock: lock })
    }
}

impl Drop for RunningJob {
    fn drop(&mut self) {
        // A file that stays names programs that ended, so it changes nothing.
        fs::remove_file(&self.path).ok();
    }
}

/// Ends the programs of the jobs whose process died, and waits a moment for
/// their end. Returns how many it ended and what failed.
pub(crate) fn end_left(pages: &Path) -> (u64, Vec<String>) {
    let dir = pages.with_file_name(RUNNING);
    let files = match fs::read_dir(&dir) {
        Ok(files) => files,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return (0, Vec::new()),
        Err(error) => return (0, vec![failure(&dir, &error)]),
    };
    let (mut ended, mut failures) = (0, Vec::new());
    for file in files {
        match file.and_then(|file| end_job(&file.path())) {
            Ok(count) => ended += count,
            Err(error) => failures.push(failure(&dir, &error)),
        }
    }
    (ended, failures)
}

fn failure(dir: &Path, error: &io::Error) -> String {
    format!(
        "The programs of a job of an earlier start may still run ('{}'): {error}",
        dir.display()
    )
}

/// Ends the programs of the job with the file `path`, unless its process
/// still runs.
fn end_job(path: &Path) -> io::Result<u64> {
    let lock = open_lock(path)?;
    if lock.try_lock().is_err() {
        return Ok(0);
    }
    let Some(id) = path.file_name().and_then(|name| name.to_str()) else {
        return fs::remove_file(path).map(|()| 0);
    };
    let found = orphans::find(id)?;
    for orphan in &found {
        orphan.end()?;
    }
    wait_for_end(id)?;
    fs::remove_file(path)?;
    Ok(u64::try_from(found.len()).unwrap_or(u64::MAX))
}

/// A program that was told to end can still run its last instructions.
fn wait_for_end(id: &str) -> io::Result<()> {
    for _ in 0..END_LOOKS {
        if orphans::find(id)?.is_empty() {
            break;
        }
        std::thread::sleep(END_WAIT);
    }
    Ok(())
}
