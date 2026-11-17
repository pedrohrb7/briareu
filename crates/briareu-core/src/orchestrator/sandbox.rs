//! What a worker's launch needs from the machine around it: the lists of the OS sandbox of a
//! worker that skips permission prompts (spec 8, 8.2) and the worker's private `TMPDIR` (spec
//! 7.3). Everything here is plain file-system work, run on the blocking pool by its callers.
//!
//! # The deny-list (bypass workers)
//!
//! The sandbox leaves the shared `.git` writable except `config` and `hooks`. [`deny_list`]
//! narrows it: a `denyWrite` entry for each path that exists at launch among the user's `HEAD`,
//! `packed-refs`, tags, other worktrees' administrative folders and every branch ref that is not
//! the worker's own. A `denyWrite` entry for a missing path makes it unreadable and breaks every
//! git command in the worker, so only existing paths are listed and an empty `packed-refs` is
//! created when there is none (an empty file is a valid `packed-refs`).
//!
//! # The private `TMPDIR`
//!
//! `<temp root>/<8-char orchestration id>/<8-char worker id>/`, created 0700 and removed when the
//! worker ends. The sandbox opens unix sockets under `$TMPDIR`, and a sandboxed worker's path is
//! checked against the platform limit: when the home folder is too long, [`prepare_worker_tmp`]
//! falls back to `$XDG_RUNTIME_DIR/briareu` and then to `/tmp/briareu-<uid>`, each only when it
//! passes its owner checks. [`sweep`] removes what a crash left behind.

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};

use crate::adapter::SandboxSpec;
use crate::git::{Git, GitError};
use crate::id::{OrchestrationId, WorkerId};
use crate::store::rows::{OrchestrationRow, PermissionMode};

/// The longest `$TMPDIR` a sandboxed worker can have on Linux: 75 bytes work, 76 make every
/// Bash call fail (measured on Claude Code 2.1.325, spec task 2).
const TMPDIR_LIMIT_LINUX: usize = 75;
/// The same limit on macOS, derived from its 104-byte `sun_path` against Linux's 108. Not
/// measured.
const TMPDIR_LIMIT_MACOS: usize = 71;

/// The longest `$TMPDIR`, in bytes, a sandboxed worker can have on this platform.
pub(crate) const fn tmpdir_limit() -> usize {
    if cfg!(target_os = "macos") {
        TMPDIR_LIMIT_MACOS
    } else {
        TMPDIR_LIMIT_LINUX
    }
}

/// The file a private folder tree names its owner in (the canonical data directory).
const OWNER_FILE: &str = ".owner";

/// The database file that tells a data directory is still in use. The name of `store`'s file.
const STORE_FILE: &str = "briareu.sqlite3";

/// The package caches a sandboxed worker may write to, relative to the home folder, so installs
/// work in bypass (decision 2). Folders that do not exist at launch are left out.
const CACHE_FOLDERS: &[&str] = &[
    ".npm",
    ".cache",
    ".cargo/registry",
    ".cargo/git",
    "go/pkg/mod",
    ".m2/repository",
    ".gradle/caches",
    ".local/share/pnpm",
];

/// Caches that only exist on macOS.
const MACOS_CACHE_FOLDERS: &[&str] = &["Library/Caches"];

/// The package caches under `home` that exist now, for `sandbox.filesystem.allowWrite`.
pub(crate) fn allow_write_list(home: Option<&Path>) -> Vec<PathBuf> {
    let Some(home) = home else {
        return Vec::new();
    };
    let macos = cfg!(target_os = "macos");
    CACHE_FOLDERS
        .iter()
        .chain(MACOS_CACHE_FOLDERS.iter().filter(|_| macos))
        .map(|folder| home.join(folder))
        .filter(|path| path.is_dir())
        .collect()
}

/// Whether Claude Code's sandbox can run on this machine (spec 8, `SandboxSupport`). Decided
/// from the platform and the files on `PATH`; no process is started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SandboxSupport {
    Available,
    /// Linux without some of the packages the sandbox needs.
    Missing {
        packages: Vec<String>,
    },
    /// Native Windows (and any platform the sandbox does not cover).
    UnsupportedPlatform,
}

/// The operating systems the detection tells apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Platform {
    Linux,
    MacOs,
    Other,
}

impl Platform {
    pub(crate) const fn current() -> Self {
        if cfg!(target_os = "linux") {
            Self::Linux
        } else if cfg!(target_os = "macos") {
            Self::MacOs
        } else {
            Self::Other
        }
    }
}

/// The programs the Linux sandbox needs, as package names.
const LINUX_SANDBOX_PROGRAMS: &[&str] = &["bwrap", "socat"];

impl SandboxSupport {
    /// The detection for this machine, reading the real `PATH`.
    pub(crate) fn detect() -> Self {
        Self::detect_with(Platform::current(), std::env::var_os("PATH").as_deref())
    }

    /// The detection for `platform` with `path` as the `PATH` value (`None` = unset).
    pub(crate) fn detect_with(platform: Platform, path: Option<&std::ffi::OsStr>) -> Self {
        match platform {
            Platform::MacOs => Self::Available,
            Platform::Other => Self::UnsupportedPlatform,
            Platform::Linux => {
                let dirs: Vec<PathBuf> = path
                    .map(|p| std::env::split_paths(p).collect())
                    .unwrap_or_default();
                let packages: Vec<String> = LINUX_SANDBOX_PROGRAMS
                    .iter()
                    .filter(|program| {
                        !dirs
                            .iter()
                            .any(|dir| is_executable_file(&dir.join(program)))
                    })
                    .map(|program| (*program).to_owned())
                    .collect();
                if packages.is_empty() {
                    Self::Available
                } else {
                    Self::Missing { packages }
                }
            }
        }
    }

    /// Why bypass is refused, `None` when the sandbox is available.
    pub(crate) fn refusal(&self) -> Option<String> {
        match self {
            Self::Available => None,
            Self::Missing { packages } => Some(format!(
                "Needs bubblewrap and socat (missing: {})",
                packages.join(", ")
            )),
            Self::UnsupportedPlatform => Some("Not available on Windows".to_owned()),
        }
    }
}

fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

/// The sandbox of a worker of `orchestration`: only for bypassed permissions (the other mode's
/// commands need the allowlist). `deny_write` is filled by the runner at launch.
pub(crate) fn sandbox_spec(
    orchestration: &OrchestrationRow,
    allow_remotes: bool,
) -> Option<SandboxSpec> {
    (orchestration.permission_mode == PermissionMode::BypassPermissions).then(|| SandboxSpec {
        allow_write: allow_write_list(std::env::home_dir().as_deref()),
        deny_write: Vec::new(),
        exclude_remote_commands: allow_remotes,
    })
}

// ---------------------------------------------------------------------------------------------
// The deny-list
// ---------------------------------------------------------------------------------------------

/// Why the deny-list could not be built.
#[derive(Debug, thiserror::Error)]
pub(crate) enum DenyListError {
    #[error("git: {0}")]
    Git(#[from] GitError),
    #[error("cannot read the repository's git directory {}: {source}", .path.display())]
    Io { path: PathBuf, source: io::Error },
    #[error("the task that reads the repository's git directory failed: {0}")]
    Task(String),
}

/// Builds the `denyWrite` list of the worker whose worktree is `worktree`, of the orchestration
/// `orchestration` of the repository at `repo_root` (spec 8.2). Creates an empty `packed-refs`
/// when the repository has none, under `repo_lock`.
pub(crate) async fn launch_deny_list(
    git: &Git,
    repo_root: &Path,
    worktree: &Path,
    orchestration: &OrchestrationId,
    repo_lock: &tokio::sync::Mutex<()>,
) -> Result<Vec<PathBuf>, DenyListError> {
    let common = git.common_git_dir(repo_root).await?;
    let own_admin = git.absolute_git_dir(worktree).await?;
    let files = git.ref_storage_is_files(repo_root).await?;
    let short = orchestration.short();
    let _guard = repo_lock.lock().await;
    tokio::task::spawn_blocking(move || deny_list(&common, &own_admin, &short, files))
        .await
        .map_err(|error| DenyListError::Task(error.to_string()))?
}

/// The paths of the shared git directory `common` a sandboxed worker must not write, among
/// those that exist now.
///
/// `own_admin` is the worker's own worktree administrative folder (kept writable), `own_short`
/// the short id of its orchestration (its `refs/heads/briareu/<short id>/` folder stays
/// writable). With `files_backend` false (`reftable`) the ref entries are left out: the layout
/// is not verified, and refs rest on the guard and the check after the worker.
pub(crate) fn deny_list(
    common: &Path,
    own_admin: &Path,
    own_short: &str,
    files_backend: bool,
) -> Result<Vec<PathBuf>, DenyListError> {
    let io_error = |path: &Path| {
        let path = path.to_owned();
        move |source| DenyListError::Io { path, source }
    };
    let mut list = Vec::new();

    if files_backend {
        let packed = common.join("packed-refs");
        // Never truncates one that appeared meanwhile.
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&packed)
        {
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(io_error(&packed)(error)),
        }
        for relative in ["HEAD", "packed-refs", "logs/HEAD", "refs/tags"] {
            let path = common.join(relative);
            if exists(&path) {
                list.push(path);
            }
        }
    }

    // Other worktrees' administrative folders: their `HEAD`, index and logs.
    let worktrees = common.join("worktrees");
    let own_name = own_admin
        .parent()
        .filter(|parent| parent.file_name().is_some_and(|name| name == "worktrees"))
        .and_then(|_| own_admin.file_name());
    for name in sorted_names(&worktrees).map_err(io_error(&worktrees))? {
        if Some(name.as_os_str()) != own_name {
            let path = worktrees.join(&name);
            if is_real_dir(&path) {
                list.push(path);
            }
        }
    }

    if files_backend {
        let heads = common.join("refs").join("heads");
        walk_heads(&heads, Path::new(""), own_short, &mut list).map_err(io_error(&heads))?;
    }
    Ok(list)
}

/// Branch refs under `refs/heads`: every loose ref file outside `briareu/`, and inside it the
/// orchestration branches (files) and every other orchestration's worker-branch folder.
fn walk_heads(
    dir: &Path,
    relative: &Path,
    own_short: &str,
    list: &mut Vec<PathBuf>,
) -> io::Result<()> {
    let names = match sorted_names(dir) {
        Ok(names) => names,
        // No `refs/heads` at all (a repository without branches yet).
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    let in_briareu = relative == Path::new("briareu");
    for name in names {
        let path = dir.join(&name);
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            // Gone since the listing (a branch deleted meanwhile).
            continue;
        };
        let text = name.to_string_lossy();
        if meta.is_symlink() || text.ends_with(".lock") {
            continue;
        }
        if meta.is_dir() {
            if in_briareu {
                if text != own_short {
                    list.push(path);
                }
            } else {
                walk_heads(&path, &relative.join(&name), own_short, list)?;
            }
        } else {
            list.push(path);
        }
    }
    Ok(())
}

/// The entry names of `dir`, sorted. A missing `dir` is an empty list for the callers that look
/// for optional folders.
fn sorted_names(dir: &Path) -> io::Result<Vec<std::ffi::OsString>> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound && dir.ends_with("worktrees") => {
            return Ok(Vec::new());
        }
        Err(error) => return Err(error),
    };
    let mut names = entries
        .map(|entry| entry.map(|entry| entry.file_name()))
        .collect::<io::Result<Vec<_>>>()?;
    names.sort();
    Ok(names)
}

fn exists(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

fn is_real_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir())
}

// ---------------------------------------------------------------------------------------------
// The private TMPDIR
// ---------------------------------------------------------------------------------------------

/// Where private temporary folders go and whose they are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TempSettings {
    /// The configured root (`<home>/.config/briareu/tmp` by default).
    pub(crate) root: PathBuf,
    /// The canonical data directory, written to `.owner` so that several data directories
    /// (tests included) never sweep each other's folders.
    pub(crate) owner: String,
    /// `$XDG_RUNTIME_DIR`, when set. Read once by [`Self::new`]; tests pass their own.
    pub(crate) xdg_runtime_dir: Option<PathBuf>,
    /// The parent of the `/tmp/briareu-<uid>` fallback (`/tmp`).
    pub(crate) tmp_parent: PathBuf,
}

impl TempSettings {
    /// The settings of the data directory `data_dir`, with `root` as the configured root.
    pub(crate) fn new(root: PathBuf, data_dir: &Path) -> Self {
        let owner = std::fs::canonicalize(data_dir).unwrap_or_else(|_| data_dir.to_owned());
        Self {
            root,
            owner: owner.display().to_string(),
            xdg_runtime_dir: std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from),
            tmp_parent: PathBuf::from("/tmp"),
        }
    }
}

/// The default root of the private temporary folders: `<home>/.config/briareu/tmp`, the same on
/// Linux and macOS (the user's choice); `%USERPROFILE%\.config\briareu\tmp` on Windows. With no
/// home folder, `<data dir>/tmp`.
pub(crate) fn default_temp_root(data_dir: &Path) -> PathBuf {
    match std::env::home_dir().filter(|home| home.is_absolute()) {
        Some(home) => home.join(".config").join("briareu").join("tmp"),
        None => data_dir.join("tmp"),
    }
}

/// Why no private temporary folder could be made.
#[derive(Debug, thiserror::Error)]
pub(crate) enum TmpError {
    /// A sandboxed worker's path is over the limit under every usable root.
    #[error(
        "The private temporary folder path is too long for Claude Code's sandbox (`{}`, limit {limit} bytes)",
        .path.display()
    )]
    TooLong { path: PathBuf, limit: usize },
    #[error("cannot create the private temporary folder {}: {source}", .path.display())]
    Io { path: PathBuf, source: io::Error },
}

/// A worker's private temporary folder, removed when dropped. Removing does not follow symlinks
/// and leaves the orchestration folder: a sibling may be creating its own right now.
#[derive(Debug)]
pub(crate) struct WorkerTmp {
    dir: PathBuf,
}

impl WorkerTmp {
    /// The folder, without a trailing separator: the value of `TMPDIR`.
    pub(crate) fn path(&self) -> &Path {
        &self.dir
    }
}

impl Drop for WorkerTmp {
    fn drop(&mut self) {
        match std::fs::remove_dir_all(&self.dir) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                tracing::warn!(%error, path = %self.dir.display(), "cannot remove the private temporary folder");
            }
        }
    }
}

/// Creates the private temporary folder of `worker` (blocking). A sandboxed worker's path is
/// checked against [`tmpdir_limit`] and falls back to the other roots when it does not fit; a
/// worker without the sandbox always uses the configured root. `sandboxed` is true for a worker
/// that may run in Claude Code's sandbox: one launched with Briareu's own, and any worker that
/// loads the user's configuration (Mine), whose settings can enable it.
pub(crate) fn prepare_worker_tmp(
    settings: &TempSettings,
    orchestration: &OrchestrationId,
    worker: &WorkerId,
    sandboxed: bool,
) -> Result<WorkerTmp, TmpError> {
    let orch8 = orchestration.short();
    let worker8 = worker.to_string()[..8].to_owned();
    let place = |root: &Path| root.join(&orch8).join(&worker8);

    let primary = place(&settings.root);
    if !sandboxed {
        return create_worker_dir(&settings.root, &orch8, &worker8, &settings.owner);
    }
    let limit = tmpdir_limit();
    if primary.as_os_str().len() <= limit {
        return create_worker_dir(&settings.root, &orch8, &worker8, &settings.owner);
    }
    let uid = current_uid().map_err(|source| TmpError::Io {
        path: primary.clone(),
        source,
    })?;
    for root in fallback_roots(settings, uid, true) {
        if place(&root).as_os_str().len() <= limit {
            return create_worker_dir(&root, &orch8, &worker8, &settings.owner);
        }
    }
    Err(TmpError::TooLong {
        path: primary,
        limit,
    })
}

fn create_worker_dir(
    root: &Path,
    orch8: &str,
    worker8: &str,
    owner: &str,
) -> Result<WorkerTmp, TmpError> {
    let io_error = |path: &Path| {
        let path = path.to_owned();
        move |source| TmpError::Io { path, source }
    };
    std::fs::create_dir_all(root).map_err(io_error(root))?;
    let orchestration_dir = root.join(orch8);
    create_private_dir(&orchestration_dir).map_err(io_error(&orchestration_dir))?;
    let owner_file = orchestration_dir.join(OWNER_FILE);
    std::fs::write(&owner_file, owner).map_err(io_error(&owner_file))?;
    let dir = orchestration_dir.join(worker8);
    create_private_dir(&dir).map_err(io_error(&dir))?;
    Ok(WorkerTmp { dir })
}

/// Creates `dir` (its parent exists) with mode 0700, or accepts one that exists already and
/// sets that mode on it.
fn create_private_dir(dir: &Path) -> io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    match builder.create(dir) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }
    #[cfg(unix)]
    std::fs::set_permissions(dir, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    Ok(())
}

/// The roots tried after the configured one, in order, each only when it passes its owner
/// checks: `$XDG_RUNTIME_DIR/briareu`, then `/tmp/briareu-<uid>`. With `create`, the second is
/// created 0700 when missing; without it only existing ones count (the sweep).
fn fallback_roots(settings: &TempSettings, uid: u32, create: bool) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(xdg) = settings
        .xdg_runtime_dir
        .as_deref()
        .filter(|xdg| xdg.is_absolute())
        && is_private_dir(xdg, uid, None)
    {
        let root = xdg.join("briareu");
        if (create && create_private_dir(&root).is_ok()) || is_real_dir(&root) {
            roots.push(root);
        }
    }
    let tmp = settings.tmp_parent.join(format!("briareu-{uid}"));
    if create && !exists(&tmp) {
        let _ = create_private_dir_exclusive(&tmp);
    }
    // Present now: it must be a real directory of ours, mode 0700, never a symlink.
    if is_private_dir(&tmp, uid, Some(0o700)) {
        roots.push(tmp);
    }
    roots
}

/// Like [`create_private_dir`], but fails when `dir` exists: the folder in a shared parent is
/// never adopted by changing its mode.
fn create_private_dir_exclusive(dir: &Path) -> io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)
}

/// Whether `path` is a real directory (not a symlink) owned by `uid` and, when `mode` is given,
/// with exactly that permission mask.
#[cfg(unix)]
fn is_private_dir(path: &Path, uid: u32, mode: Option<u32>) -> bool {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    meta.is_dir()
        && meta.uid() == uid
        && mode.is_none_or(|mode| meta.permissions().mode() & 0o777 == mode)
}

/// Windows has no `/tmp` or `XDG_RUNTIME_DIR` to check: the fallbacks are never used.
#[cfg(not(unix))]
fn is_private_dir(_path: &Path, _uid: u32, _mode: Option<u32>) -> bool {
    false
}

/// The effective uid, from the owner of a file this process just created (no extra dependency,
/// the same on Linux and macOS).
#[cfg(unix)]
fn current_uid() -> io::Result<u32> {
    use std::os::unix::fs::MetadataExt;
    static UID: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    if let Some(uid) = UID.get() {
        return Ok(*uid);
    }
    let uid = tempfile::tempfile()?.metadata()?.uid();
    Ok(*UID.get_or_init(|| uid))
}

#[cfg(not(unix))]
fn current_uid() -> io::Result<u32> {
    Ok(0)
}

// ---------------------------------------------------------------------------------------------
// The startup sweep
// ---------------------------------------------------------------------------------------------

/// What [`sweep`] removed.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SweepReport {
    pub(crate) workers: usize,
    pub(crate) orchestrations: usize,
}

/// Removes, under each of the three roots that exists, a worker folder owned by this data
/// directory whose worker is not in `active` (by its 8-character id), an orchestration folder
/// left without worker folders, and an orchestration folder whose `.owner` names a data
/// directory that no longer holds the database. Folders of another live data directory, and
/// folders without an owner file, are left alone (blocking).
pub(crate) fn sweep(settings: &TempSettings, active: &HashSet<String>) -> SweepReport {
    let mut report = SweepReport::default();
    let mut roots = vec![settings.root.clone()];
    if let Ok(uid) = current_uid() {
        roots.extend(fallback_roots(settings, uid, false));
    }
    for root in roots {
        sweep_root(&root, &settings.owner, active, &mut report);
    }
    report
}

fn sweep_root(root: &Path, owner: &str, active: &HashSet<String>, report: &mut SweepReport) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let dir = entry.path();
        if !is_real_dir(&dir) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(dir.join(OWNER_FILE)) else {
            continue;
        };
        if text == owner {
            if sweep_orchestration(&dir, active, report) {
                remove_tree(&dir);
                report.orchestrations += 1;
            }
        } else if !Path::new(&text).join(STORE_FILE).exists() {
            remove_tree(&dir);
            report.orchestrations += 1;
        }
    }
}

/// Removes the inactive worker folders of one orchestration folder and says whether none is
/// left (the orchestration folder is then removable).
fn sweep_orchestration(dir: &Path, active: &HashSet<String>, report: &mut SweepReport) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    let mut kept = false;
    for entry in entries.flatten() {
        let name = entry.file_name();
        if name == OWNER_FILE {
            continue;
        }
        let path = entry.path();
        if is_real_dir(&path) && !active.contains(name.to_string_lossy().as_ref()) {
            remove_tree(&path);
            report.workers += 1;
        } else {
            kept = true;
        }
    }
    !kept
}

fn remove_tree(path: &Path) {
    // `remove_dir_all` does not follow symlinks.
    if let Err(error) = std::fs::remove_dir_all(path)
        && error.kind() != io::ErrorKind::NotFound
    {
        tracing::warn!(%error, path = %path.display(), "cannot remove a leftover temporary folder");
    }
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use super::*;
    use crate::support::repo::{TempRepo, temp_repo};

    fn program(dir: &Path, name: &str, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join(name);
        std::fs::write(&path, "#!/bin/sh\n").expect("write");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).expect("chmod");
    }

    fn detect(platform: Platform, dirs: &[&Path]) -> SandboxSupport {
        let path = std::env::join_paths(dirs).expect("path");
        SandboxSupport::detect_with(platform, Some(&path))
    }

    #[test]
    fn detection_on_linux_needs_bwrap_and_socat_on_path() {
        let first = tempfile::tempdir().expect("dir");
        let second = tempfile::tempdir().expect("dir");
        let missing = |packages: &[&str]| SandboxSupport::Missing {
            packages: packages.iter().map(|p| (*p).to_owned()).collect(),
        };
        assert_eq!(
            detect(Platform::Linux, &[first.path()]),
            missing(&["bwrap", "socat"])
        );
        program(first.path(), "bwrap", 0o755);
        assert_eq!(
            detect(Platform::Linux, &[first.path()]),
            missing(&["socat"])
        );
        // Found in another directory of PATH.
        program(second.path(), "socat", 0o755);
        assert_eq!(
            detect(Platform::Linux, &[first.path(), second.path()]),
            SandboxSupport::Available
        );
        // A file that is not executable does not count.
        program(second.path(), "socat", 0o644);
        assert_eq!(
            detect(Platform::Linux, &[first.path(), second.path()]),
            missing(&["socat"])
        );
        // No PATH at all.
        assert_eq!(
            SandboxSupport::detect_with(Platform::Linux, None),
            missing(&["bwrap", "socat"])
        );
    }

    #[test]
    fn detection_on_macos_and_other_platforms_ignores_path() {
        let empty = tempfile::tempdir().expect("dir");
        assert_eq!(
            detect(Platform::MacOs, &[empty.path()]),
            SandboxSupport::Available
        );
        assert_eq!(
            detect(Platform::Other, &[empty.path()]),
            SandboxSupport::UnsupportedPlatform
        );
    }

    #[test]
    fn refusal_text_names_what_is_missing() {
        assert_eq!(SandboxSupport::Available.refusal(), None);
        let text = SandboxSupport::Missing {
            packages: vec!["socat".into()],
        }
        .refusal()
        .expect("refusal");
        assert!(text.contains("bubblewrap and socat") && text.contains("socat"));
        assert_eq!(
            SandboxSupport::UnsupportedPlatform.refusal().as_deref(),
            Some("Not available on Windows")
        );
    }

    fn names(list: &[PathBuf], common: &Path) -> Vec<String> {
        let mut names: Vec<String> = list
            .iter()
            .map(|path| {
                path.strip_prefix(common)
                    .expect("inside the common dir")
                    .display()
                    .to_string()
            })
            .collect();
        names.sort();
        names
    }

    /// A repository with a linked worktree for the worker, a second orchestration's worktree and
    /// branch, user branches `main` and `feature/x`, a tag, and packed and loose refs.
    struct World {
        repo: TempRepo,
        common: PathBuf,
        own_admin: PathBuf,
        own_short: String,
    }

    impl World {
        fn new() -> Self {
            let repo = temp_repo();
            let own_short = "aaaa1111".to_owned();
            let other_short = "bbbb2222";
            repo.git(&["branch", "feature/x"]);
            repo.git(&["branch", "packed-only"]);
            repo.git(&["tag", "v1"]);
            // Pack what exists, so `main`, `feature/x` and `packed-only` have no loose file; the
            // refs made after this are loose.
            repo.git(&["pack-refs", "--all", "--prune"]);
            repo.git(&["branch", "loose-one"]);
            repo.git(&["branch", &format!("briareu/goal-{own_short}")]);
            repo.git(&["branch", &format!("briareu/other-goal-{other_short}")]);
            repo.git(&["branch", &format!("briareu/{other_short}/s1")]);
            repo.git(&["branch", &format!("briareu/{own_short}/s0")]);
            let own = repo.path().with_file_name(format!(
                "{}-own",
                repo.path().file_name().expect("name").to_string_lossy()
            ));
            let other = repo.path().with_file_name(format!(
                "{}-other",
                repo.path().file_name().expect("name").to_string_lossy()
            ));
            repo.git(&[
                "worktree",
                "add",
                "-b",
                &format!("briareu/{own_short}/mine"),
                &own.display().to_string(),
            ]);
            repo.git(&[
                "worktree",
                "add",
                "-b",
                &format!("briareu/{other_short}/theirs"),
                &other.display().to_string(),
            ]);
            let git = |dir: &Path, args: &[&str]| {
                let out = Command::new("git")
                    .arg("-C")
                    .arg(dir)
                    .args(args)
                    .output()
                    .expect("git");
                String::from_utf8(out.stdout)
                    .expect("utf8")
                    .trim()
                    .to_owned()
            };
            let common = PathBuf::from(git(
                repo.path(),
                &["rev-parse", "--path-format=absolute", "--git-common-dir"],
            ));
            let own_admin = PathBuf::from(git(&own, &["rev-parse", "--absolute-git-dir"]));
            Self {
                repo,
                common,
                own_admin,
                own_short,
            }
        }

        fn list(&self) -> Vec<String> {
            let list = deny_list(&self.common, &self.own_admin, &self.own_short, true)
                .expect("the deny-list builds");
            names(&list, &self.common)
        }
    }

    #[test]
    fn the_deny_list_has_exactly_the_paths_of_section_8_2() {
        let world = World::new();
        let list = world.list();

        // Loose files only: `main` and `feature/x` were packed away, `loose-one` is new.
        assert!(list.contains(&"HEAD".to_owned()), "{list:?}");
        assert!(list.contains(&"packed-refs".to_owned()));
        assert!(list.contains(&"refs/heads/loose-one".to_owned()));
        // The orchestration branches, this one's included.
        assert!(list.contains(&"refs/heads/briareu/goal-aaaa1111".to_owned()));
        assert!(list.contains(&"refs/heads/briareu/other-goal-bbbb2222".to_owned()));
        // The other orchestration's worker-branch folder, a directory entry.
        assert!(list.contains(&"refs/heads/briareu/bbbb2222".to_owned()));
        // The other worktree's admin folder.
        assert_eq!(
            list.iter().filter(|e| e.starts_with("worktrees/")).count(),
            1,
            "{list:?}"
        );
        let own_name = world
            .own_admin
            .file_name()
            .expect("admin name")
            .to_string_lossy()
            .into_owned();
        assert!(!list.contains(&format!("worktrees/{own_name}")));
        // The worker's own worker-branch folder stays writable.
        assert!(!list.iter().any(|e| e.contains("briareu/aaaa1111")));
        // Nothing outside the list's categories.
        for entry in &list {
            assert!(
                matches!(
                    entry.as_str(),
                    "HEAD" | "packed-refs" | "logs/HEAD" | "refs/tags"
                ) || entry.starts_with("worktrees/")
                    || entry.starts_with("refs/heads/"),
                "unexpected entry {entry}"
            );
        }
    }

    #[test]
    fn packed_only_branches_add_no_entry() {
        let world = World::new();

        let list = world.list();

        assert!(!list.iter().any(|e| e.ends_with("packed-only")), "{list:?}");
        assert!(
            !list.iter().any(|e| e == "refs/heads/feature/x"),
            "{list:?}"
        );
    }

    #[test]
    fn loose_user_branches_outside_briareu_are_listed_with_their_folders() {
        let world = World::new();
        world.repo.git(&["branch", "feature/y"]);

        let list = world.list();

        assert!(
            list.contains(&"refs/heads/feature/y".to_owned()),
            "{list:?}"
        );
        // The folder itself is not listed: new refs there stay possible (and are checked).
        assert!(!list.contains(&"refs/heads/feature".to_owned()));
    }

    #[test]
    fn missing_paths_are_left_out_and_packed_refs_is_created_empty() {
        let world = World::new();
        let packed = world.common.join("packed-refs");
        std::fs::remove_file(&packed).expect("remove packed-refs");
        let tags = world.common.join("refs/tags");
        let _ = std::fs::remove_dir_all(&tags);
        let _ = std::fs::remove_file(world.common.join("logs/HEAD"));

        let list = world.list();

        assert!(list.contains(&"packed-refs".to_owned()));
        assert_eq!(std::fs::metadata(&packed).expect("recreated").len(), 0);
        assert!(!list.contains(&"refs/tags".to_owned()));
        assert!(!list.contains(&"logs/HEAD".to_owned()));
    }

    #[test]
    fn an_existing_packed_refs_is_never_truncated() {
        let world = World::new();
        let packed = world.common.join("packed-refs");
        let before = std::fs::read(&packed).expect("packed-refs");
        assert!(!before.is_empty(), "the world packed its refs");

        world.list();

        assert_eq!(std::fs::read(&packed).expect("packed-refs"), before);
    }

    #[test]
    fn a_repository_without_refs_tags_or_logs_still_builds_its_list() {
        let world = World::new();
        world
            .repo
            .git(&["config", "core.logAllRefUpdates", "false"]);
        let _ = std::fs::remove_file(world.common.join("logs/HEAD"));

        let list = world.list();

        assert!(!list.contains(&"logs/HEAD".to_owned()), "{list:?}");
    }

    #[test]
    fn reftable_leaves_out_the_ref_entries_and_keeps_the_worktrees() {
        let world = World::new();

        let list = deny_list(&world.common, &world.own_admin, &world.own_short, false)
            .expect("the deny-list builds");

        let list = names(&list, &world.common);
        assert_eq!(list.len(), 1, "{list:?}");
        assert!(list[0].starts_with("worktrees/"));
    }

    #[test]
    fn a_ref_symlink_and_a_lock_file_are_not_listed() {
        let world = World::new();
        let heads = world.common.join("refs/heads");
        std::os::unix::fs::symlink("main", heads.join("alias")).expect("symlink");
        std::fs::write(heads.join("main.lock"), "").expect("lock");

        let list = world.list();

        assert!(!list.iter().any(|e| e.ends_with("alias")), "{list:?}");
        assert!(!list.iter().any(|e| e.ends_with(".lock")), "{list:?}");
    }

    #[tokio::test]
    async fn the_launch_list_reads_git_and_takes_the_repository_lock() {
        let world = World::new();
        // The worker's worktree is the one whose admin folder is `own_admin`.
        let worktree = PathBuf::from(
            std::fs::read_to_string(world.own_admin.join("gitdir"))
                .expect("gitdir")
                .trim()
                .trim_end_matches("/.git"),
        );
        let lock = tokio::sync::Mutex::new(());
        // Written as the orchestration whose short id is not `aaaa1111`: everything of the
        // other tests' names is then "other".
        let orchestration = OrchestrationId::new();

        let list = launch_deny_list(
            &Git::default(),
            world.repo.path(),
            &worktree,
            &orchestration,
            &lock,
        )
        .await
        .expect("the list builds");

        let list = names(&list, &world.common);
        assert!(list.contains(&"HEAD".to_owned()));
        assert!(list.contains(&"refs/heads/briareu/aaaa1111".to_owned()));
    }

    // -- allowWrite ------------------------------------------------------------------------

    #[test]
    fn the_cache_list_keeps_only_existing_folders() {
        let home = tempfile::tempdir().expect("home");
        std::fs::create_dir_all(home.path().join(".npm")).expect("npm");
        std::fs::create_dir_all(home.path().join(".cargo/registry")).expect("cargo");

        let list = allow_write_list(Some(home.path()));

        assert_eq!(
            list,
            [
                home.path().join(".npm"),
                home.path().join(".cargo/registry")
            ]
        );
        assert!(allow_write_list(None).is_empty());
    }

    // -- TMPDIR ----------------------------------------------------------------------------

    fn settings(root: &Path, owner: &Path) -> TempSettings {
        TempSettings {
            root: root.to_owned(),
            owner: owner.display().to_string(),
            xdg_runtime_dir: None,
            tmp_parent: owner.join("no-tmp"),
        }
    }

    #[test]
    fn the_limit_is_75_bytes_on_linux_and_71_on_macos() {
        assert_eq!(TMPDIR_LIMIT_LINUX, 75);
        assert_eq!(TMPDIR_LIMIT_MACOS, 71);
        assert_eq!(
            tmpdir_limit(),
            if cfg!(target_os = "macos") { 71 } else { 75 }
        );
    }

    #[test]
    fn the_private_folder_is_root_orchestration_worker_with_an_owner_file() {
        let base = tempfile::tempdir().expect("base");
        let owner = base.path().join("data");
        let settings = settings(&base.path().join("tmp"), &owner);
        let orchestration = OrchestrationId::new();
        let worker = WorkerId::new();

        let tmp = prepare_worker_tmp(&settings, &orchestration, &worker, false).expect("made");

        let expected = base
            .path()
            .join("tmp")
            .join(orchestration.short())
            .join(&worker.to_string()[..8]);
        assert_eq!(tmp.path(), expected);
        assert!(tmp.path().is_dir());
        let orchestration_dir = base.path().join("tmp").join(orchestration.short());
        assert_eq!(
            std::fs::read_to_string(orchestration_dir.join(".owner")).expect("owner"),
            owner.display().to_string()
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for dir in [tmp.path(), orchestration_dir.as_path()] {
                let mode = std::fs::metadata(dir).expect("meta").permissions().mode();
                assert_eq!(mode & 0o777, 0o700, "{}", dir.display());
            }
        }
    }

    #[test]
    fn dropping_removes_the_worker_folder_and_keeps_the_orchestration_folder() {
        let base = tempfile::tempdir().expect("base");
        let settings = settings(&base.path().join("tmp"), base.path());
        let orchestration = OrchestrationId::new();
        let tmp =
            prepare_worker_tmp(&settings, &orchestration, &WorkerId::new(), false).expect("made");
        std::fs::write(tmp.path().join("scratch.log"), "x").expect("scratch");
        let dir = tmp.path().to_owned();

        drop(tmp);

        assert!(!dir.exists());
        assert!(dir.parent().expect("parent").is_dir());
    }

    #[test]
    fn a_long_root_is_kept_for_a_worker_without_the_sandbox() {
        let base = tempfile::tempdir().expect("base");
        let long = base.path().join("x".repeat(100));
        let settings = settings(&long, base.path());

        let tmp = prepare_worker_tmp(&settings, &OrchestrationId::new(), &WorkerId::new(), false)
            .expect("made");

        assert!(tmp.path().starts_with(&long));
        assert!(tmp.path().as_os_str().len() > tmpdir_limit());
    }

    #[test]
    fn a_sandboxed_worker_with_a_root_that_fits_keeps_it() {
        let base = tempfile::tempdir().expect("base");
        let short = base.path().join("t");
        let mut settings = settings(&short, base.path());
        // Whatever the prefix of the machine's temp dir, shorten the test's own root.
        settings.root = PathBuf::from(format!("/tmp/b{}", std::process::id()));
        let _cleanup = scopeguard_remove(settings.root.clone());

        let tmp = prepare_worker_tmp(&settings, &OrchestrationId::new(), &WorkerId::new(), true)
            .expect("made");

        assert!(tmp.path().starts_with(&settings.root));
        assert!(tmp.path().as_os_str().len() <= tmpdir_limit());
    }

    /// Removes a folder when dropped (a test root under `/tmp` the test made).
    fn scopeguard_remove(path: PathBuf) -> impl Drop {
        struct Remove(PathBuf);
        impl Drop for Remove {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        Remove(path)
    }

    #[cfg(unix)]
    #[test]
    fn a_long_home_falls_back_to_xdg_runtime_dir_then_to_tmp_briareu_uid() {
        let base = tempfile::tempdir().expect("base");
        let long = base.path().join("y".repeat(100));
        let xdg = tempfile::Builder::new()
            .prefix("x")
            .tempdir_in("/tmp")
            .expect("xdg");
        let mut settings = settings(&long, base.path());
        settings.xdg_runtime_dir = Some(xdg.path().to_owned());
        settings.tmp_parent = xdg.path().join("tmp-parent");
        std::fs::create_dir(&settings.tmp_parent).expect("tmp parent");
        let orchestration = OrchestrationId::new();

        // 1. XDG_RUNTIME_DIR, when it is a directory of the user's and the path fits.
        let first = prepare_worker_tmp(&settings, &orchestration, &WorkerId::new(), true)
            .expect("made under xdg");
        assert!(
            first.path().starts_with(xdg.path().join("briareu")),
            "{first:?}"
        );
        assert!(first.path().as_os_str().len() <= tmpdir_limit());
        drop(first);

        // 2. Without XDG_RUNTIME_DIR: /tmp/briareu-<uid>, created 0700.
        settings.xdg_runtime_dir = None;
        let second = prepare_worker_tmp(&settings, &orchestration, &WorkerId::new(), true)
            .expect("made under the tmp fallback");
        let uid = current_uid().expect("uid");
        assert!(
            second
                .path()
                .starts_with(settings.tmp_parent.join(format!("briareu-{uid}"))),
            "{second:?}"
        );
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(settings.tmp_parent.join(format!("briareu-{uid}")))
                .expect("meta")
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o700);
        }
    }

    #[cfg(unix)]
    #[test]
    fn an_unsafe_tmp_briareu_uid_is_refused() {
        use std::os::unix::fs::PermissionsExt;

        let base = tempfile::tempdir().expect("base");
        let long = base.path().join("z".repeat(100));
        let mut settings = settings(&long, base.path());
        settings.tmp_parent = base.path().join("parent");
        std::fs::create_dir(&settings.tmp_parent).expect("parent");
        let uid = current_uid().expect("uid");
        let fallback = settings.tmp_parent.join(format!("briareu-{uid}"));
        let attempt = |settings: &TempSettings| {
            prepare_worker_tmp(settings, &OrchestrationId::new(), &WorkerId::new(), true)
        };

        // A symlink, even to a good directory.
        let target = base.path().join("elsewhere");
        std::fs::create_dir(&target).expect("target");
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o700)).expect("mode");
        std::os::unix::fs::symlink(&target, &fallback).expect("symlink");
        assert!(matches!(attempt(&settings), Err(TmpError::TooLong { .. })));
        std::fs::remove_file(&fallback).expect("unlink");

        // Not 0700.
        std::fs::create_dir(&fallback).expect("dir");
        std::fs::set_permissions(&fallback, std::fs::Permissions::from_mode(0o755)).expect("mode");
        assert!(matches!(attempt(&settings), Err(TmpError::TooLong { .. })));

        // Owned by another uid.
        assert!(!is_private_dir(&fallback, uid + 1, None));
        std::fs::set_permissions(&fallback, std::fs::Permissions::from_mode(0o700)).expect("mode");
        assert!(is_private_dir(&fallback, uid, Some(0o700)));
        assert!(!is_private_dir(&fallback, uid + 1, Some(0o700)));
        // And now it is usable.
        assert!(attempt(&settings).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn xdg_runtime_dir_must_be_absolute_a_directory_and_the_users() {
        let base = tempfile::tempdir().expect("base");
        let long = base.path().join("w".repeat(100));
        let mut settings = settings(&long, base.path());
        settings.tmp_parent = base.path().join("none");
        let attempt = |settings: &TempSettings| {
            prepare_worker_tmp(settings, &OrchestrationId::new(), &WorkerId::new(), true)
        };

        settings.xdg_runtime_dir = Some(PathBuf::from("relative/runtime"));
        assert!(matches!(attempt(&settings), Err(TmpError::TooLong { .. })));
        settings.xdg_runtime_dir = Some(base.path().join("missing"));
        assert!(matches!(attempt(&settings), Err(TmpError::TooLong { .. })));
        let uid = current_uid().expect("uid");
        assert!(!is_private_dir(base.path(), uid + 1, None));
    }

    #[test]
    fn no_root_that_fits_is_too_long_with_the_path_and_the_limit() {
        let base = tempfile::tempdir().expect("base");
        let long = base.path().join("v".repeat(100));
        let mut settings = settings(&long, base.path());
        settings.tmp_parent = base.path().join("none");

        let error = prepare_worker_tmp(&settings, &OrchestrationId::new(), &WorkerId::new(), true)
            .expect_err("no root fits");

        let text = error.to_string();
        assert!(
            text.contains("too long for Claude Code's sandbox"),
            "{text}"
        );
        assert!(
            text.contains(&format!("limit {} bytes", tmpdir_limit())),
            "{text}"
        );
        assert!(text.contains(&long.display().to_string()), "{text}");
    }

    // -- the sweep -------------------------------------------------------------------------

    /// A data directory that holds a database file.
    fn live_data_dir(base: &Path, name: &str) -> PathBuf {
        let dir = base.join(name);
        std::fs::create_dir_all(&dir).expect("data dir");
        std::fs::write(dir.join(STORE_FILE), "").expect("database");
        dir
    }

    fn make_orchestration(root: &Path, id: &str, owner: &str, workers: &[&str]) {
        let dir = root.join(id);
        std::fs::create_dir_all(&dir).expect("orchestration dir");
        std::fs::write(dir.join(".owner"), owner).expect("owner");
        for worker in workers {
            std::fs::create_dir_all(dir.join(worker)).expect("worker dir");
            std::fs::write(dir.join(worker).join("scratch"), "x").expect("scratch");
        }
    }

    #[test]
    fn the_store_file_name_is_the_one_the_store_creates() {
        let dir = tempfile::tempdir().expect("dir");
        let _store = crate::store::Store::open(dir.path(), crate::store::StoreConfig::default())
            .expect("store");
        assert!(dir.path().join(STORE_FILE).exists());
    }

    #[test]
    fn the_sweep_removes_inactive_workers_empty_orchestrations_and_orphans() {
        let base = tempfile::tempdir().expect("base");
        let ours = live_data_dir(base.path(), "ours");
        let theirs = live_data_dir(base.path(), "theirs");
        let gone = base.path().join("gone-data-dir");
        let root = base.path().join("tmp");
        let settings = settings(&root, &ours);
        let owner = ours.display().to_string();
        // Ours, one active worker and one stale: only the stale one goes.
        make_orchestration(&root, "aaaaaaaa", &owner, &["11111111", "22222222"]);
        // Ours, nothing active: the whole orchestration goes.
        make_orchestration(&root, "bbbbbbbb", &owner, &["33333333"]);
        // Ours and already empty.
        make_orchestration(&root, "cccccccc", &owner, &[]);
        // Another live data directory: left alone.
        make_orchestration(
            &root,
            "dddddddd",
            &theirs.display().to_string(),
            &["44444444"],
        );
        // A data directory that no longer holds a database: removed with its workers.
        make_orchestration(
            &root,
            "eeeeeeee",
            &gone.display().to_string(),
            &["55555555"],
        );
        // No owner file: not ours to judge.
        std::fs::create_dir_all(root.join("ffffffff/66666666")).expect("unowned");
        let active: HashSet<String> = ["11111111".to_owned()].into();

        let report = sweep(&settings, &active);

        assert!(
            root.join("aaaaaaaa/11111111/scratch").exists(),
            "active kept"
        );
        assert!(!root.join("aaaaaaaa/22222222").exists());
        assert!(!root.join("bbbbbbbb").exists());
        assert!(!root.join("cccccccc").exists());
        assert!(root.join("dddddddd/44444444/scratch").exists());
        assert!(!root.join("eeeeeeee").exists());
        assert!(root.join("ffffffff/66666666").exists());
        assert_eq!(report.workers, 2);
        assert_eq!(report.orchestrations, 3);
    }

    #[cfg(unix)]
    #[test]
    fn the_sweep_never_follows_a_symlink() {
        let base = tempfile::tempdir().expect("base");
        let ours = live_data_dir(base.path(), "ours");
        let root = base.path().join("tmp");
        let settings = settings(&root, &ours);
        let precious = base.path().join("precious");
        std::fs::create_dir_all(&precious).expect("precious");
        std::fs::write(precious.join("keep"), "x").expect("keep");
        make_orchestration(&root, "aaaaaaaa", &ours.display().to_string(), &[]);
        std::os::unix::fs::symlink(&precious, root.join("aaaaaaaa/77777777")).expect("symlink");
        std::os::unix::fs::symlink(&precious, root.join("bbbbbbbb")).expect("symlink");

        sweep(&settings, &HashSet::new());

        assert!(precious.join("keep").exists());
    }

    #[test]
    fn the_sweep_of_a_missing_root_is_empty() {
        let base = tempfile::tempdir().expect("base");
        let settings = settings(&base.path().join("missing"), base.path());

        assert_eq!(sweep(&settings, &HashSet::new()), SweepReport::default());
    }

    #[test]
    fn the_default_root_is_under_the_home_config_folder() {
        let root = default_temp_root(Path::new("/data"));

        match std::env::home_dir().filter(|home| home.is_absolute()) {
            Some(home) => assert_eq!(root, home.join(".config/briareu/tmp")),
            None => assert_eq!(root, PathBuf::from("/data/tmp")),
        }
    }
}
