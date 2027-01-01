//! The permission bits and the symbolic links of the files a job gets.
//!
//! Windows has no permission bits: there a file takes the access rules of
//! its directory, and only the read-only mark of a file can change.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io;
use std::path::Path;

/// Makes the file that `options` opens readable and writable for its owner
/// only.
#[cfg(unix)]
pub(crate) fn owner_only(options: &mut OpenOptions) -> &mut OpenOptions {
    use std::os::unix::fs::OpenOptionsExt;
    options.mode(0o600)
}

/// The file that `options` opens takes the access rules of its directory.
#[cfg(windows)]
pub(crate) fn owner_only(options: &mut OpenOptions) -> &mut OpenOptions {
    options
}

/// Makes the directory and its missing parents with the bits of `mode`.
///
/// # Errors
///
/// A directory could not be made.
#[cfg(unix)]
pub(crate) fn create_dir_all(path: &Path, mode: u32) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    DirBuilder::new().recursive(true).mode(mode).create(path)
}

/// Makes the directory and its missing parents.
///
/// # Errors
///
/// A directory could not be made.
#[cfg(windows)]
pub(crate) fn create_dir_all(path: &Path, _mode: u32) -> io::Result<()> {
    DirBuilder::new().recursive(true).create(path)
}

/// Gives `path` the bits of `mode`.
///
/// # Errors
///
/// The bits could not be set.
#[cfg(unix)]
pub(crate) fn set(path: &Path, mode: u32) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
}

/// Leaves `path` as it is: it has no permission bits.
///
/// # Errors
///
/// Never.
#[cfg(windows)]
#[expect(clippy::unnecessary_wraps, reason = "the callers serve every system")]
pub(crate) fn set(_path: &Path, _mode: u32) -> io::Result<()> {
    Ok(())
}

/// Lets the owner write `path`, and list and enter it when it is a
/// directory. A symbolic link stays as it is.
///
/// # Errors
///
/// The file could not be read or changed.
#[cfg(unix)]
pub(crate) fn make_writable(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() {
        return Ok(());
    }
    let mut permissions = meta.permissions();
    let mode = permissions.mode();
    let extra = if meta.is_dir() { 0o700 } else { 0o200 };
    if mode & extra != extra {
        permissions.set_mode(mode | extra);
        fs::set_permissions(path, permissions)?;
    }
    Ok(())
}

/// Removes the read-only mark of `path`. A symbolic link stays as it is.
///
/// # Errors
///
/// The file could not be read or changed.
#[cfg(windows)]
#[expect(
    clippy::permissions_set_readonly_false,
    reason = "on Windows the mark is the whole permission of a file"
)]
pub(crate) fn make_writable(path: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() {
        return Ok(());
    }
    let mut permissions = meta.permissions();
    if permissions.readonly() {
        permissions.set_readonly(false);
        fs::set_permissions(path, permissions)?;
    }
    Ok(())
}

/// Removes a file, a link or a directory with its content; the target of a
/// link stays.
///
/// # Errors
///
/// It is not there, or could not be removed.
pub fn remove_entry(path: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return remove_file(path);
    }
    fs::remove_dir_all(path)
}

/// Removes the file or the link `path`; the target of a link stays.
///
/// # Errors
///
/// It is not there, or could not be removed.
#[cfg(unix)]
pub(crate) fn remove_file(path: &Path) -> io::Result<()> {
    fs::remove_file(path)
}

/// Removes the file or the link `path`; the target of a link stays. A link
/// to a directory is itself a directory here.
///
/// # Errors
///
/// It is not there, or could not be removed.
#[cfg(windows)]
pub(crate) fn remove_file(path: &Path) -> io::Result<()> {
    use std::os::windows::fs::FileTypeExt;
    if fs::symlink_metadata(path)?.file_type().is_symlink_dir() {
        return fs::remove_dir(path);
    }
    fs::remove_file(path)
}

/// Makes the symbolic link `link` that leads to `target`.
///
/// # Errors
///
/// The link could not be made.
#[cfg(unix)]
pub(crate) fn symlink(target: &Path, link: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

/// Refuses the link: a link on Windows has the type of its target, and the
/// target of a link in an archive may not be there yet.
///
/// # Errors
///
/// Always.
#[cfg(windows)]
pub(crate) fn symlink(_target: &Path, link: &Path) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        format!("the symbolic link {} cannot be made", link.display()),
    ))
}

/// Opens the file `path` for a lock, and makes it with mode 0600 when it is
/// missing. Made by root, it goes to the owner of its directory, whose
/// service could not open it otherwise.
///
/// # Errors
///
/// Fails when the file or its directory cannot be made or opened.
pub fn open_lock(path: &Path) -> io::Result<File> {
    let existing = || File::options().write(true).open(path);
    match existing() {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        opened => return opened,
    }
    let dir = path.parent().unwrap_or(path);
    create_dir_all(dir, 0o700)?;
    match new_lock(path, dir) {
        // Another process made it just now.
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => existing(),
        made => made,
    }
}

#[cfg(unix)]
fn new_lock(path: &Path, dir: &Path) -> io::Result<File> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt, fchown};
    let mut options = File::options();
    options.write(true).create_new(true).mode(0o600);
    let file = options.open(path)?;
    // Only root can give a file away.
    if file.metadata()?.uid() == 0 {
        let owner = fs::metadata(dir)?;
        fchown(&file, Some(owner.uid()), Some(owner.gid()))?;
    }
    Ok(file)
}

#[cfg(windows)]
fn new_lock(path: &Path, _dir: &Path) -> io::Result<File> {
    File::options().write(true).create_new(true).open(path)
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::MetadataExt;

    use super::*;

    /// A lock that root took first must not keep the service from its own.
    #[test]
    fn a_lock_file_that_root_makes_goes_to_the_owner_of_its_directory() {
        let dir = tempfile::tempdir().unwrap();
        let own = fs::metadata(dir.path()).unwrap();
        let owner = if own.uid() == 0 {
            (4321, 8765)
        } else {
            (own.uid(), own.gid())
        };
        std::os::unix::fs::chown(dir.path(), Some(owner.0), Some(owner.1)).unwrap();
        let path = dir.path().join("serving.lock");
        for _ in 0..2 {
            open_lock(&path).unwrap();
            let made = fs::metadata(&path).unwrap();
            assert_eq!((made.uid(), made.gid()), owner);
            assert_eq!(made.mode() & 0o777, 0o600);
        }
        // Root must not make or give away what a link of the service names.
        let target = dir.path().join("target");
        let link = dir.path().join("link.lock");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        open_lock(&link).unwrap_err();
        assert!(!target.exists());
    }
}
