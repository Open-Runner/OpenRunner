//! Opens the artifact client in the JavaScript of actions for every server.
//!
//! The client refuses a server whose host name passes none of three tests.
//! The last of them asks for the end `.LOCALHOST` in capital letters. Without
//! that text the test asks for an empty end, which every host name has, so
//! the client works and the rest of the script stays as it is.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use regex::bytes::Regex;

/// Only the refusal of the artifact client has this name. A script with the
/// same tests and without it uses them for something else.
const REFUSAL: &str = "GHESNotSupportedError";
const HOST: &[u8] = b".LOCALHOST";

/// The end before it is tested at most 128 bytes earlier. A test of another
/// library has no such neighbour, or its text is in small letters.
const TESTS: &str = r#"(?s-u)endsWith\s*\(\s*(?:'\.GHE\.COM'|"\.GHE\.COM"|`\.GHE\.COM`)\s*\).{0,128}?endsWith\s*\(\s*(?:'\.LOCALHOST'|"\.LOCALHOST"|`\.LOCALHOST`)\s*\)"#;

const EXTENSIONS: [&str; 3] = ["js", "cjs", "mjs"];
const MAX_SCRIPT_BYTES: u64 = 64 * 1024 * 1024;
/// The most bytes of changed scripts in one directory.
const MAX_CHANGED_BYTES: usize = 256 * 1024 * 1024;

struct Gate {
    refusal: Regex,
    tests: Regex,
}

impl Gate {
    fn new() -> io::Result<Self> {
        let regex = |text| Regex::new(text).map_err(io::Error::other);
        Ok(Self {
            refusal: regex(REFUSAL)?,
            tests: regex(TESTS)?,
        })
    }

    /// `script` with an open gate; none when it has no closed one.
    fn opened(&self, script: &[u8]) -> Option<Vec<u8>> {
        if !self.refusal.is_match(script) {
            return None;
        }
        let mut opened = Vec::new();
        let mut done = 0;
        for tests in self.tests.find_iter(script) {
            let mut windows = tests.as_bytes().windows(HOST.len());
            let at = tests.start() + windows.rposition(|text| text == HOST)?;
            opened.extend_from_slice(&script[done..at]);
            done = at + HOST.len();
        }
        if done == 0 {
            return None;
        }
        opened.extend_from_slice(&script[done..]);
        Some(opened)
    }
}

/// Opens the artifact clients in the scripts below `dir`, whose files nobody
/// else uses. No link is followed, and a file that is shared by a link is
/// replaced, not changed.
///
/// # Errors
///
/// Fails when a directory or a script cannot be read or written.
pub fn open(dir: &Path) -> io::Result<()> {
    let gate = Gate::new()?;
    let mut left = MAX_CHANGED_BYTES;
    let mut dirs = vec![dir.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for script in scripts_in(&dir, &mut dirs)? {
            open_script(&gate, &script, &mut left)?;
        }
    }
    Ok(())
}

/// The scripts directly in `dir`; its directories go to `dirs`.
fn scripts_in(dir: &Path, dirs: &mut Vec<PathBuf>) -> io::Result<Vec<PathBuf>> {
    let mut scripts = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            dirs.push(entry.path());
        } else if kind.is_file() && is_script(&entry.path()) {
            scripts.push(entry.path());
        }
    }
    Ok(scripts)
}

fn is_script(path: &Path) -> bool {
    let extension = path.extension().and_then(|extension| extension.to_str());
    extension.is_some_and(|extension| EXTENSIONS.contains(&extension))
}

/// Opens the gate of `script` while `left` bytes hold the changed one.
fn open_script(gate: &Gate, script: &Path, left: &mut usize) -> io::Result<()> {
    let about = fs::symlink_metadata(script)?;
    if about.len() > MAX_SCRIPT_BYTES {
        return Ok(());
    }
    let Some(opened) = gate.opened(&fs::read(script)?) else {
        return Ok(());
    };
    let Some(rest) = left.checked_sub(opened.len()) else {
        return Ok(());
    };
    *left = rest;
    let mut name = script.as_os_str().to_owned();
    name.push(".opened");
    let staged = PathBuf::from(name);
    let mut file = File::create_new(&staged)?;
    file.write_all(&opened)?;
    file.set_permissions(about.permissions())?;
    drop(file);
    fs::rename(&staged, script)
}

#[cfg(test)]
#[path = "artifact_gate_tests.rs"]
mod tests;
