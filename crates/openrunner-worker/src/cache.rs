//! Shared action and tool caches with job pinning and LRU eviction.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use tokio::sync::Mutex;

use crate::blocking::off_thread;
use crate::modes;
use crate::prepare::clean_temp;

/// Default cache cap: 10 GiB.
pub const DEFAULT_CACHE_MAX_BYTES: u64 = 10 * 1024 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum CacheError {
    #[error("invalid cache key: {0}")]
    InvalidKey(String),
    #[error("cache I/O error: {0}")]
    Io(#[from] io::Error),
    #[error("cached symlink escapes action directory: {0}")]
    UnsafeSymlink(String),
    #[error("cache entries could not be removed: {}", join_paths(.0))]
    NotRemoved(Vec<PathBuf>),
}

fn join_paths(paths: &[PathBuf]) -> String {
    paths
        .iter()
        .map(|path| path.display().to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ActionCacheKey {
    repo_key: String,
    sha: String,
}

impl ActionCacheKey {
    /// Validates `resolved_name_with_owner` and `resolved_sha` as safe two-level cache keys.
    ///
    /// # Errors
    ///
    /// Returns [`CacheError::InvalidKey`] on empty, traversal, or non-plain segments.
    pub fn new(resolved_name_with_owner: &str, resolved_sha: &str) -> Result<Self, CacheError> {
        let sha = validate_segment(resolved_sha)?;
        let parts: Vec<&str> = resolved_name_with_owner.split(['/', '\\']).collect();
        if parts.len() < 2 {
            return Err(CacheError::InvalidKey(resolved_name_with_owner.to_owned()));
        }
        let mut clean_parts = Vec::with_capacity(parts.len());
        for part in parts {
            clean_parts.push(validate_segment(part)?);
        }
        Ok(Self {
            repo_key: clean_parts.join("__"),
            sha: sha.to_owned(),
        })
    }

    fn entry_dir(&self, root: &Path) -> PathBuf {
        root.join(&self.repo_key).join(&self.sha)
    }
}

fn validate_segment(seg: &str) -> Result<&str, CacheError> {
    let valid = !seg.is_empty()
        && seg != "."
        && seg != ".."
        && seg
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    if valid {
        Ok(seg)
    } else {
        Err(CacheError::InvalidKey(seg.to_owned()))
    }
}

#[derive(Clone, Debug)]
pub struct CacheManager {
    inner: Rc<RefCell<CacheState>>,
    /// Held by the eviction that runs.
    evicting: Rc<Mutex<()>>,
}

#[derive(Debug)]
struct CacheState {
    actions_dir: PathBuf,
    tools_dir: PathBuf,
    max_bytes: u64,
    active_jobs: usize,
    pinned_actions: HashMap<ActionCacheKey, usize>,
    archives: HashMap<String, KnownArchive>,
    clock: fn() -> SystemTime,
}

/// The archive that a server last gave for a ref.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KnownArchive {
    pub sha: String,
    /// The `ETag` that tells whether the archive is still the current one.
    pub etag: String,
}

/// The end of the name of the file beside an entry that everybody may have.
const OPEN: &str = ".open";

/// The archives that are remembered at the same time.
const MAX_KNOWN_ARCHIVES: usize = 512;

impl CacheManager {
    #[must_use]
    pub fn new(actions_dir: PathBuf, tools_dir: PathBuf, max_bytes: u64) -> Self {
        Self::with_clock(actions_dir, tools_dir, max_bytes, SystemTime::now)
    }

    #[must_use]
    pub fn with_clock(
        actions_dir: PathBuf,
        tools_dir: PathBuf,
        max_bytes: u64,
        clock: fn() -> SystemTime,
    ) -> Self {
        Self {
            inner: Rc::new(RefCell::new(CacheState {
                actions_dir,
                tools_dir,
                max_bytes,
                active_jobs: 0,
                pinned_actions: HashMap::new(),
                archives: HashMap::new(),
                clock,
            })),
            evicting: Rc::default(),
        }
    }

    #[must_use]
    pub fn actions_dir(&self) -> PathBuf {
        self.inner.borrow().actions_dir.clone()
    }

    #[must_use]
    pub fn tools_dir(&self) -> PathBuf {
        self.inner.borrow().tools_dir.clone()
    }

    #[must_use]
    pub fn max_bytes(&self) -> u64 {
        self.inner.borrow().max_bytes
    }

    /// Sets the limit of the next eviction.
    pub fn set_max_bytes(&self, max_bytes: u64) {
        self.inner.borrow_mut().max_bytes = max_bytes;
    }

    #[must_use]
    pub fn begin_job(&self) -> CacheLease {
        let mut state = self.inner.borrow_mut();
        state.active_jobs = state.active_jobs.saturating_add(1);
        // Without the lock no process can have it alone, so the tools stay.
        let tools = state.open_tools_lock().ok();
        CacheLease {
            manager: self.clone(),
            pinned: Vec::new(),
            _tools: tools.filter(|lock| lock.lock_shared().is_ok()),
        }
    }

    #[must_use]
    pub fn cached_action_dir(&self, key: &ActionCacheKey) -> Option<PathBuf> {
        let state = self.inner.borrow();
        let entry = key.entry_dir(&state.actions_dir);
        if entry.is_dir() && marker_path(&entry, ".completed").is_file() {
            let _ = write_last_used(&marker_path(&entry, ".last_used"), (state.clock)());
            return Some(entry);
        }
        None
    }

    /// Notes that a job used the tools of the cache whose directories are in
    /// `paths`, which the job put into its `PATH`.
    ///
    /// # Errors
    ///
    /// Fails when a note could not be written.
    pub async fn note_tools(&self, paths: &[String]) -> Result<(), CacheError> {
        let (tools_dir, now) = {
            let state = self.inner.borrow();
            (state.tools_dir.clone(), (state.clock)())
        };
        let entries: BTreeSet<PathBuf> = paths
            .iter()
            .filter_map(|path| tool_entry(&tools_dir, Path::new(path)))
            .collect();
        if entries.is_empty() {
            return Ok(());
        }
        off_thread(move || {
            let used = entries
                .iter()
                .filter(|entry| is_real_dir(&tools_dir, entry));
            for entry in used {
                note_tool(&marker_path(&tools_dir.join(entry), ".last_used"), now)?;
            }
            Ok(())
        })
        .await
    }

    /// The last archive from the address `url`, until the process ends.
    #[must_use]
    pub fn known_archive(&self, url: &str) -> Option<KnownArchive> {
        self.inner.borrow().archives.get(url).cloned()
    }

    /// Remembers `archive` as the last one from the address `url`.
    pub fn remember_archive(&self, url: &str, archive: KnownArchive) {
        let archives = &mut self.inner.borrow_mut().archives;
        if archives.len() >= MAX_KNOWN_ARCHIVES {
            archives.clear();
        }
        archives.insert(url.to_owned(), archive);
    }

    /// Atomically moves extracted `staging_dir` into the shared cache entry for `key`.
    ///
    /// # Errors
    ///
    /// Returns [`CacheError::Io`] on filesystem failure.
    pub fn store_extracted(
        &self,
        key: &ActionCacheKey,
        staging_dir: &Path,
    ) -> Result<PathBuf, CacheError> {
        let (actions_dir, clock) = {
            let state = self.inner.borrow();
            (state.actions_dir.clone(), state.clock)
        };
        let entry = key.entry_dir(&actions_dir);
        if let Some(parent) = entry.parent() {
            fs::create_dir_all(parent)?;
        }
        let completed = marker_path(&entry, ".completed");
        let last_used = marker_path(&entry, ".last_used");
        if entry.is_dir() && completed.is_file() {
            remove_tree(staging_dir);
            write_last_used(&last_used, clock())?;
            return Ok(entry);
        }
        if entry.exists() {
            remove_tree(&entry);
        }
        // The mark of an entry that was here before is not about this one.
        match fs::remove_file(marker_path(&entry, OPEN)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
            _ => {}
        }
        fs::rename(staging_dir, &entry)?;
        write_last_used(&last_used, clock())?;
        write_atomic(&completed, &[])?;
        Ok(entry)
    }

    /// Notes that the server of the entry `key` gives it to everybody.
    ///
    /// # Errors
    ///
    /// Returns [`CacheError::Io`] on filesystem failure.
    pub fn mark_open(&self, key: &ActionCacheKey) -> Result<(), CacheError> {
        let entry = key.entry_dir(&self.inner.borrow().actions_dir);
        Ok(write_atomic(&marker_path(&entry, OPEN), &[])?)
    }

    /// Whether [`Self::mark_open`] noted the entry `key`.
    #[must_use]
    pub fn is_open(&self, key: &ActionCacheKey) -> bool {
        let entry = key.entry_dir(&self.inner.borrow().actions_dir);
        marker_path(&entry, OPEN).is_file()
    }

    /// Runs LRU eviction across unpinned action entries (and tool cache entries when idle).
    /// The disk is read and entries are deleted on the blocking pool, one eviction at a time.
    ///
    /// # Errors
    ///
    /// Returns [`CacheError::Io`] when walking fails, and
    /// [`CacheError::NotRemoved`] with the entries that still exist after
    /// removal; their size still counts against the cap.
    pub async fn evict_if_needed(&self) -> Result<(), CacheError> {
        let _turn = self.evicting.lock().await;
        let (actions_dir, tools_dir) = {
            let state = self.inner.borrow();
            let tools_dir = (state.active_jobs == 0).then(|| state.tools_dir.clone());
            (state.actions_dir.clone(), tools_dir)
        };
        let evicted = self.evicted_dir();
        let collect = move || collect_entries(&evicted, &actions_dir, tools_dir.as_deref());
        let mut entries = VecDeque::from(off_thread(collect).await?);
        let mut stuck = Vec::new();
        loop {
            let taken = self.take_oldest(&mut entries, &mut stuck);
            if taken.is_empty() {
                break;
            }
            let (gone, left) =
                off_thread(move || Ok::<_, CacheError>(remove_entries(taken))).await?;
            self.remove_empty_parents(&gone);
            stuck.extend(left);
        }
        if stuck.is_empty() {
            Ok(())
        } else {
            Err(CacheError::NotRemoved(
                stuck.into_iter().map(|item| item.path).collect(),
            ))
        }
    }

    fn evicted_dir(&self) -> PathBuf {
        self.inner.borrow().actions_dir.with_file_name(EVICTED)
    }

    /// Takes the least recently used of `entries` out of the cache until the
    /// rest fits the limit. An entry that cannot be moved goes to `stuck`,
    /// whose size counts too.
    ///
    /// Jobs start while the disk is read, so this looks again at what they
    /// use. It does not wait, so no job can begin to use an entry between
    /// that look and the move.
    fn take_oldest(
        &self,
        entries: &mut VecDeque<CacheItem>,
        stuck: &mut Vec<CacheItem>,
    ) -> Vec<CacheItem> {
        let evicted = self.evicted_dir();
        let state = self.inner.borrow();
        let pinned = state.pinned_dirs();
        let unused_tools = state.unused_tools();
        let is_free = |item: &CacheItem| {
            if item.is_tool {
                unused_tools.is_some()
            } else {
                !pinned.contains(&item.path)
            }
        };
        entries.retain(is_free);
        let counted = entries
            .iter()
            .chain(stuck.iter().filter(|item| is_free(item)));
        let mut total: u64 = counted.map(|item| item.bytes).sum();
        let mut taken = Vec::new();
        while total > state.max_bytes {
            let Some(item) = entries.pop_front() else {
                break;
            };
            if let Some(path) = set_aside(&item, &evicted) {
                total = total.saturating_sub(item.bytes);
                taken.push(CacheItem { path, ..item });
            } else {
                stuck.push(item);
            }
        }
        taken
    }

    /// Removes the directories that `gone` leaves empty; those of a tool only
    /// while no job runs, which may be installing one there.
    fn remove_empty_parents(&self, gone: &[CacheItem]) {
        let unused_tools = self.inner.borrow().unused_tools();
        let may_remove = |item: &&CacheItem| unused_tools.is_some() || !item.is_tool;
        for item in gone.iter().filter(may_remove) {
            for parent in &item.parent_roots {
                let _ = fs::remove_dir(parent);
            }
        }
    }
}

impl CacheState {
    /// The entries of the actions that running jobs use.
    fn pinned_dirs(&self) -> HashSet<PathBuf> {
        let keys = self.pinned_actions.keys();
        keys.map(|key| key.entry_dir(&self.actions_dir)).collect()
    }

    fn open_tools_lock(&self) -> io::Result<File> {
        modes::open_lock(&self.actions_dir.with_file_name(TOOLS_LOCK))
    }

    /// Holds back the jobs of every process that are about to start, or gives
    /// none while a job runs that may use a tool.
    fn unused_tools(&self) -> Option<File> {
        if self.active_jobs > 0 {
            return None;
        }
        let lock = self.open_tools_lock().ok()?;
        lock.try_lock().is_ok().then_some(lock)
    }
}

/// RAII pin holding a job's used cache keys protected until job end.
pub struct CacheLease {
    manager: CacheManager,
    pinned: Vec<ActionCacheKey>,
    /// Shared with the jobs of all processes.
    _tools: Option<File>,
}

impl CacheLease {
    pub fn pin(&mut self, key: &ActionCacheKey) {
        let mut state = self.manager.inner.borrow_mut();
        *state.pinned_actions.entry(key.clone()).or_insert(0) += 1;
        self.pinned.push(key.clone());
    }
}

impl Drop for CacheLease {
    fn drop(&mut self) {
        let mut state = self.manager.inner.borrow_mut();
        state.active_jobs = state.active_jobs.saturating_sub(1);
        for key in &self.pinned {
            if let Some(count) = state.pinned_actions.get_mut(key) {
                *count = count.saturating_sub(1);
                if *count == 0 {
                    state.pinned_actions.remove(key);
                }
            }
        }
    }
}

struct CacheItem {
    /// An entry of the tool cache, else an action.
    is_tool: bool,
    path: PathBuf,
    sidecars: Vec<PathBuf>,
    parent_roots: Vec<PathBuf>,
    bytes: u64,
    last_used_ns: u128,
}

/// The directory beside those of the caches for what leaves them.
const EVICTED: &str = "evicted";

/// The file beside the directories of the caches that each job locks, so that
/// no process removes a tool while a job of another one may use it.
const TOOLS_LOCK: &str = "tools.lock";

/// The tool cache in a job container.
const CONTAINER_TOOLS: &str = "/__t";

/// Moves the entry to `evicted`, so that no job finds it any more, and removes
/// its markers. Returns its path, or none when it cannot be moved.
///
/// Containers can write to the tool cache, and one may start while entries are
/// deleted. No container has `evicted`, so none can put a link in the way of
/// the delete.
fn set_aside(item: &CacheItem, evicted: &Path) -> Option<PathBuf> {
    if item.path.starts_with(evicted) {
        return Some(item.path.clone());
    }
    modes::create_dir_all(evicted, 0o700).ok()?;
    let aside = (0..=u32::MAX)
        .map(|number| evicted.join(number.to_string()))
        .find(|path| fs::symlink_metadata(path).is_err())?;
    // A directory that is not writable cannot move to another parent.
    let _ = modes::make_writable(&item.path);
    match fs::rename(&item.path, &aside) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(_) => return None,
    }
    for sidecar in &item.sidecars {
        let _ = fs::remove_file(sidecar);
    }
    Some(aside)
}

/// What earlier evictions could not delete.
fn collect_evicted(evicted: &Path) -> Result<Vec<CacheItem>, CacheError> {
    let left = child_dirs(evicted)?.into_iter().map(|path| CacheItem {
        is_tool: false,
        bytes: dir_size(&path),
        path,
        sidecars: Vec::new(),
        parent_roots: Vec::new(),
        last_used_ns: 0,
    });
    Ok(left.collect())
}

/// Deletes `taken`; returns the entries that are gone and those that still
/// exist.
fn remove_entries(taken: Vec<CacheItem>) -> (Vec<CacheItem>, Vec<CacheItem>) {
    taken.into_iter().partition(|item| {
        remove_tree(&item.path);
        fs::symlink_metadata(&item.path).is_err()
    })
}

/// The entries of the cache, the least recently used first. What an earlier
/// eviction could not delete comes before all others.
fn collect_entries(
    evicted: &Path,
    actions_dir: &Path,
    tools_dir: Option<&Path>,
) -> Result<Vec<CacheItem>, CacheError> {
    let mut entries = collect_evicted(evicted)?;
    entries.extend(collect_action_entries(actions_dir)?);
    if let Some(tools_dir) = tools_dir {
        entries.extend(collect_tool_entries(tools_dir)?);
    }
    entries.sort_by_key(|item| item.last_used_ns);
    Ok(entries)
}

fn collect_action_entries(actions_dir: &Path) -> Result<Vec<CacheItem>, CacheError> {
    let mut items = Vec::new();
    for repo_dir in child_dirs(actions_dir)? {
        if is_temp_dir(&repo_dir) {
            continue;
        }
        for entry_dir in child_dirs(&repo_dir)? {
            let completed = marker_path(&entry_dir, ".completed");
            let last_used = marker_path(&entry_dir, ".last_used");
            let bytes = dir_size(&entry_dir).saturating_add(file_size(&completed));
            let last_used_ns = read_last_used(&last_used).unwrap_or_else(|| mtime_ns(&entry_dir));
            items.push(CacheItem {
                is_tool: false,
                path: entry_dir.clone(),
                sidecars: vec![completed, last_used, marker_path(&entry_dir, OPEN)],
                parent_roots: vec![repo_dir.clone()],
                bytes,
                last_used_ns,
            });
        }
    }
    Ok(items)
}

fn collect_tool_entries(tools_dir: &Path) -> Result<Vec<CacheItem>, CacheError> {
    let mut items = Vec::new();
    for tool_dir in child_dirs(tools_dir)? {
        if is_temp_dir(&tool_dir) {
            continue;
        }
        collect_tool_dir_entries(&tool_dir, &mut items)?;
    }
    Ok(items)
}

fn collect_tool_dir_entries(tool_dir: &Path, items: &mut Vec<CacheItem>) -> Result<(), CacheError> {
    for version_dir in child_dirs(tool_dir)? {
        for arch_dir in child_dirs(&version_dir)? {
            let complete = marker_path(&arch_dir, ".complete");
            let last_used = marker_path(&arch_dir, ".last_used");
            let bytes = dir_size(&arch_dir).saturating_add(file_size(&complete));
            let last_used_ns = read_last_used(&last_used)
                .or_else(|| complete.is_file().then(|| mtime_ns(&complete)))
                .unwrap_or_else(|| mtime_ns(&arch_dir));
            items.push(CacheItem {
                is_tool: true,
                path: arch_dir,
                sidecars: vec![complete, last_used],
                parent_roots: vec![version_dir.clone(), tool_dir.to_path_buf()],
                bytes,
                last_used_ns,
            });
        }
    }
    Ok(())
}

/// The entry `<tool>/<version>/<arch>` of the directory `path` of a job.
fn tool_entry(tools_dir: &Path, path: &Path) -> Option<PathBuf> {
    let inside = path
        .strip_prefix(tools_dir)
        .or_else(|_| path.strip_prefix(CONTAINER_TOOLS))
        .ok()?;
    let mut names = inside.components();
    let entry: Vec<&OsStr> = names
        .by_ref()
        .take(3)
        .filter_map(|name| match name {
            Component::Normal(name) => Some(name),
            _ => None,
        })
        .collect();
    (entry.len() == 3).then(|| entry.iter().collect())
}

/// Whether every part of `entry` below `tools_dir` is a directory and no link.
fn is_real_dir(tools_dir: &Path, entry: &Path) -> bool {
    let parts = entry.ancestors().take(3);
    let mut kinds = parts.map(|part| fs::symlink_metadata(tools_dir.join(part)));
    kinds.all(|kind| kind.is_ok_and(|kind| kind.is_dir()))
}

/// Writes the time of the last use of a tool. Containers can write beside it,
/// so a link there is replaced and never followed.
fn note_tool(path: &Path, now: SystemTime) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let mut file = File::options().write(true).create_new(true).open(path)?;
    file.write_all(nanoseconds(now).to_string().as_bytes())
}

fn child_dirs(dir: &Path) -> Result<Vec<PathBuf>, CacheError> {
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)?;
        if !meta.file_type().is_symlink() && meta.is_dir() {
            out.push(path);
        }
    }
    Ok(out)
}

fn is_temp_dir(path: &Path) -> bool {
    path.file_name()
        .and_then(OsStr::to_str)
        .is_some_and(|name| name.starts_with("_tmp_"))
}

fn marker_path(entry_dir: &Path, suffix: &str) -> PathBuf {
    let mut os = entry_dir.as_os_str().to_os_string();
    os.push(suffix);
    PathBuf::from(os)
}

fn file_size(path: &Path) -> u64 {
    fs::symlink_metadata(path).map_or(0, |meta| meta.len())
}

/// The bytes of the files under `dir`. No link is followed, and what cannot
/// be read counts as empty.
#[must_use]
pub fn dir_size(dir: &Path) -> u64 {
    let Ok(meta) = fs::symlink_metadata(dir) else {
        return 0;
    };
    if meta.file_type().is_symlink() {
        return u64::try_from(fs::read_link(dir).map_or(0, |p| p.as_os_str().len())).unwrap_or(0);
    }
    if !meta.is_dir() {
        return meta.len();
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .fold(0_u64, |acc, e| acc.saturating_add(dir_size(&e.path())))
}

fn write_last_used(path: &Path, now: SystemTime) -> io::Result<()> {
    write_atomic(path, nanoseconds(now).to_string().as_bytes())
}

fn nanoseconds(time: SystemTime) -> u128 {
    time.duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
}

/// Waits until everything under `dir` is on the disk. An entry of the cache
/// counts as complete by its marker alone, so its files must come first.
///
/// # Errors
///
/// A file could not be read or written.
#[cfg(target_os = "linux")]
pub fn sync_tree(dir: &Path) -> io::Result<()> {
    Ok(rustix::fs::syncfs(File::open(dir)?)?)
}

/// Gives everything under `dir` to the disk. An entry of the cache counts as
/// complete by its marker alone, so its files must come first.
///
/// # Errors
///
/// A file could not be read or written.
#[cfg(not(target_os = "linux"))]
pub fn sync_tree(dir: &Path) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            sync_tree(&entry.path())?;
        } else if kind.is_file() {
            sync_file(&entry.path())?;
        }
    }
    Ok(())
}

/// The sync of the marker also empties the cache of the drive.
#[cfg(all(unix, not(target_os = "linux")))]
fn sync_file(path: &Path) -> io::Result<()> {
    Ok(rustix::fs::fsync(File::open(path)?)?)
}

#[cfg(windows)]
fn sync_file(path: &Path) -> io::Result<()> {
    File::options().write(true).open(path)?.sync_all()
}

fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let Some(parent) = path.parent() else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "path has no parent directory",
        ));
    };
    fs::create_dir_all(parent)?;
    let tmp = parent.join(format!(".tmp-{}", std::process::id()));
    let mut file = File::create(&tmp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    fs::rename(&tmp, path)
}

fn read_last_used(path: &Path) -> Option<u128> {
    fs::read_to_string(path).ok()?.trim().parse().ok()
}

fn mtime_ns(path: &Path) -> u128 {
    fs::symlink_metadata(path)
        .ok()
        .and_then(|meta| meta.modified().ok())
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos())
}

fn remove_tree(path: &Path) {
    clean_temp(path);
    let _ = fs::remove_dir(path);
}

/// Copies `cached_dir` to `dest_dir` and writes `.completed`. The files are no
/// links to the cache, because a job can write to its own.
///
/// # Errors
///
/// Refuses symlinks escaping `cached_dir` or filesystem failures.
pub fn materialize_action(cached_dir: &Path, dest_dir: &Path) -> Result<(), CacheError> {
    let completed = marker_path(dest_dir, ".completed");
    if dest_dir.exists() {
        remove_tree(dest_dir);
    }
    if completed.exists() {
        let _ = fs::remove_file(&completed);
    }
    let root = fs::canonicalize(cached_dir)?;
    fs::create_dir_all(dest_dir)?;
    copy_dir_tree(&root, cached_dir, dest_dir, 0)?;
    write_atomic(&completed, &[])?;
    Ok(())
}

fn copy_dir_tree(
    cache_root: &Path,
    src_dir: &Path,
    dst_dir: &Path,
    depth: usize,
) -> Result<(), CacheError> {
    for entry in fs::read_dir(src_dir)? {
        copy_tree_entry(cache_root, &entry?, dst_dir, depth)?;
    }
    Ok(())
}

fn copy_tree_entry(
    cache_root: &Path,
    entry: &fs::DirEntry,
    dst_dir: &Path,
    depth: usize,
) -> Result<(), CacheError> {
    let src = entry.path();
    let dst = dst_dir.join(entry.file_name());
    let meta = fs::symlink_metadata(&src)?;
    if meta.file_type().is_symlink() {
        return copy_symlink(cache_root, &src, &dst, depth);
    }
    if meta.is_dir() {
        fs::create_dir_all(&dst)?;
        return copy_dir_tree(cache_root, &src, &dst, depth + 1);
    }
    fs::copy(&src, &dst)?;
    Ok(())
}

fn copy_symlink(cache_root: &Path, src: &Path, dst: &Path, depth: usize) -> Result<(), CacheError> {
    let link_target = fs::read_link(src)?;
    validate_cached_symlink(cache_root, src, &link_target, depth)?;
    crate::modes::symlink(&link_target, dst)?;
    Ok(())
}

fn validate_cached_symlink(
    cache_root: &Path,
    src: &Path,
    link_target: &Path,
    depth: usize,
) -> Result<(), CacheError> {
    if link_target.is_absolute() {
        return Err(CacheError::UnsafeSymlink(src.display().to_string()));
    }
    let mut current = i64::try_from(depth).unwrap_or(i64::MAX);
    for comp in link_target.components() {
        match comp {
            Component::CurDir => {}
            Component::Normal(_) => current += 1,
            Component::ParentDir => {
                current -= 1;
                if current < 0 {
                    return Err(CacheError::UnsafeSymlink(src.display().to_string()));
                }
            }
            Component::RootDir | Component::Prefix(_) => {
                return Err(CacheError::UnsafeSymlink(src.display().to_string()));
            }
        }
    }
    if let Ok(resolved) = fs::canonicalize(src)
        && !resolved.starts_with(cache_root)
    {
        return Err(CacheError::UnsafeSymlink(src.display().to_string()));
    }
    Ok(())
}

#[cfg(test)]
#[path = "cache_tests.rs"]
mod tests;
