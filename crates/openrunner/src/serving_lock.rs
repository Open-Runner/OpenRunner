//! The lock that lets one process serve a data directory. It goes with that
//! process, however it ends.

use std::fs::{File, TryLockError};
use std::io;
use std::path::Path;

use openrunner_worker::modes::open_lock;

/// The lock of the process that serves the data directory.
const SERVING: &str = "serving.lock";

/// Makes this process the one that serves `data_dir`, for as long as the
/// file is open.
///
/// # Errors
///
/// Another process serves the directory, or that is not known.
pub(crate) fn claim(data_dir: &Path) -> io::Result<File> {
    let failed = |kind, reason: String| {
        let text = format!("{}: {reason}", data_dir.display());
        io::Error::new(kind, text)
    };
    let lock = open_lock(&data_dir.join(SERVING)).map_err(|error| {
        failed(
            error.kind(),
            format!("'{SERVING}' cannot be opened: {error}"),
        )
    })?;
    match lock.try_lock() {
        Ok(()) => Ok(lock),
        Err(TryLockError::WouldBlock) => Err(failed(
            io::ErrorKind::AddrInUse,
            "the data directory belongs to another running process".to_owned(),
        )),
        Err(TryLockError::Error(error)) => Err(failed(
            error.kind(),
            format!("the data directory cannot be locked: {error}"),
        )),
    }
}
