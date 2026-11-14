//! The apply engine (spec "apply-to-my-folder", design 2): puts the agents' accepted work into the
//! user's folder as uncommitted changes, and takes it back.
//!
//! The engine reads three versions of every path (base, agent, the folder's working tree), decides
//! per path ([`plan`]), runs `git merge-file` where both sides changed text, checks the folder
//! around each target ([`checks`]), snapshots what it will replace ([`snapshot`]) and writes all
//! or nothing ([`write`]). It never runs a command that writes the folder's index, refs, stash,
//! config or object database. It knows nothing of the store: the orchestrator (task 7) holds the
//! repository lock, inserts the `applies` row between [`Engine::stage`] and [`Staged::write`], and
//! patches it with the result.
//!
//! API, in the order of an apply: [`Engine::prepare`] (preview and token, no writes),
//! [`Engine::stage`] (recompute, compare the token, write the snapshot), [`Engine::write`], or
//! [`Engine::commit`] for stage plus write; then [`Engine::undo`]; at startup
//! [`Engine::recover_applying`] and [`Engine::recover_undoing`].

mod checks;
mod merge;
mod paths;
mod plan;
mod preview_files;
mod snapshot;
mod source;
mod write;

#[cfg(test)]
mod tests;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};

use serde::Serialize;
use sha2::{Digest, Sha256};

use self::checks::Index;
pub(crate) use self::plan::ConflictKind;
use self::plan::{Decision, Entry, Merged, Sides};
use self::preview_files::Extras;
pub(crate) use self::preview_files::{
    MergeInputs, Prepared, PreviewFiles, PreviewItem, PreviewResolution,
};
use self::snapshot::{Manifest, ManifestFile, Payload, State};
use self::source::{AgentChanges, PathChange};
use self::write::Faults;
#[cfg(test)]
pub(crate) use self::write::{Action, Point};
use crate::git::{ConflictStyle, Git, GitError, GitOperation};
use crate::log::{
    AppliedFile, ApplyChange, FileOutcome, PlannedFile, RollbackReason, RollbackReport, UndoLeft,
    UndoLeftReason, UndoReport,
};
use crate::store::rows::ApplyMode;

impl PreviewFiles {
    /// Keeps the first items, in list order, whose content fits in `cap` bytes together with the
    /// user's renamed files, and drops the rest. Returns the paths of the dropped items.
    pub(crate) fn keep_within(&mut self, cap: u64) -> Vec<String> {
        let items = std::mem::take(&mut self.items);
        let mut used = self.bytes();
        let mut dropped = Vec::new();
        let mut full = false;
        for item in items {
            if full {
                dropped.push(item.path);
                continue;
            }
            // `bytes()` is the one place that knows what an item keeps: ask it about this item
            // alone (the item moves in and out, nothing is copied).
            let mut alone = Self {
                items: vec![item],
                renames: HashMap::new(),
                user_renames: HashMap::new(),
                style: self.style,
                marker_label: String::new(),
            };
            let size = alone.bytes();
            let Some(item) = alone.items.pop() else {
                continue;
            };
            if used.saturating_add(size) > cap {
                full = true;
                dropped.push(item.path);
            } else {
                used += size;
                self.items.push(item);
            }
        }
        dropped
    }
}

/// Which lines of a conflicted file are the marker lines the markers mode writes (rule 55):
/// reruns the merge of `inputs` with marker runs of 31 characters and compares it with
/// `standard`, the bytes the apply writes. `None` when the merge cannot be rerun or the two
/// outputs do not line up (a warning is logged); the caller then marks no line.
pub(crate) async fn marker_flags(
    git: &Git,
    folder: &Path,
    inputs: &MergeInputs,
    marker_label: &str,
    style: ConflictStyle,
    standard: &[u8],
) -> Option<Vec<bool>> {
    let job = plan::MergeJob {
        base: inputs.base.clone(),
        ours: inputs.ours.clone(),
        theirs: inputs.theirs.clone(),
        exec: false,
        user_exec: false,
        both_added: inputs.both_added,
    };
    let labels = ["your folder", "base", marker_label];
    match merge::three_way(git, folder, &job, labels, style, Some(31)).await {
        Ok(crate::git::MergeFileOutcome::Conflicted { content, .. }) => {
            crate::diff::markers::flags(standard, &content)
        }
        Ok(_) => {
            tracing::warn!("the marker run did not conflict; no line is marked");
            None
        }
        Err(error) => {
            tracing::warn!(%error, "could not rerun the merge for the marker lines");
            None
        }
    }
}

/// Git's empty tree, the "before" of an unborn `HEAD`.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// Where the agent's accepted work comes from.
#[derive(Debug, Clone)]
pub(crate) enum Agent {
    /// A commit: the recorded tip of a leader orchestration (or the branch tip of a manual
    /// worker whose worktree is gone).
    Commit { tip: String },
    /// A manual worker's worktree as it is on disk, untracked files included.
    Worktree { path: PathBuf },
}

/// What to apply where.
#[derive(Debug, Clone)]
pub(crate) struct Target {
    /// The user's folder (the repository's working tree root).
    pub(crate) folder: PathBuf,
    /// The base `B`: where the last non-undone apply left the folder, or the base commit.
    pub(crate) base: String,
    pub(crate) agent: Agent,
    /// The third conflict-marker label: `Briareu <orchestration short id>` for a leader
    /// orchestration, `Briareu <orchestration short id> <task slug>` for one manual result. Set
    /// by the orchestrator so the preview's markers are byte for byte what the apply writes.
    pub(crate) marker_label: String,
}

/// Why an apply cannot start (spec 2.9). The orchestrator adds the blockers that come from its
/// own rows (`apply_in_progress`, `not_applicable`, `not_last_apply`, `already_undone`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum ApplyBlocker {
    RepoMissing,
    NotARepository,
    BareRepository,
    OperationInProgress { operation: String },
    NothingToApply,
    UnsafePath { path: String },
    ResultUnavailable,
}

/// Why an engine call failed.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ApplyError {
    #[error("apply blocked: {0:?}")]
    Blocked(ApplyBlocker),
    #[error(transparent)]
    Git(#[from] GitError),
    #[error("file error: {0}")]
    Io(#[from] io::Error),
    #[error("the apply engine's file task failed: {0}")]
    Task(String),
    /// A fault injected by a test simulated a killed process.
    #[error("the process was killed (simulated)")]
    Crashed,
}

text_enum! {
    /// What one side did to a path in a conflict (rule 9).
    pub enum SideAction {
        Modified => "modified",
        Deleted => "deleted",
        Renamed => "renamed",
        Added => "added",
        IgnoredFile => "ignored_file",
        Directory => "directory",
        File => "file",
        SymlinkDir => "symlink_dir",
        CaseVariant => "case_variant",
        Sparse => "sparse",
        None => "none",
    }
}

/// What one side did, with the new name for a rename.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SideChange {
    pub(crate) action: SideAction,
    pub(crate) to: Option<String>,
}

impl SideChange {
    const fn of(action: SideAction) -> Self {
        Self { action, to: None }
    }
}

/// What the apply does with a conflicting path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ConflictResolution {
    /// The conflict has marker bytes (`same_lines`, `both_added`): the markers mode writes them.
    Markers,
    /// The folder's version stays in every mode.
    KeepYours,
}

/// One path that cannot be applied as it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ApplyConflict {
    pub(crate) path: String,
    pub(crate) old_path: Option<String>,
    pub(crate) kind: ConflictKind,
    pub(crate) yours: SideChange,
    pub(crate) agent: SideChange,
    /// What the markers mode does with this path.
    pub(crate) resolution: ConflictResolution,
    /// Where to read the agents' version of a kept conflict whose agent side is not absent.
    pub(crate) agent_version: Option<String>,
}

/// What an apply would do (rule 6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Preview {
    /// Opaque; changes when anything the preview depends on changes.
    pub(crate) token: String,
    pub(crate) folder_branch: Option<String>,
    pub(crate) folder_head: Option<String>,
    /// A manual worker's worktree holds changes beyond its branch tip.
    pub(crate) included_uncommitted: bool,
    /// Paths the apply writes (conflicts excluded).
    pub(crate) files: Vec<PlannedFile>,
    /// Paths where the folder already has the agent's version.
    pub(crate) unchanged: Vec<String>,
    pub(crate) conflicts: Vec<ApplyConflict>,
}

/// What `stage` found.
pub(crate) enum StageOutcome {
    /// The snapshot is written; the folder is untouched.
    Ready(Staged),
    /// The token is stale: nothing was written; confirm this preview instead.
    Changed(Prepared),
    /// There are conflicts and the mode is `clean`: nothing was written.
    Conflicts(Prepared),
}

/// An apply whose snapshot is on disk and whose first file is not yet written.
pub(crate) struct Staged {
    included_uncommitted: bool,
    folder: PathBuf,
    dir: PathBuf,
    manifest: Manifest,
    files: Vec<AppliedFile>,
}

impl Staged {
    /// The files as they will be reported (the outcomes are known before writing).
    /// The folder's `HEAD` the apply was computed against (`None` when unborn).
    pub(crate) fn folder_head(&self) -> Option<String> {
        self.manifest.folder_head.clone()
    }

    /// The folder's checked-out branch (`None` when detached).
    pub(crate) fn folder_branch(&self) -> Option<String> {
        self.manifest.folder_branch.clone()
    }

    /// A manual worker's worktree holds changes beyond its branch tip.
    pub(crate) fn included_uncommitted(&self) -> bool {
        self.included_uncommitted
    }

    pub(crate) fn files(&self) -> &[AppliedFile] {
        &self.files
    }
}

/// How a write ended.
pub(crate) enum WriteOutcome {
    Applied { files: Vec<AppliedFile> },
    RolledBack(RollbackReport),
}

/// How a whole commit ended.
#[cfg(test)]
pub(crate) enum CommitOutcome {
    Applied { files: Vec<AppliedFile> },
    RolledBack(RollbackReport),
    Changed(Prepared),
    Conflicts(Prepared),
}

/// Where an apply keeps its snapshot.
#[derive(Debug, Clone)]
pub(crate) struct SnapshotSlot {
    /// The apply's id as text; its first 8 characters tag temporary files.
    pub(crate) apply_id: String,
    pub(crate) dir: PathBuf,
}

impl SnapshotSlot {
    fn short(&self) -> String {
        self.apply_id.chars().take(8).collect()
    }
}

/// The apply engine.
#[derive(Debug, Clone, Default)]
pub(crate) struct Engine {
    git: Git,
    faults: Faults,
}

/// What one path comes to.
#[expect(
    clippy::large_enum_variant,
    reason = "one value per changed path, held briefly; boxing buys nothing"
)]
enum Resolved {
    Unchanged,
    Write {
        after: Entry,
        combined: bool,
    },
    Conflict {
        conflict: ApplyConflict,
        /// The file with conflict markers, for the kinds that have them.
        markers: Option<Vec<u8>>,
        /// The merge that made `markers`, kept for the preview's marker flags.
        inputs: Option<MergeInputs>,
    },
}

/// One path of the agent's changes with everything decided about it.
struct Item {
    path: String,
    base: Entry,
    user: Entry,
    agent: Entry,
    resolved: Resolved,
}

struct Analysis {
    preview: Preview,
    items: Vec<Item>,
    dirty: Vec<String>,
    /// How to point at the agent's version of a path the folder keeps.
    agent_version: AgentVersion,
    renames: HashMap<String, String>,
    extras: Extras,
}

impl Analysis {
    /// The preview with the versions it judged.
    fn into_prepared(self) -> Prepared {
        Prepared {
            files: preview_files::build(&self.items, self.extras),
            preview: self.preview,
        }
    }
}

enum AgentVersion {
    Commit(String),
    Worktree(PathBuf),
}

impl AgentVersion {
    fn describe(&self, path: &str) -> String {
        match self {
            Self::Commit(tip) => format!("{tip}:{path}"),
            Self::Worktree(root) => root.join(path).display().to_string(),
        }
    }
}

async fn blocking<T, F>(work: F) -> Result<T, ApplyError>
where
    F: FnOnce() -> io::Result<T> + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| ApplyError::Task(e.to_string()))?
        .map_err(ApplyError::Io)
}

impl Engine {
    /// An engine running `git`.
    pub(crate) fn new(git: Git) -> Self {
        Self {
            git,
            faults: Faults::default(),
        }
    }

    /// The engine with test faults.
    #[cfg(test)]
    pub(crate) fn with_faults(mut self, faults: Faults) -> Self {
        self.faults = faults;
        self
    }

    /// The preview of an apply, its token and the file versions it judged. Reads the folder's
    /// conflict style and uses the target's marker label, like [`Self::stage`]. Writes nothing
    /// anywhere.
    pub(crate) async fn prepare(&self, target: &Target) -> Result<Prepared, ApplyError> {
        self.check_repository(&target.folder).await?;
        let style = self.git.conflict_style(&target.folder).await?;
        Ok(self.analyze(target, style).await?.into_prepared())
    }

    /// Recomputes the preview; when its token is `token` and the mode allows the conflicts it
    /// has, writes the snapshot of everything the apply will replace under `slot.dir`.
    pub(crate) async fn stage(
        &self,
        target: &Target,
        token: &str,
        mode: ApplyMode,
        slot: &SnapshotSlot,
    ) -> Result<StageOutcome, ApplyError> {
        let style = self.git.conflict_style(&target.folder).await?;
        let analysis = self.analyze(target, style).await?;
        if analysis.preview.token != token {
            return Ok(StageOutcome::Changed(analysis.into_prepared()));
        }
        if mode == ApplyMode::Clean && !analysis.preview.conflicts.is_empty() {
            return Ok(StageOutcome::Conflicts(analysis.into_prepared()));
        }
        let Analysis {
            preview,
            items,
            dirty,
            agent_version,
            renames,
            extras: _,
        } = analysis;
        let rows = result_rows(&items, mode, &agent_version, &renames);
        let writes: Vec<(&Item, Entry)> = items
            .iter()
            .filter_map(|item| write_entry(item, mode).map(|after| (item, after)))
            .collect();
        let paths: Vec<String> = writes.iter().map(|(i, _)| i.path.clone()).collect();
        let index = self.git.index_entries(&target.folder, &paths).await?;
        let index_oid: HashMap<&str, &str> = index
            .iter()
            .filter(|e| e.stage == 0)
            .map(|e| (e.path.as_str(), e.oid.as_str()))
            .collect();
        let files: Vec<ManifestFile> = writes
            .iter()
            .enumerate()
            .map(|(n, (item, after))| ManifestFile {
                n,
                path: item.path.clone(),
                before: State::of(&item.user),
                after: State::of(after),
                index_oid: index_oid.get(item.path.as_str()).map(|s| (*s).to_owned()),
            })
            .collect();
        let created_dirs = {
            let folder = target.folder.clone();
            let written: Vec<String> = writes
                .iter()
                .filter(|(_, after)| *after != Entry::Absent)
                .map(|(i, _)| i.path.clone())
                .collect();
            blocking(move || Ok(missing_directories(&folder, &written))).await?
        };
        let manifest = Manifest {
            version: 1,
            apply_id: slot.apply_id.clone(),
            folder: target.folder.clone(),
            folder_head: preview.folder_head.clone(),
            folder_branch: preview.folder_branch.clone(),
            dirty_paths: dirty,
            created_dirs,
            temp_tag: slot.short(),
            files,
        };
        let dir = slot.dir.clone();
        let snapshot_manifest = manifest.clone();
        let befores_owned: Vec<(usize, Entry)> = writes
            .iter()
            .enumerate()
            .map(|(n, (i, _))| (n, i.user.clone()))
            .collect();
        let afters_owned: Vec<(usize, Entry)> = writes
            .iter()
            .enumerate()
            .map(|(n, (_, a))| (n, a.clone()))
            .collect();
        blocking(move || {
            let b: Vec<Payload<'_>> = befores_owned
                .iter()
                .map(|(n, entry)| Payload { n: *n, entry })
                .collect();
            let a: Vec<Payload<'_>> = afters_owned
                .iter()
                .map(|(n, entry)| Payload { n: *n, entry })
                .collect();
            snapshot::create(&dir, &snapshot_manifest, &b, &a)
        })
        .await?;
        Ok(StageOutcome::Ready(Staged {
            included_uncommitted: preview.included_uncommitted,
            folder: target.folder.clone(),
            dir: slot.dir.clone(),
            manifest,
            files: rows,
        }))
    }

    /// Deletes the copies of a snapshot (`before/`, `after/`, the undo journal) and keeps its
    /// manifest (spec 2.5 retention). Missing folders are fine.
    pub(crate) async fn prune(dir: &Path) -> Result<(), ApplyError> {
        let dir = dir.to_path_buf();
        blocking(move || snapshot::prune(&dir)).await
    }

    /// Writes a staged apply, all or nothing (spec 2.6, step 2). A re-check that differs or an
    /// I/O error rolls back in this call.
    pub(crate) async fn write(&self, staged: Staged) -> Result<WriteOutcome, ApplyError> {
        let Staged {
            folder,
            dir,
            manifest,
            files,
            ..
        } = staged;
        let faults = self.faults.clone();
        let (result, left) = blocking(move || {
            let mut done = Vec::new();
            let result = write::write_all(&folder, &dir, &manifest, &faults, &mut done);
            let outcome = match result {
                Ok(()) => (Ok(()), Vec::new()),
                Err(write::Interrupt::Crash) => (Err(write::Interrupt::Crash), Vec::new()),
                Err(error) => {
                    let left = write::rollback(&folder, &dir, &manifest, Some(&done));
                    if left.is_empty() {
                        let _ = snapshot::remove_all(&dir);
                    }
                    (Err(error), left)
                }
            };
            Ok(outcome)
        })
        .await?;
        match result {
            Ok(()) => Ok(WriteOutcome::Applied { files }),
            Err(write::Interrupt::Crash) => Err(ApplyError::Crashed),
            Err(write::Interrupt::Changed { path }) => {
                Ok(WriteOutcome::RolledBack(RollbackReport {
                    reason: RollbackReason::FolderChanged,
                    message: format!("{path} changed while the apply was running"),
                    left,
                }))
            }
            Err(write::Interrupt::Io { path, source }) => {
                Ok(WriteOutcome::RolledBack(RollbackReport {
                    reason: RollbackReason::IoError,
                    message: format!("could not write {path}: {source}"),
                    left,
                }))
            }
        }
    }

    /// [`Self::stage`] then [`Self::write`], for callers with no row to insert in between
    /// (the engine tests).
    #[cfg(test)]
    pub(crate) async fn commit(
        &self,
        target: &Target,
        token: &str,
        mode: ApplyMode,
        slot: &SnapshotSlot,
    ) -> Result<CommitOutcome, ApplyError> {
        match self.stage(target, token, mode, slot).await? {
            StageOutcome::Changed(prepared) => Ok(CommitOutcome::Changed(prepared)),
            StageOutcome::Conflicts(prepared) => Ok(CommitOutcome::Conflicts(prepared)),
            StageOutcome::Ready(staged) => Ok(match self.write(staged).await? {
                WriteOutcome::Applied { files } => CommitOutcome::Applied { files },
                WriteOutcome::RolledBack(report) => CommitOutcome::RolledBack(report),
            }),
        }
    }

    /// Rolls back an apply the process left in `applying` (spec 2.6, Crash): every path that
    /// holds its written content goes back, anything else is left and listed.
    pub(crate) async fn recover_applying(&self, dir: &Path) -> Result<RollbackReport, ApplyError> {
        let dir = dir.to_path_buf();
        let left = blocking(move || {
            let manifest = match snapshot::load(&dir) {
                Ok(m) => m,
                // No manifest: the process died before the snapshot was complete, so nothing
                // was written.
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
                Err(e) => return Err(e),
            };
            let left = write::rollback(&manifest.folder, &dir, &manifest, None);
            if left.is_empty() {
                snapshot::remove_all(&dir)?;
            }
            Ok(left)
        })
        .await?;
        Ok(RollbackReport {
            reason: RollbackReason::Interrupted,
            message: "the app closed during the apply; nothing was applied".to_owned(),
            left,
        })
    }

    /// Finishes an undo the process left in `undoing`; undo is idempotent.
    pub(crate) async fn recover_undoing(&self, dir: &Path) -> Result<UndoReport, ApplyError> {
        self.undo(dir).await
    }

    /// Undoes the apply whose snapshot is in `dir` (spec 2.7): restores every touched path that
    /// still holds what the apply wrote, and leaves the others with a reason. Does not delete the
    /// snapshot (the orchestrator does, after the row says `undone`).
    pub(crate) async fn undo(&self, dir: &Path) -> Result<UndoReport, ApplyError> {
        let snapshot_dir = dir.to_path_buf();
        let manifest = {
            let dir = snapshot_dir.clone();
            blocking(move || snapshot::load(&dir)).await?
        };
        let folder = manifest.folder.clone();
        let paths: Vec<String> = manifest.files.iter().map(|f| f.path.clone()).collect();
        let head = self.git.head_commit(&folder).await?;
        let index = self.git.index_entries(&folder, &paths).await?;
        let index_now: HashMap<&str, &str> = index
            .iter()
            .filter(|e| e.stage == 0)
            .map(|e| (e.path.as_str(), e.oid.as_str()))
            .collect();
        let head_moved = head != manifest.folder_head;
        let head_changes: HashMap<String, PathChange> = match (&head, head_moved) {
            (Some(now), true) => {
                let before = manifest.folder_head.as_deref().unwrap_or(EMPTY_TREE);
                self.git
                    .diff_commits_raw(&folder, before, now, false)
                    .await?
                    .into_iter()
                    .map(|c| (c.path.clone(), PathChange::from(c)))
                    .collect()
            }
            _ => HashMap::new(),
        };
        let states = {
            let folder = folder.clone();
            let paths = paths.clone();
            blocking(move || {
                paths
                    .iter()
                    .map(|p| write::current_state(&folder.join(p)))
                    .collect::<io::Result<Vec<State>>>()
            })
            .await?
        };
        let journal = {
            let dir = snapshot_dir.clone();
            blocking(move || Ok(snapshot::journal_read(&dir))).await?
        };
        let mut restored = Vec::new();
        let mut left = Vec::new();
        let mut to_restore = Vec::new();
        for (index_in_manifest, file) in manifest.files.iter().enumerate() {
            let state = &states[index_in_manifest];
            if file.before == file.after {
                continue;
            }
            if *state == file.after {
                let committed = match head_changes.get(&file.path) {
                    Some(change) => {
                        self.head_holds(&folder, change, &file.path, &file.after)
                            .await?
                    }
                    None => false,
                };
                if committed {
                    left.push(UndoLeft {
                        path: file.path.clone(),
                        reason: UndoLeftReason::Committed,
                    });
                } else if index_now.get(file.path.as_str()).map(|s| (*s).to_owned())
                    != file.index_oid
                {
                    left.push(UndoLeft {
                        path: file.path.clone(),
                        reason: UndoLeftReason::Staged,
                    });
                } else {
                    to_restore.push(index_in_manifest);
                }
            } else if *state == file.before {
                if journal.contains(&file.n) {
                    restored.push(file.path.clone());
                }
            } else {
                left.push(UndoLeft {
                    path: file.path.clone(),
                    reason: UndoLeftReason::ChangedAfter,
                });
            }
        }
        let faults = self.faults.clone();
        let manifest_for_restore = manifest.clone();
        let restore_dir = snapshot_dir.clone();
        let restore_folder = folder.clone();
        let to_restore_owned = to_restore.clone();
        let outcome = blocking(move || {
            let journal_dir = restore_dir.clone();
            let result = write::restore(
                &restore_folder,
                &restore_dir,
                &manifest_for_restore,
                &to_restore_owned,
                Some(&faults),
                &mut |n| snapshot::journal_restored(&journal_dir, n),
            );
            if !matches!(result, Err(write::Interrupt::Crash)) {
                write::clean_up(&restore_folder, &manifest_for_restore);
            }
            match result {
                Ok(done) => Ok(Ok(done)),
                Err(write::Interrupt::Crash) => Ok(Err(())),
                Err(write::Interrupt::Io { source, .. }) => Err(source),
                Err(write::Interrupt::Changed { path }) => Err(io::Error::other(path)),
            }
        })
        .await?;
        let Ok((done, failed)) = outcome else {
            return Err(ApplyError::Crashed);
        };
        restored.extend(done.iter().map(|i| manifest.files[*i].path.clone()));
        left.extend(failed.iter().map(|i| UndoLeft {
            path: manifest.files[*i].path.clone(),
            reason: UndoLeftReason::ChangedAfter,
        }));
        restored.sort();
        restored.dedup();
        left.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(UndoReport { restored, left })
    }

    /// Whether the commit `HEAD` now has `after` at the path the diff `change` describes.
    async fn head_holds(
        &self,
        folder: &Path,
        change: &PathChange,
        path: &str,
        after: &State,
    ) -> Result<bool, ApplyError> {
        if change.new_mode == 0 {
            return Ok(*after == State::Absent);
        }
        let entry =
            source::git_entry(&self.git, folder, change.new_mode, &change.new_oid, path).await?;
        Ok(State::of(&entry) == *after)
    }

    async fn check_repository(&self, folder: &Path) -> Result<(), ApplyError> {
        match self.git.repo_root(folder).await {
            Ok(_) => {}
            Err(GitError::NotFound(_)) => return Err(blocked(ApplyBlocker::RepoMissing)),
            Err(GitError::NotARepository(_)) => return Err(blocked(ApplyBlocker::NotARepository)),
            Err(GitError::Bare(_)) => return Err(blocked(ApplyBlocker::BareRepository)),
            Err(other) => return Err(other.into()),
        }
        if let Some(operation) = self.git.operation_in_progress(folder).await? {
            return Err(blocked(ApplyBlocker::OperationInProgress {
                operation: GitOperation::as_str(operation).to_owned(),
            }));
        }
        Ok(())
    }

    /// Reads the three sides, decides every path and builds the preview.
    async fn analyze(&self, target: &Target, style: ConflictStyle) -> Result<Analysis, ApplyError> {
        let marker_label = target.marker_label.as_str();
        let folder = target.folder.as_path();
        self.check_repository(folder).await?;
        if let Agent::Worktree { path } = &target.agent
            && !path.is_dir()
        {
            return Err(blocked(ApplyBlocker::ResultUnavailable));
        }
        let folder_head = self.git.head_commit(folder).await?;
        let folder_branch = self.git.head_ref(folder).await?;
        let AgentChanges {
            changes,
            renames,
            included_uncommitted,
        } = source::agent_changes(&self.git, target).await?;
        for change in &changes {
            if paths::check(&change.path).is_err() {
                return Err(blocked(ApplyBlocker::UnsafePath {
                    path: change.path.clone(),
                }));
            }
        }
        let user_set = source::user_changes(&self.git, folder, &target.base).await?;
        let all_paths: Vec<String> = changes.iter().map(|c| c.path.clone()).collect();
        let users = {
            let (root, paths) = (folder.to_path_buf(), all_paths.clone());
            blocking(move || {
                paths
                    .iter()
                    .map(|p| source::read_disk(&root, p))
                    .collect::<io::Result<Vec<_>>>()
            })
            .await?
        };
        let agents = match &target.agent {
            Agent::Commit { .. } => {
                let mut entries = Vec::with_capacity(changes.len());
                for change in &changes {
                    entries.push(
                        source::git_entry(
                            &self.git,
                            folder,
                            change.new_mode,
                            &change.new_oid,
                            &change.path,
                        )
                        .await?,
                    );
                }
                entries
            }
            Agent::Worktree { path } => {
                let (root, paths) = (path.clone(), all_paths.clone());
                blocking(move || {
                    paths
                        .iter()
                        .map(|p| source::read_disk(&root, p))
                        .collect::<io::Result<Vec<_>>>()
                })
                .await?
            }
        };
        let mut bases = Vec::with_capacity(changes.len());
        for (change, user) in changes.iter().zip(&users) {
            bases.push(if user_set.contains(&change.path) {
                source::git_entry(
                    &self.git,
                    folder,
                    change.old_mode,
                    &change.old_oid,
                    &change.path,
                )
                .await?
            } else if change.old_mode == 0 {
                Entry::Absent
            } else {
                // Git says the folder still holds the base version.
                user.clone()
            });
        }
        // One call for every agent path; the decisions only use it for the contested ones.
        let binary_attr: HashSet<String> = self
            .git
            .binary_merge_paths(folder, &all_paths)
            .await?
            .into_iter()
            .collect();

        let mut items = Vec::new();
        for (((change, base), agent), user) in changes.iter().zip(bases).zip(agents).zip(users) {
            if agent == base {
                continue;
            }
            let sides = Sides {
                base: &base,
                agent: &agent,
                user: &user,
                user_changed: user_set.contains(&change.path),
                binary_attribute: user_set.contains(&change.path)
                    && binary_attr.contains(&change.path),
            };
            let resolved = match plan::decide(&sides) {
                Decision::Unchanged => Resolved::Unchanged,
                Decision::Write(after) => Resolved::Write {
                    after,
                    combined: false,
                },
                Decision::Conflict(kind) => Resolved::Conflict {
                    conflict: conflict_for(&change.path, kind, &base, &user, &agent, None),
                    markers: None,
                    inputs: None,
                },
                Decision::Merge(job) => {
                    let labels = ["your folder", "base", marker_label];
                    let outcome =
                        merge::three_way(&self.git, folder, &job, labels, style, None).await?;
                    match plan::after_merge(&job, outcome) {
                        Merged::Combined(after) => Resolved::Write {
                            after,
                            combined: true,
                        },
                        Merged::Unchanged => Resolved::Unchanged,
                        Merged::Conflict { kind, markers } => Resolved::Conflict {
                            conflict: conflict_for(&change.path, kind, &base, &user, &agent, None),
                            markers: Some(markers),
                            inputs: preview_files::merge_inputs(&job),
                        },
                        Merged::Binary => Resolved::Conflict {
                            conflict: conflict_for(
                                &change.path,
                                ConflictKind::Binary,
                                &base,
                                &user,
                                &agent,
                                None,
                            ),
                            markers: None,
                            inputs: None,
                        },
                    }
                }
            };
            items.push(Item {
                path: change.path.clone(),
                base,
                user,
                agent,
                resolved,
            });
        }
        if items.is_empty() && changes.is_empty() {
            return Err(blocked(ApplyBlocker::NothingToApply));
        }
        self.folder_checks(folder, &mut items).await?;
        let user_renames = self
            .name_renames(folder, &target.base, &renames, &mut items)
            .await?;

        let dirty: Vec<String> = {
            let mut d: Vec<String> = user_set.iter().cloned().collect();
            d.sort();
            d
        };
        let agent_version = match &target.agent {
            Agent::Commit { tip } => AgentVersion::Commit(tip.clone()),
            Agent::Worktree { path } => AgentVersion::Worktree(path.clone()),
        };
        for item in &mut items {
            let Item {
                path,
                agent,
                resolved:
                    Resolved::Conflict {
                        conflict, markers, ..
                    },
                ..
            } = item
            else {
                continue;
            };
            if markers.is_some() {
                conflict.resolution = ConflictResolution::Markers;
            } else {
                conflict.resolution = ConflictResolution::KeepYours;
                if *agent != Entry::Absent {
                    conflict.agent_version = Some(agent_version.describe(path));
                }
            }
        }
        let token = token_of(
            target,
            style,
            folder_head.as_deref(),
            &changes,
            &items,
            &user_set,
        );
        let (files, unchanged) = preview_rows(&items, &renames);
        let conflicts: Vec<ApplyConflict> = items
            .iter()
            .filter_map(|i| match &i.resolved {
                Resolved::Conflict { conflict, .. } => Some(conflict.clone()),
                _ => None,
            })
            .collect();
        Ok(Analysis {
            preview: Preview {
                token,
                folder_branch,
                folder_head,
                included_uncommitted,
                files,
                unchanged,
                conflicts,
            },
            items,
            dirty,
            agent_version,
            extras: Extras {
                renames: renames.clone(),
                user_renames,
                binary_attr,
                style,
                marker_label: target.marker_label.clone(),
            },
            renames,
        })
    }

    /// Turns writes into conflicts where the folder cannot take them (spec 2.2, second table).
    async fn folder_checks(&self, folder: &Path, items: &mut [Item]) -> Result<(), ApplyError> {
        let targets: Vec<usize> = items
            .iter()
            .enumerate()
            .filter(|(_, i)| matches!(i.resolved, Resolved::Write { .. }))
            .map(|(n, _)| n)
            .collect();
        if targets.is_empty() {
            return Ok(());
        }
        let paths: Vec<String> = targets.iter().map(|&n| items[n].path.clone()).collect();
        let ignorecase = self.git.config_bool(folder, "core.ignorecase").await?;
        let deletes: Vec<String> = targets
            .iter()
            .filter(|&&n| matches!(&items[n].resolved, Resolved::Write { after, .. } if *after == Entry::Absent))
            .map(|&n| items[n].path.clone())
            .collect();
        let probes = {
            let root = folder.to_path_buf();
            let (probe_paths, deletes) = (paths.clone(), deletes);
            blocking(move || {
                let deletes: HashSet<&str> = deletes.iter().map(String::as_str).collect();
                probe_paths
                    .iter()
                    .map(|p| checks::probe(&root, p, &deletes, ignorecase))
                    .collect::<io::Result<Vec<_>>>()
            })
            .await?
        };
        // Git refuses a path that lies beyond a symbolic link; those are conflicts already.
        let queryable: Vec<String> = paths
            .iter()
            .zip(&probes)
            .filter(|(_, probe)| !probe.symlink_parent)
            .map(|(path, _)| path.clone())
            .collect();
        let ignored: HashSet<String> = self
            .git
            .ignored_paths(folder, &queryable)
            .await?
            .into_iter()
            .collect();
        let tracked: HashSet<String> = self
            .git
            .index_entries(folder, &queryable)
            .await?
            .into_iter()
            .map(|e| e.path)
            .collect();
        let sparse: HashSet<String> = self
            .git
            .skip_worktree_paths(folder, &queryable)
            .await?
            .into_iter()
            .collect();
        for (&n, probe) in targets.iter().zip(&probes) {
            let item = &mut items[n];
            let writing =
                matches!(&item.resolved, Resolved::Write { after, .. } if *after != Entry::Absent);
            let index = Index {
                ignored: ignored.contains(&item.path),
                tracked: tracked.contains(&item.path),
                sparse: sparse.contains(&item.path),
            };
            if let Some(kind) = checks::classify(probe, index, writing) {
                let mut conflict = conflict_for(
                    &item.path,
                    kind,
                    &item.base,
                    &item.user,
                    &item.agent,
                    Some(probe),
                );
                if kind == ConflictKind::CaseClash {
                    conflict.yours.to.clone_from(&probe.case_variant);
                }
                item.resolved = Resolved::Conflict {
                    conflict,
                    markers: None,
                    inputs: None,
                };
            }
        }
        Ok(())
    }

    /// Gives delete conflicts the name git pairs them with (`renamed_by_you`, `renamed_by_agent`).
    async fn name_renames(
        &self,
        folder: &Path,
        base: &str,
        agent_renames: &HashMap<String, String>,
        items: &mut [Item],
    ) -> Result<HashMap<String, (String, Entry)>, ApplyError> {
        let wants_user_names = items.iter().any(|i| {
            matches!(&i.resolved, Resolved::Conflict { conflict, .. } if conflict.kind == ConflictKind::DeletedByYou)
        });
        let user_renames = if wants_user_names {
            source::user_renames(&self.git, folder, base).await?
        } else {
            HashMap::new()
        };
        let mut named: Vec<(String, String)> = Vec::new();
        for item in items {
            let Resolved::Conflict { conflict, .. } = &mut item.resolved else {
                continue;
            };
            match conflict.kind {
                ConflictKind::DeletedByYou => {
                    if let Some(new) = user_renames.get(&conflict.path) {
                        named.push((conflict.path.clone(), new.clone()));
                        conflict.kind = ConflictKind::RenamedByYou;
                        conflict.yours = SideChange {
                            action: SideAction::Renamed,
                            to: Some(new.clone()),
                        };
                    }
                }
                ConflictKind::DeletedByAgent => {
                    if let Some(new) = agent_renames.get(&conflict.path) {
                        conflict.kind = ConflictKind::RenamedByAgent;
                        conflict.agent = SideChange {
                            action: SideAction::Renamed,
                            to: Some(new.clone()),
                        };
                    }
                }
                _ => {}
            }
        }
        // The user's file at the new name, read once, for the "Your change" view.
        let root = folder.to_path_buf();
        let read = blocking(move || {
            named
                .into_iter()
                .map(|(path, new)| {
                    let entry = source::read_disk(&root, &new)?;
                    Ok((path, (new, entry)))
                })
                .collect::<io::Result<HashMap<_, _>>>()
        })
        .await?;
        Ok(read)
    }
}

fn blocked(blocker: ApplyBlocker) -> ApplyError {
    ApplyError::Blocked(blocker)
}

/// What the agent did to a path.
fn agent_side(base: &Entry, agent: &Entry) -> SideChange {
    SideChange::of(match plan::change_of(base, agent) {
        ApplyChange::Added => SideAction::Added,
        ApplyChange::Deleted => SideAction::Deleted,
        _ => SideAction::Modified,
    })
}

/// What the user did to a path.
fn user_side(base: &Entry, user: &Entry) -> SideChange {
    SideChange::of(match (base, user) {
        (_, Entry::Absent) => SideAction::Deleted,
        (Entry::Absent, _) => SideAction::Added,
        _ => SideAction::Modified,
    })
}

fn conflict_for(
    path: &str,
    kind: ConflictKind,
    base: &Entry,
    user: &Entry,
    agent: &Entry,
    probe: Option<&checks::Probe>,
) -> ApplyConflict {
    let yours = match kind {
        ConflictKind::IgnoredFile => SideChange::of(SideAction::IgnoredFile),
        ConflictKind::FileDirectory => SideChange::of(
            if probe.is_some_and(|p| matches!(p.at, checks::At::Dir { .. })) {
                SideAction::Directory
            } else {
                SideAction::File
            },
        ),
        ConflictKind::SymlinkInPath => SideChange::of(SideAction::SymlinkDir),
        ConflictKind::CaseClash => SideChange::of(SideAction::CaseVariant),
        ConflictKind::OutsideSparse => SideChange::of(SideAction::Sparse),
        ConflictKind::Submodule => SideChange::of(SideAction::None),
        _ => user_side(base, user),
    };
    ApplyConflict {
        path: path.to_owned(),
        old_path: None,
        kind,
        yours,
        agent: agent_side(base, agent),
        resolution: ConflictResolution::KeepYours,
        agent_version: None,
    }
}

/// The entry to write for an item under `mode`, or `None` when the path is left as it is.
fn write_entry(item: &Item, mode: ApplyMode) -> Option<Entry> {
    match &item.resolved {
        Resolved::Write { after, .. } => Some(after.clone()),
        Resolved::Conflict {
            markers: Some(bytes),
            ..
        } if mode == ApplyMode::ConflictMarkers => Some(Entry::File {
            // The marker file keeps the folder's mode.
            exec: matches!(item.user, Entry::File { exec: true, .. }),
            bytes: bytes.clone(),
        }),
        _ => None,
    }
}

/// Directories on the way to `paths` that do not exist yet, shallowest first.
fn missing_directories(folder: &Path, paths: &[String]) -> Vec<String> {
    let mut missing = BTreeSet::new();
    for path in paths {
        let mut prefix = String::new();
        let parts: Vec<&str> = path.split('/').collect();
        for part in &parts[..parts.len().saturating_sub(1)] {
            if !prefix.is_empty() {
                prefix.push('/');
            }
            prefix.push_str(part);
            if !folder.join(&prefix).exists() {
                missing.insert(prefix.clone());
            }
        }
    }
    let mut dirs: Vec<String> = missing.into_iter().collect();
    dirs.sort_by_key(|d| d.matches('/').count());
    dirs
}

fn fingerprint(entry: &Entry) -> String {
    match entry {
        Entry::Absent => "absent".to_owned(),
        Entry::File { exec, bytes } => format!("file:{exec}:{}", snapshot::sha256_hex(bytes)),
        Entry::Symlink { target } => {
            format!("symlink:{}", snapshot::sha256_hex(target.as_bytes()))
        }
        Entry::Gitlink { oid } => format!("gitlink:{oid}"),
    }
}

/// The preview token (rule 6): a hash of everything the preview depends on. Edits to files the
/// agent did not touch do not change it.
fn token_of(
    target: &Target,
    style: ConflictStyle,
    folder_head: Option<&str>,
    changes: &[PathChange],
    items: &[Item],
    user_set: &HashSet<String>,
) -> String {
    let mut hasher = Sha256::new();
    let mut put = |text: &str| {
        hasher.update(u64::try_from(text.len()).unwrap_or(u64::MAX).to_le_bytes());
        hasher.update(text.as_bytes());
    };
    put(&target.base);
    // A changed `merge.conflictStyle` or label changes the markers, so it changes the preview.
    put(&format!("{style:?}"));
    put(&target.marker_label);
    match &target.agent {
        Agent::Commit { tip } => put(&format!("commit:{tip}")),
        Agent::Worktree { .. } => {
            put("worktree");
            let mut seen: Vec<(&str, String)> = items
                .iter()
                .map(|i| (i.path.as_str(), fingerprint(&i.agent)))
                .collect();
            seen.sort();
            for (path, print) in seen {
                put(path);
                put(&print);
            }
        }
    }
    put(folder_head.unwrap_or("unborn"));
    let mut contested: Vec<&str> = changes
        .iter()
        .map(|c| c.path.as_str())
        .filter(|p| user_set.contains(*p))
        .collect();
    contested.sort_unstable();
    for path in contested {
        put(path);
    }
    let mut states: Vec<(&str, String, String)> = items
        .iter()
        .map(|i| {
            let verdict = match &i.resolved {
                Resolved::Conflict { conflict, .. } => conflict.kind.as_str(),
                Resolved::Write { .. } => "write",
                Resolved::Unchanged => "unchanged",
            };
            (i.path.as_str(), fingerprint(&i.user), verdict.to_owned())
        })
        .collect();
    states.sort();
    for (path, user, verdict) in states {
        put(path);
        put(&user);
        put(&verdict);
    }
    snapshot_hex(hasher.finalize().as_slice())
}

fn snapshot_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::with_capacity(64), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

/// A row of the file lists before renames are folded.
struct Row {
    path: String,
    old_path: Option<String>,
    change: ApplyChange,
    combined: bool,
    outcome: FileOutcome,
    agent_version: Option<String>,
}

/// Replaces a deletion and an addition that git pairs as a rename with one `renamed` row.
fn fold_renames(rows: Vec<Row>, renames: &HashMap<String, String>) -> Vec<Row> {
    let deleted: HashSet<&str> = rows
        .iter()
        .filter(|r| r.change == ApplyChange::Deleted)
        .map(|r| r.path.as_str())
        .collect();
    let mut folded_away = HashSet::new();
    let mut mapping = HashMap::new();
    for (old, new) in renames {
        let new_is_added = rows
            .iter()
            .any(|r| r.path == *new && r.change == ApplyChange::Added);
        if deleted.contains(old.as_str()) && new_is_added {
            folded_away.insert(old.clone());
            mapping.insert(new.clone(), old.clone());
        }
    }
    rows.into_iter()
        .filter(|r| !folded_away.contains(&r.path))
        .map(|mut r| {
            if let Some(old) = mapping.get(&r.path) {
                r.old_path = Some(old.clone());
                r.change = ApplyChange::Renamed;
            }
            r
        })
        .collect()
}

fn preview_rows(
    items: &[Item],
    renames: &HashMap<String, String>,
) -> (Vec<PlannedFile>, Vec<String>) {
    let mut rows = Vec::new();
    let mut unchanged = Vec::new();
    for item in items {
        match &item.resolved {
            Resolved::Unchanged => unchanged.push(item.path.clone()),
            Resolved::Write { combined, .. } => rows.push(Row {
                path: item.path.clone(),
                old_path: None,
                change: plan::change_of(&item.base, &item.agent),
                combined: *combined,
                outcome: FileOutcome::Written,
                agent_version: None,
            }),
            Resolved::Conflict { .. } => {}
        }
    }
    let files = fold_renames(rows, renames)
        .into_iter()
        .map(|r| PlannedFile {
            path: r.path,
            old_path: r.old_path,
            change: r.change,
            combined: r.combined,
        })
        .collect();
    unchanged.sort();
    (files, unchanged)
}

/// The final file list of an apply under `mode`.
fn result_rows(
    items: &[Item],
    mode: ApplyMode,
    agent_version: &AgentVersion,
    renames: &HashMap<String, String>,
) -> Vec<AppliedFile> {
    let mut rows = Vec::new();
    for item in items {
        let change = plan::change_of(&item.base, &item.agent);
        let (outcome, combined, kept) = match &item.resolved {
            Resolved::Unchanged => (FileOutcome::Unchanged, false, false),
            Resolved::Write { combined, .. } => (
                if *combined {
                    FileOutcome::Combined
                } else {
                    FileOutcome::Written
                },
                *combined,
                false,
            ),
            Resolved::Conflict { markers, .. } => {
                if mode == ApplyMode::ConflictMarkers && markers.is_some() {
                    (FileOutcome::ConflictMarkers, false, true)
                } else {
                    (FileOutcome::KeptYours, false, true)
                }
            }
        };
        let version =
            (kept && item.agent != Entry::Absent).then(|| agent_version.describe(&item.path));
        rows.push(Row {
            path: item.path.clone(),
            old_path: None,
            change,
            combined,
            outcome,
            agent_version: version,
        });
    }
    fold_renames(rows, renames)
        .into_iter()
        .map(|r| AppliedFile {
            path: r.path,
            old_path: r.old_path,
            change: r.change,
            outcome: r.outcome,
            agent_version: r.agent_version,
        })
        .collect()
}
