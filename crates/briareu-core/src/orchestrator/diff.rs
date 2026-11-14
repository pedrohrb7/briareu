//! The sources of the code diffs (spec "apply-to-my-folder", Design 16.3 and 16.5): the preview
//! cache behind the apply dialog's diffs, `get_apply_diff`, and `get_change_diff` for a worker's
//! result and for the orchestration branch.
//!
//! Neither method writes an entry or a row, takes the repository lock or runs a git command
//! that writes (rule 47). Contents are never logged.
//!
//! # The preview cache
//!
//! An apply preview is computed from the folder at one moment; its diffs must show that moment
//! even if the user edits files afterwards (rule 41). [`PreviewCache`] keeps the file versions of
//! the latest preview per orchestration (per worker in manual mode), found again by the
//! preview's token. A new preview of a key replaces the old one, an apply that reached the
//! folder drops it, an entry unused for 30 minutes is dropped on the next access, and the kept
//! content is capped at 256 MiB, evicting the least recently used entries of other keys first.
//! The cache is memory only.

use std::collections::HashSet;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use super::apply::bounded;
use super::dispatch::repo_present;
use super::{Inner, Orchestrator, OrchestratorError};
use crate::apply::{
    ApplyConflict, ConflictResolution, Prepared, PreviewFiles, PreviewItem, PreviewResolution,
    marker_flags,
};
use crate::diff::{
    CodeChange, CodeDiff, CodeDiffBody, DiffUnavailableReason, FolderRef, MAX_VERSION_BYTES,
    Options, TooLargeReason, Version, compute,
};
use crate::id::{OrchestrationId, SummaryId, WorkerId};
use crate::log::{ApplyChange, ChangedFileStatus, PlannedFile};
use crate::state::WorkerRole;
use crate::store::read;
use crate::store::rows::{OrchestrationMode, OrchestrationRow, TaskRow, WorkerRow};
use crate::store::unix_millis;

/// The most content the cache keeps (256 MiB).
pub(crate) const PREVIEW_CACHE_BYTES: u64 = 256 * 1024 * 1024;
/// An entry nobody used for this long is dropped on the next access.
pub(crate) const PREVIEW_IDLE: Duration = Duration::from_secs(30 * 60);

/// Why a diff cannot be answered.
#[derive(Debug, thiserror::Error)]
pub(crate) enum DiffError {
    /// No cached preview has this token for this orchestration (or worker): refresh.
    #[error("this preview expired")]
    PreviewExpired,
    /// The path is not in the preview's or the result's file list.
    #[error("{0} is not one of the changed files")]
    PathNotFound(String),
    #[error(transparent)]
    Orchestrator(#[from] OrchestratorError),
}

// ---------------------------------------------------------------------------------------------
// The preview cache
// ---------------------------------------------------------------------------------------------

/// One orchestration, or one manual worker.
pub(crate) type PreviewKey = (OrchestrationId, Option<WorkerId>);

/// Where a preview's two folders are, for "Open folder" (rule 38).
pub(super) struct PreviewOrigin {
    /// The user's folder.
    pub(super) folder: PathBuf,
    /// The agents' side: the orchestration's worktree or the manual worker's.
    pub(super) new_folder: Option<(FolderRef, PathBuf)>,
}

/// What the cache keeps of one preview.
#[derive(Debug)]
pub(crate) struct CachedPreview {
    pub(crate) token: String,
    /// Unix milliseconds the preview was computed at.
    pub(crate) as_of: u64,
    pub(crate) preview: crate::apply::Preview,
    pub(crate) files: PreviewFiles,
    folder: PathBuf,
    new_folder: Option<(FolderRef, PathBuf)>,
    /// Paths of the items dropped because the preview alone was over the cap.
    hidden: HashSet<String>,
}

struct Slot {
    data: Arc<CachedPreview>,
    bytes: u64,
    last_used: Instant,
}

/// See the module documentation.
pub(crate) struct PreviewCache {
    slots: std::collections::HashMap<PreviewKey, Slot>,
    total: u64,
    budget: u64,
    idle: Duration,
}

impl Default for PreviewCache {
    fn default() -> Self {
        Self::new(PREVIEW_CACHE_BYTES, PREVIEW_IDLE)
    }
}

impl PreviewCache {
    pub(crate) fn new(budget: u64, idle: Duration) -> Self {
        Self {
            slots: std::collections::HashMap::new(),
            total: 0,
            budget,
            idle,
        }
    }

    /// Drops the entries nobody used for the idle time.
    fn expire(&mut self, now: Instant) {
        let idle = self.idle;
        let mut freed = 0;
        self.slots.retain(|_, slot| {
            let keep = now.saturating_duration_since(slot.last_used) <= idle;
            if !keep {
                freed += slot.bytes;
            }
            keep
        });
        self.total -= freed;
    }

    /// Keeps `data` for `key`, replacing the key's previous preview. A preview over the budget
    /// keeps its first files in list order up to the budget; the others are answered as too
    /// large. Other keys' least recently used entries go first when the total is over the
    /// budget.
    pub(crate) fn insert(&mut self, now: Instant, key: PreviewKey, mut data: CachedPreview) {
        self.expire(now);
        self.remove(key);
        if data.files.bytes() > self.budget {
            data.hidden = data.files.keep_within(self.budget).into_iter().collect();
        }
        let bytes = data.files.bytes();
        while self.total + bytes > self.budget {
            let Some(oldest) = self
                .slots
                .iter()
                .min_by_key(|(_, slot)| slot.last_used)
                .map(|(key, _)| *key)
            else {
                break;
            };
            self.remove(oldest);
        }
        self.total += bytes;
        self.slots.insert(
            key,
            Slot {
                data: Arc::new(data),
                bytes,
                last_used: now,
            },
        );
    }

    /// The preview of `key` when its token is `token`; counts as a use.
    pub(crate) fn get(
        &mut self,
        now: Instant,
        key: PreviewKey,
        token: &str,
    ) -> Option<Arc<CachedPreview>> {
        self.expire(now);
        let slot = self.slots.get_mut(&key)?;
        if slot.data.token != token {
            return None;
        }
        slot.last_used = now;
        Some(Arc::clone(&slot.data))
    }

    pub(crate) fn remove(&mut self, key: PreviewKey) {
        if let Some(slot) = self.slots.remove(&key) {
            self.total -= slot.bytes;
        }
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.slots.len()
    }

    #[cfg(test)]
    pub(crate) fn total_bytes(&self) -> u64 {
        self.total
    }
}

impl Inner {
    fn previews(&self) -> MutexGuard<'_, PreviewCache> {
        self.previews.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Keeps `prepared`'s versions for the diffs of its preview; returns the preview and when
    /// it was computed.
    pub(super) fn remember(
        &self,
        id: OrchestrationId,
        worker_id: Option<WorkerId>,
        prepared: Prepared,
        origin: PreviewOrigin,
    ) -> (crate::apply::Preview, u64) {
        let Prepared { preview, files } = prepared;
        let as_of = unix_millis();
        let data = CachedPreview {
            token: preview.token.clone(),
            as_of,
            preview: preview.clone(),
            files,
            folder: origin.folder,
            new_folder: origin.new_folder,
            hidden: HashSet::new(),
        };
        self.previews()
            .insert(Instant::now(), (id, worker_id), data);
        (preview, as_of)
    }

    /// Drops the preview of a key: the folder it described changed.
    pub(super) fn forget_preview(&self, id: OrchestrationId, worker_id: Option<WorkerId>) {
        self.previews().remove((id, worker_id));
    }
}

// ---------------------------------------------------------------------------------------------
// Answers
// ---------------------------------------------------------------------------------------------

/// The view of an apply preview file a caller wants shown whole (rule 31).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ApplyDiffView {
    Write,
    Yours,
    Agents,
    Markers,
}

/// The diff views of one path of an apply preview.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ApplyFileDiffData {
    pub(crate) path: String,
    /// When the preview was computed.
    pub(crate) as_of: u64,
    pub(crate) view: ApplyFileViewData,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ApplyFileViewData {
    /// A file the apply writes; `combined` when it merges the user's edits with the agents'.
    Write {
        diff: CodeDiff,
        combined: bool,
    },
    /// The folder already has the agents' version.
    AlreadyInFolder,
    Conflict(Box<ConflictViews>),
}

/// The three views of a conflicting file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ConflictViews {
    pub(crate) conflict: ApplyConflict,
    /// The base against the folder's file (or the file at the user's new name).
    pub(crate) yours: CodeDiff,
    /// The base against the agents' version.
    pub(crate) agents: CodeDiff,
    pub(crate) markers: MarkersViewData,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MarkersViewData {
    /// The folder's file against the file the markers mode would write.
    WithMarkers { diff: CodeDiff, marker_lines: u32 },
    /// The user's version stays; the agents' version is named in the result.
    KeepsYours { agent_version: Option<String> },
}

/// What a result diff reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChangeSource {
    /// A worker that ended (any attempt).
    Worker(WorkerId),
    /// The orchestration branch as a review summary described it.
    Branch(SummaryId),
}

/// Where the new side of a result diff was read from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ReadFrom {
    Worktree,
    Commit(String),
    /// Nothing could be read: the diff says why.
    None,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ChangeDiffData {
    pub(crate) diff: CodeDiff,
    pub(crate) read_from: ReadFrom,
    /// A manual worker's uncommitted files left with its folder (rule 44).
    pub(crate) uncommitted_unavailable: bool,
}

// ---------------------------------------------------------------------------------------------
// get_apply_diff
// ---------------------------------------------------------------------------------------------

/// The folders a "too large" body offers to open, already checked to exist.
#[derive(Debug, Clone, Default)]
struct Folders {
    old: Option<FolderRef>,
    new: Option<FolderRef>,
}

impl Folders {
    fn fill(&self, diff: &mut CodeDiff) {
        if let CodeDiffBody::TooLarge {
            old_folder,
            new_folder,
            ..
        } = &mut diff.body
        {
            old_folder.clone_from(&self.old);
            new_folder.clone_from(&self.new);
        }
    }

    fn done(&self, mut diff: CodeDiff) -> CodeDiff {
        self.fill(&mut diff);
        diff
    }
}

async fn is_dir(path: &Path) -> bool {
    tokio::fs::metadata(path)
        .await
        .map(|meta| meta.is_dir())
        .unwrap_or(false)
}

fn change_of_planned(change: ApplyChange) -> CodeChange {
    match change {
        ApplyChange::Added => CodeChange::Added,
        ApplyChange::Deleted => CodeChange::Deleted,
        ApplyChange::Renamed => CodeChange::Renamed,
        ApplyChange::Modified | ApplyChange::ModeChanged => CodeChange::Modified,
    }
}

/// A diff the cache could not keep the content of.
fn preview_too_large(
    path: &str,
    old_path: Option<&str>,
    change: CodeChange,
    folders: &Folders,
) -> CodeDiff {
    CodeDiff {
        path: path.to_owned(),
        old_path: old_path.map(str::to_owned),
        change,
        old: None,
        new: None,
        mode: None,
        added: None,
        removed: None,
        body: CodeDiffBody::TooLarge {
            reason: TooLargeReason::PreviewSize,
            old_folder: folders.old.clone(),
            new_folder: folders.new.clone(),
        },
    }
}

fn item<'a>(files: &'a PreviewFiles, path: &str) -> Option<&'a PreviewItem> {
    files.items.iter().find(|item| item.path == path)
}

fn options(whole: Option<ApplyDiffView>, view: ApplyDiffView) -> Options {
    Options {
        whole_file: whole == Some(view),
        marker_flags: None,
    }
}

/// The view of a file the apply writes.
fn write_view(
    cached: &CachedPreview,
    file: &PlannedFile,
    whole: Option<ApplyDiffView>,
    folders: &Folders,
) -> Option<ApplyFileViewData> {
    let new = item(&cached.files, &file.path)?;
    let old = match &file.old_path {
        Some(old_path) => item(&cached.files, old_path)?,
        None => new,
    };
    let PreviewResolution::Write { after, combined } = &new.resolution else {
        return None;
    };
    let hidden = cached.hidden.contains(&new.path) || cached.hidden.contains(&old.path);
    let diff = if hidden {
        preview_too_large(
            &file.path,
            file.old_path.as_deref(),
            change_of_planned(file.change),
            folders,
        )
    } else {
        folders.done(compute(
            &file.path,
            file.old_path.as_deref(),
            &old.user,
            after,
            &options(whole, ApplyDiffView::Write),
        ))
    };
    Some(ApplyFileViewData::Write {
        diff,
        combined: *combined,
    })
}

/// The three views of a conflicting file.
fn conflict_view(
    cached: &CachedPreview,
    conflict: &ApplyConflict,
    whole: Option<ApplyDiffView>,
    flags: Option<Vec<bool>>,
    folders: &Folders,
) -> Option<ApplyFileViewData> {
    let item = item(&cached.files, &conflict.path)?;
    let path = conflict.path.as_str();
    let (yours, agents, markers_diff) = if cached.hidden.contains(path) {
        let hidden = || preview_too_large(path, None, CodeChange::Modified, folders);
        (hidden(), hidden(), hidden())
    } else {
        let yours = match cached.files.user_renames.get(path) {
            Some(rename) => compute(
                &rename.to,
                Some(path),
                &item.base,
                &rename.file,
                &options(whole, ApplyDiffView::Yours),
            ),
            None => compute(
                path,
                None,
                &item.base,
                &item.user,
                &options(whole, ApplyDiffView::Yours),
            ),
        };
        let agents = compute(
            path,
            None,
            &item.base,
            &item.agent,
            &options(whole, ApplyDiffView::Agents),
        );
        let markers = match &item.resolution {
            PreviewResolution::Conflict {
                markers: Some(markers),
                ..
            } => compute(
                path,
                None,
                &item.user,
                markers,
                &Options {
                    whole_file: whole == Some(ApplyDiffView::Markers),
                    marker_flags: flags.clone(),
                },
            ),
            _ => preview_too_large(path, None, CodeChange::Modified, folders),
        };
        (yours, agents, markers)
    };
    let has_markers = conflict.resolution == ConflictResolution::Markers
        && matches!(
            &item.resolution,
            PreviewResolution::Conflict {
                markers: Some(_),
                ..
            }
        );
    let markers = if has_markers {
        let marker_lines = flags
            .as_ref()
            .map_or(0, |flags| flags.iter().filter(|flag| **flag).count());
        MarkersViewData::WithMarkers {
            diff: folders.done(markers_diff),
            marker_lines: u32::try_from(marker_lines).unwrap_or(u32::MAX),
        }
    } else {
        MarkersViewData::KeepsYours {
            agent_version: conflict.agent_version.clone(),
        }
    };
    Some(ApplyFileViewData::Conflict(Box::new(ConflictViews {
        conflict: conflict.clone(),
        yours: folders.done(yours),
        agents: folders.done(agents),
        markers,
    })))
}

impl Orchestrator {
    /// The diff of one path of the cached apply preview with `token` (rules 25, 26, 41). The
    /// preview is not recomputed: the folder is shown as it was at `as_of`. `whole_file` names
    /// the one view returned whole (rule 31).
    ///
    /// Errors: [`DiffError::PreviewExpired`] when no cached preview of this orchestration (or
    /// worker) has this token; [`DiffError::PathNotFound`] when the path is neither a written,
    /// an unchanged nor a conflicting file of it.
    pub(crate) async fn get_apply_diff(
        &self,
        id: OrchestrationId,
        worker_id: Option<WorkerId>,
        token: &str,
        path: &str,
        whole_file: Option<ApplyDiffView>,
    ) -> Result<ApplyFileDiffData, DiffError> {
        let inner = &self.inner;
        inner.ensure_running()?;
        let cached = inner
            .previews()
            .get(Instant::now(), (id, worker_id), token)
            .ok_or(DiffError::PreviewExpired)?;
        let preview = &cached.preview;
        let conflict = preview.conflicts.iter().find(|conflict| {
            conflict.path == path
                || conflict.old_path.as_deref() == Some(path)
                || conflict.yours.to.as_deref() == Some(path)
        });
        let file = preview
            .files
            .iter()
            .find(|file| file.path == path || file.old_path.as_deref() == Some(path));
        let folders = Folders {
            old: is_dir(&cached.folder)
                .await
                .then_some(FolderRef::UserFolder),
            new: match &cached.new_folder {
                Some((folder, dir)) if is_dir(dir).await => Some(folder.clone()),
                _ => None,
            },
        };
        let as_of = cached.as_of;
        let answer = |view| ApplyFileDiffData {
            path: path.to_owned(),
            as_of,
            view,
        };
        if let Some(conflict) = conflict {
            let flags = conflict_flags(inner, &cached, conflict).await;
            let (cached, conflict) = (Arc::clone(&cached), conflict.clone());
            let view =
                spawn(move || conflict_view(&cached, &conflict, whole_file, flags, &folders))
                    .await?;
            return view
                .map(answer)
                .ok_or_else(|| DiffError::PathNotFound(path.to_owned()));
        }
        if let Some(file) = file {
            let (cached, file) = (Arc::clone(&cached), file.clone());
            let view = spawn(move || write_view(&cached, &file, whole_file, &folders)).await?;
            return view
                .map(answer)
                .ok_or_else(|| DiffError::PathNotFound(path.to_owned()));
        }
        if preview.unchanged.iter().any(|unchanged| unchanged == path) {
            return Ok(answer(ApplyFileViewData::AlreadyInFolder));
        }
        Err(DiffError::PathNotFound(path.to_owned()))
    }
}

/// The marker-line flags of a conflict's markers file: the one merge rerun this method makes.
async fn conflict_flags(
    inner: &Inner,
    cached: &CachedPreview,
    conflict: &ApplyConflict,
) -> Option<Vec<bool>> {
    if conflict.resolution != ConflictResolution::Markers {
        return None;
    }
    let item = item(&cached.files, &conflict.path)?;
    if cached.hidden.contains(&item.path) {
        return None;
    }
    let PreviewResolution::Conflict {
        markers: Some(Version::File { bytes, .. }),
        merge: Some(inputs),
        ..
    } = &item.resolution
    else {
        return None;
    };
    let call = marker_flags(
        &inner.git,
        &cached.folder,
        inputs,
        &cached.files.marker_label,
        cached.files.style,
        bytes,
    );
    tokio::time::timeout(inner.config.timing.git_timeout, call)
        .await
        .ok()
        .flatten()
}

async fn spawn<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, OrchestratorError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| OrchestratorError::Task(error.to_string()))
}

// ---------------------------------------------------------------------------------------------
// get_change_diff
// ---------------------------------------------------------------------------------------------

/// One entry of a result's changed-files list.
#[derive(Debug, Clone)]
struct Listed {
    path: String,
    old_path: Option<String>,
    change: CodeChange,
}

fn change_of_status(status: ChangedFileStatus) -> CodeChange {
    match status {
        ChangedFileStatus::Added => CodeChange::Added,
        ChangedFileStatus::Deleted => CodeChange::Deleted,
        ChangedFileStatus::Renamed => CodeChange::Renamed,
        ChangedFileStatus::Modified | ChangedFileStatus::TypeChanged => CodeChange::Modified,
    }
}

/// The rows a result diff is read from.
struct Subject {
    row: OrchestrationRow,
    listed: Listed,
    kind: SubjectKind,
}

enum SubjectKind {
    Worker {
        worker: Box<WorkerRow>,
        task: Option<Box<TaskRow>>,
    },
    Branch {
        tip: String,
    },
}

async fn load_subject(
    inner: &Inner,
    id: OrchestrationId,
    source: ChangeSource,
    path: &str,
) -> Result<Subject, DiffError> {
    let not_listed = || DiffError::PathNotFound(path.to_owned());
    match source {
        ChangeSource::Worker(worker_id) => {
            let loaded = inner
                .read(move |conn| {
                    let Some(row) = read::orchestration(conn, id)? else {
                        return Ok(None);
                    };
                    let Some(worker) = read::worker(conn, worker_id)? else {
                        return Ok(Some((row, None)));
                    };
                    let task = match worker.task_id {
                        Some(task_id) => read::task(conn, task_id)?.map(Box::new),
                        None => None,
                    };
                    Ok(Some((row, Some((worker, task)))))
                })
                .await?;
            let (row, worker) =
                loaded.ok_or_else(|| OrchestratorError::from(super::LeaderError::NotFound(id)))?;
            let (worker, task) = worker
                .filter(|(worker, _)| {
                    worker.orchestration_id == id && worker.role == WorkerRole::Worker
                })
                .ok_or(OrchestratorError::WorkerNotFound(worker_id))?;
            // Rule 30: a worker that is still working has no result to show yet.
            if !worker.state.is_final(worker.role) {
                return Err(OrchestratorError::Conflict {
                    worker_id,
                    state: worker.state,
                }
                .into());
            }
            let listed = worker
                .changed_files
                .as_ref()
                .and_then(|files| files.iter().find(|file| file.path == path))
                .map(|file| Listed {
                    path: file.path.clone(),
                    old_path: file.old_path.clone(),
                    change: change_of_status(file.status),
                })
                .ok_or_else(not_listed)?;
            Ok(Subject {
                row,
                listed,
                kind: SubjectKind::Worker {
                    worker: Box::new(worker),
                    task,
                },
            })
        }
        ChangeSource::Branch(summary_id) => {
            let loaded = inner
                .read(move |conn| {
                    let Some(row) = read::orchestration(conn, id)? else {
                        return Ok(None);
                    };
                    let summary = read::summary(conn, summary_id)?
                        .filter(|summary| summary.orchestration_id == id);
                    Ok(Some((row, summary)))
                })
                .await?;
            let (row, summary) =
                loaded.ok_or_else(|| OrchestratorError::from(super::LeaderError::NotFound(id)))?;
            let summary = summary.ok_or_else(|| {
                OrchestratorError::from(super::LeaderError::SummaryNotFound(summary_id.to_string()))
            })?;
            let listed = summary
                .changed_files
                .iter()
                .find(|file| file.path == path)
                .map(|file| Listed {
                    path: file.path.clone(),
                    old_path: file.old_path.clone(),
                    change: change_of_status(file.status),
                })
                .ok_or_else(not_listed)?;
            Ok(Subject {
                row,
                listed,
                kind: SubjectKind::Branch {
                    tip: summary.branch_commit,
                },
            })
        }
    }
}

fn unavailable(
    listed: &Listed,
    reason: DiffUnavailableReason,
    uncommitted_unavailable: bool,
) -> ChangeDiffData {
    ChangeDiffData {
        diff: CodeDiff::unavailable(
            &listed.path,
            listed.old_path.as_deref(),
            listed.change,
            reason,
        ),
        read_from: ReadFrom::None,
        uncommitted_unavailable,
    }
}

/// A file of the commit as a diff version (mode, symbolic link and submodule included), in
/// working-tree form. A blob over the limit is never read.
async fn commit_version(
    inner: &Inner,
    repo: &Path,
    commit: &str,
    path: &str,
    binary_attribute: bool,
) -> Result<Version, OrchestratorError> {
    let Some((mode, oid)) = bounded(inner, inner.git.tree_entry(repo, commit, path)).await? else {
        return Ok(Version::Absent);
    };
    match mode {
        0o160_000 => Ok(Version::Gitlink { oid }),
        0o120_000 => {
            let bytes = bounded(inner, inner.git.show_file(repo, commit, path)).await?;
            Ok(Version::Symlink {
                target: String::from_utf8_lossy(&bytes).into_owned(),
            })
        }
        0o040_000 => Ok(Version::Absent),
        _ => {
            let exec = mode & 0o111 != 0;
            let size = bounded(inner, inner.git.object_size(repo, &oid)).await?;
            if size > MAX_VERSION_BYTES {
                return Ok(Version::TooLarge { size, exec });
            }
            let bytes = bounded(inner, inner.git.filtered_blob(repo, &oid, path)).await?;
            Ok(Version::file(exec, bytes, binary_attribute))
        }
    }
}

#[cfg(unix)]
fn exec_bit(metadata: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    metadata.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn exec_bit(_metadata: &std::fs::Metadata) -> bool {
    false
}

/// The file `path` below `root` on disk. `None` when a folder on the way is a symbolic link
/// (never followed) or the path is not a plain relative one. A file over the limit is not read.
fn read_worktree_version(
    root: &Path,
    path: &str,
    binary_attribute: bool,
) -> io::Result<Option<Version>> {
    let parts: Vec<Component<'_>> = Path::new(path).components().collect();
    let mut current = root.to_path_buf();
    for (n, part) in parts.iter().enumerate() {
        let Component::Normal(name) = part else {
            return Ok(None);
        };
        current.push(name);
        let metadata = match std::fs::symlink_metadata(&current) {
            Ok(metadata) => metadata,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) =>
            {
                return Ok(Some(Version::Absent));
            }
            Err(error) => return Err(error),
        };
        let last = n + 1 == parts.len();
        let kind = metadata.file_type();
        if kind.is_symlink() {
            if !last {
                return Ok(None);
            }
            let target = std::fs::read_link(&current)?;
            return Ok(Some(Version::Symlink {
                target: target.to_string_lossy().into_owned(),
            }));
        }
        if !last {
            if kind.is_dir() {
                continue;
            }
            return Ok(Some(Version::Absent));
        }
        if !kind.is_file() {
            return Ok(Some(Version::Absent));
        }
        let exec = exec_bit(&metadata);
        if metadata.len() > MAX_VERSION_BYTES {
            return Ok(Some(Version::TooLarge {
                size: metadata.len(),
                exec,
            }));
        }
        let bytes = std::fs::read(&current)?;
        return Ok(Some(Version::file(exec, bytes, binary_attribute)));
    }
    Ok(Some(Version::Absent))
}

/// The paths among `paths` that `.gitattributes` marks `merge=binary` or `-merge`.
async fn binary_paths(
    inner: &Inner,
    repo: &Path,
    paths: &[&str],
) -> Result<HashSet<String>, OrchestratorError> {
    let owned: Vec<String> = paths.iter().map(|path| (*path).to_owned()).collect();
    Ok(bounded(inner, inner.git.binary_merge_paths(repo, &owned))
        .await?
        .into_iter()
        .collect())
}

/// The commit that holds a worker's result once its worktree is gone (spec 16.3): the first of
/// the recorded result commit, the leftover commit, the second parent of the accept commit (for
/// the accepted attempt) and the tip of its branch that the repository still has.
async fn result_commit(
    inner: &Inner,
    repo: &Path,
    worker: &WorkerRow,
    task: Option<&TaskRow>,
) -> Result<Result<String, DiffUnavailableReason>, OrchestratorError> {
    let mut candidates: Vec<String> = Vec::new();
    candidates.extend(worker.result_commit.clone());
    candidates.extend(worker.leftover_commit.clone());
    if let Some(task) = task
        && task.accepted_worker_id == Some(worker.id)
        && let Some(accept) = &task.accept_commit
    {
        candidates.extend(bounded(inner, inner.git.second_parent(repo, accept)).await?);
    }
    candidates.extend(bounded(inner, inner.git.branch_tip(repo, &worker.branch)).await?);
    let mut seen = HashSet::new();
    candidates.retain(|commit| seen.insert(commit.clone()));
    for commit in &candidates {
        if bounded(inner, inner.git.commit_exists(repo, commit)).await? {
            return Ok(Ok(commit.clone()));
        }
    }
    Ok(Err(if candidates.is_empty() {
        DiffUnavailableReason::NoRecordedCommit
    } else {
        DiffUnavailableReason::CommitMissing
    }))
}

/// Builds the diff of two sides off the async threads.
async fn finish(
    listed: &Listed,
    old: Version,
    new: Version,
    whole_file: bool,
    folders: Folders,
) -> Result<CodeDiff, OrchestratorError> {
    let (path, old_path) = (listed.path.clone(), listed.old_path.clone());
    spawn(move || {
        folders.done(compute(
            &path,
            old_path.as_deref(),
            &old,
            &new,
            &Options {
                whole_file,
                marker_flags: None,
            },
        ))
    })
    .await
}

impl Orchestrator {
    /// The diff of one file of a worker's result or of the orchestration branch (rules 28 to 30,
    /// 42 to 45), read when asked from where the result is at that moment: the worker's
    /// worktree while it exists, else the commit Briareu recorded for the result.
    ///
    /// Errors: `Conflict` while the worker has not ended, [`DiffError::PathNotFound`] for a path
    /// outside the result's list. A result that cannot be read answers a diff whose body is
    /// `unavailable`, with the list left as it is.
    pub(crate) async fn get_change_diff(
        &self,
        id: OrchestrationId,
        source: ChangeSource,
        path: &str,
        whole_file: bool,
    ) -> Result<ChangeDiffData, DiffError> {
        let inner = &self.inner;
        inner.ensure_running()?;
        let subject = load_subject(inner, id, source, path).await?;
        let repo = PathBuf::from(&subject.row.repo_path);
        let listed = &subject.listed;
        let old_path = listed.old_path.as_deref().unwrap_or(&listed.path);
        match &subject.kind {
            SubjectKind::Worker { worker, task } => {
                let manual = subject.row.mode == OrchestrationMode::Manual;
                let worktree = PathBuf::from(&worker.worktree_path);
                let worktree_exists = is_dir(&worktree).await;
                // Rule 44: the uncommitted files of a manual worker left with its folder.
                let uncommitted_gone = manual && !worktree_exists && worker.result_uncommitted;
                if !repo_present(&repo).await {
                    return Ok(unavailable(
                        listed,
                        DiffUnavailableReason::RepositoryMissing,
                        uncommitted_gone,
                    ));
                }
                let base = worker
                    .base_commit
                    .clone()
                    .unwrap_or_else(|| subject.row.base_commit.clone());
                if !bounded(inner, inner.git.commit_exists(&repo, &base)).await? {
                    return Ok(unavailable(
                        listed,
                        DiffUnavailableReason::CommitMissing,
                        uncommitted_gone,
                    ));
                }
                let binary = binary_paths(inner, &repo, &[&listed.path, old_path]).await?;
                let (new, read_from) = if worktree_exists {
                    let (root, file) = (worktree.clone(), listed.path.clone());
                    let attribute = binary.contains(&listed.path);
                    let read = spawn(move || read_worktree_version(&root, &file, attribute))
                        .await?
                        .map_err(|error| OrchestratorError::Task(error.to_string()))?;
                    match read {
                        Some(version) => (version, ReadFrom::Worktree),
                        None => {
                            return Ok(unavailable(
                                listed,
                                DiffUnavailableReason::OutsideFolder,
                                false,
                            ));
                        }
                    }
                } else {
                    let commit = match result_commit(inner, &repo, worker, task.as_deref()).await? {
                        Ok(commit) => commit,
                        Err(reason) => {
                            return Ok(unavailable(listed, reason, uncommitted_gone));
                        }
                    };
                    if uncommitted_gone {
                        let at_commit =
                            bounded(inner, inner.git.tree_entry(&repo, &commit, &listed.path))
                                .await?;
                        let at_base =
                            bounded(inner, inner.git.tree_entry(&repo, &base, &listed.path))
                                .await?;
                        if at_commit == at_base {
                            return Ok(unavailable(
                                listed,
                                DiffUnavailableReason::UncommittedGone,
                                true,
                            ));
                        }
                    }
                    let version = commit_version(
                        inner,
                        &repo,
                        &commit,
                        &listed.path,
                        binary.contains(&listed.path),
                    )
                    .await?;
                    (version, ReadFrom::Commit(commit))
                };
                let old = commit_version(inner, &repo, &base, old_path, binary.contains(old_path))
                    .await?;
                let folders = Folders {
                    old: None,
                    new: worktree_exists.then_some(FolderRef::Worker {
                        worker_id: worker.id,
                    }),
                };
                let diff = finish(listed, old, new, whole_file, folders).await?;
                Ok(ChangeDiffData {
                    diff,
                    read_from,
                    uncommitted_unavailable: uncommitted_gone,
                })
            }
            SubjectKind::Branch { tip } => {
                if !repo_present(&repo).await {
                    return Ok(unavailable(
                        listed,
                        DiffUnavailableReason::RepositoryMissing,
                        false,
                    ));
                }
                let base = &subject.row.base_commit;
                if !bounded(inner, inner.git.commit_exists(&repo, base)).await?
                    || !bounded(inner, inner.git.commit_exists(&repo, tip)).await?
                {
                    return Ok(unavailable(
                        listed,
                        DiffUnavailableReason::CommitMissing,
                        false,
                    ));
                }
                let binary = binary_paths(inner, &repo, &[&listed.path, old_path]).await?;
                let old =
                    commit_version(inner, &repo, base, old_path, binary.contains(old_path)).await?;
                let new = commit_version(
                    inner,
                    &repo,
                    tip,
                    &listed.path,
                    binary.contains(&listed.path),
                )
                .await?;
                let folders = Folders {
                    old: None,
                    new: match &subject.row.orchestration_worktree {
                        Some(dir) if is_dir(Path::new(dir)).await => Some(FolderRef::Orchestration),
                        _ => None,
                    },
                };
                let diff = finish(listed, old, new, whole_file, folders).await?;
                Ok(ChangeDiffData {
                    diff,
                    read_from: ReadFrom::Commit(tip.clone()),
                    uncommitted_unavailable: false,
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::apply::Preview;
    use crate::git::ConflictStyle;

    fn item(path: &str, size: usize) -> PreviewItem {
        let after = Version::File {
            exec: false,
            bytes: vec![b'x'; size],
            binary_attribute: false,
        };
        PreviewItem {
            path: path.to_owned(),
            base: Version::Absent,
            user: Version::Absent,
            agent: Version::Absent,
            resolution: PreviewResolution::Write {
                after,
                combined: false,
            },
        }
    }

    fn cached(token: &str, items: Vec<PreviewItem>) -> CachedPreview {
        CachedPreview {
            token: token.to_owned(),
            as_of: 1,
            preview: Preview {
                token: token.to_owned(),
                folder_branch: None,
                folder_head: None,
                included_uncommitted: false,
                files: Vec::new(),
                unchanged: Vec::new(),
                conflicts: Vec::new(),
            },
            files: PreviewFiles {
                items,
                renames: HashMap::new(),
                user_renames: HashMap::new(),
                style: ConflictStyle::Merge,
                marker_label: "Briareu".to_owned(),
            },
            folder: PathBuf::from("/repo"),
            new_folder: None,
            hidden: HashSet::new(),
        }
    }

    fn key() -> PreviewKey {
        (OrchestrationId::new(), None)
    }

    #[test]
    fn a_preview_is_found_by_its_token_and_a_new_one_replaces_it() {
        let mut cache = PreviewCache::new(1_000, Duration::from_secs(60));
        let (now, key) = (Instant::now(), key());
        cache.insert(now, key, cached("one", vec![item("a", 100)]));
        assert!(cache.get(now, key, "one").is_some());
        assert!(cache.get(now, key, "other").is_none(), "another token");
        assert!(
            cache
                .get(now, (key.0, Some(WorkerId::new())), "one")
                .is_none()
        );
        assert_eq!(cache.total_bytes(), 100);

        cache.insert(now, key, cached("two", vec![item("b", 40)]));
        assert!(cache.get(now, key, "one").is_none(), "replaced");
        assert!(cache.get(now, key, "two").is_some());
        assert_eq!((cache.len(), cache.total_bytes()), (1, 40));

        cache.remove(key);
        assert!(cache.get(now, key, "two").is_none());
        assert_eq!((cache.len(), cache.total_bytes()), (0, 0));
    }

    #[test]
    fn an_entry_idle_for_thirty_minutes_is_dropped_on_the_next_access() {
        let mut cache = PreviewCache::new(1_000, PREVIEW_IDLE);
        let (start, used, idle) = (Instant::now(), key(), key());
        cache.insert(start, used, cached("u", vec![item("a", 10)]));
        cache.insert(start, idle, cached("i", vec![item("b", 10)]));

        // Using an entry keeps it; the other one goes after 30 minutes without a use.
        let later = start + Duration::from_secs(20 * 60);
        assert!(cache.get(later, used, "u").is_some());
        let much_later = start + Duration::from_secs(40 * 60);
        assert!(cache.get(much_later, used, "u").is_some());
        assert!(
            cache.get(much_later, idle, "i").is_none(),
            "idle for 40 minutes"
        );
        assert_eq!((cache.len(), cache.total_bytes()), (1, 10));
        let gone = much_later + PREVIEW_IDLE + Duration::from_secs(1);
        assert!(cache.get(gone, used, "u").is_none());
        assert_eq!(cache.len(), 0);
    }

    #[test]
    fn the_budget_evicts_the_least_recently_used_other_keys_first() {
        let mut cache = PreviewCache::new(250, Duration::from_secs(3600));
        let (start, a, b, c) = (Instant::now(), key(), key(), key());
        cache.insert(start, a, cached("a", vec![item("a", 100)]));
        cache.insert(
            start + Duration::from_secs(1),
            b,
            cached("b", vec![item("b", 100)]),
        );
        // Using `a` makes `b` the least recently used.
        assert!(cache.get(start + Duration::from_secs(2), a, "a").is_some());
        cache.insert(
            start + Duration::from_secs(3),
            c,
            cached("c", vec![item("c", 100)]),
        );
        let now = start + Duration::from_secs(4);
        assert!(cache.get(now, b, "b").is_none(), "evicted");
        assert!(cache.get(now, a, "a").is_some() && cache.get(now, c, "c").is_some());
        assert_eq!(cache.total_bytes(), 200);
    }

    #[test]
    fn one_preview_over_the_budget_keeps_its_first_files_in_list_order() {
        let mut cache = PreviewCache::new(250, Duration::from_secs(3600));
        let (now, other, big) = (Instant::now(), key(), key());
        cache.insert(now, other, cached("o", vec![item("o", 100)]));
        let items = vec![
            item("a", 100),
            item("b", 100),
            item("c", 100),
            item("d", 10),
        ];
        cache.insert(now, big, cached("big", items));

        // The others made room, and the preview keeps `a` and `b` only (`d` would fit but the
        // list order decides).
        let kept = cache.get(now, big, "big").expect("kept");
        let paths: Vec<&str> = kept
            .files
            .items
            .iter()
            .map(|item| item.path.as_str())
            .collect();
        assert_eq!(paths, ["a", "b"]);
        let mut hidden: Vec<&str> = kept.hidden.iter().map(String::as_str).collect();
        hidden.sort_unstable();
        assert_eq!(hidden, ["c", "d"]);
        assert!(cache.get(now, other, "o").is_none(), "evicted to make room");
        assert_eq!(cache.total_bytes(), 200);
    }
}
