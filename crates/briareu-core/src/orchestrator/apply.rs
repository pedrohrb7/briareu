//! Apply, undo, pending work and notices (spec "apply-to-my-folder", design 5).
//!
//! These methods work straight from the database and git, like the former merge status did, so
//! they work with or without a conductor and after the orchestration completed or was cancelled
//! (rules 17 and 21). The apply engine ([`crate::apply`]) knows nothing of the store: this module
//! computes what to apply, holds the repository lock for the whole preview, apply or undo,
//! inserts the `applies` row between the engine's `stage` and `write`, and patches it with the
//! result.
//!
//! # The repository lock
//!
//! [`Orchestrator::preview_apply`] waits for the repository's mutex, so a preview is a coherent
//! read. [`Orchestrator::apply`] and [`Orchestrator::undo_apply`] only try it: when anything else
//! writes in the repository (another apply or undo, any orchestration's merge into its
//! orchestration branch) the answer is [`Blocker::ApplyInProgress`] and nothing changed.
//!
//! # Where the records go
//!
//! An apply of a leader orchestration writes its entries in the leader row's log; an apply of one
//! manual worker writes them in that worker's log. A notice names the same row.
//!
//! # Pending work (rules 3, 16, 19)
//!
//! Computed from rows only: [`pending_subtasks`] for a leader orchestration and
//! [`pending_workers`] for a manual one.

use std::future::Future;
use std::path::PathBuf;

use serde::Serialize;

use super::diff::PreviewOrigin;
use super::dispatch::repo_present;
use super::leader::{LeaderError, entry};
use super::{FieldError, Inner, Orchestrator, OrchestratorError};
use crate::apply::{
    Agent, ApplyBlocker, ApplyConflict, ApplyError, ConflictResolution, Engine, Prepared, Preview,
    SnapshotSlot, StageOutcome, Target, WriteOutcome,
};
use crate::diff::FolderRef;
use crate::git::GitError;
use crate::id::{ApplyId, NoticeId, OrchestrationId, WorkerId};
use crate::log::{
    AppliedFile, AppliedSubtask, FileOutcome, NoticeBody, OrchestratorRecord, PlannedFile,
    RollbackReport, UndoReport,
};
use crate::state::{WorkerRole, WorkerState};
use crate::store::rows::{
    ApplyMode, ApplyPatch, ApplyRow, ApplySource, ApplyState, NoticeKind, NoticePatch, NoticeRow,
    OrchestrationMode, OrchestrationRow, TaskRow, WorkerRow,
};
use crate::store::writer::WriteMsg;
use crate::store::writer::apply::{ChangeSet, NewEntry, RowChange};
use crate::store::{read, unix_millis};

/// Why an apply or undo cannot start (spec 2.9): the engine's blockers plus the ones that come
/// from the orchestrator's own rows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, thiserror::Error)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum Blocker {
    #[error("the repository is no longer available")]
    RepoMissing,
    #[error("the repository path is not a git repository")]
    NotARepository,
    #[error("the repository is bare and has no working tree")]
    BareRepository,
    #[error("a {operation} is in progress in the folder")]
    OperationInProgress { operation: String },
    #[error("there is nothing to apply")]
    NothingToApply,
    #[error("another apply or undo is running in this repository")]
    ApplyInProgress,
    #[error("this result cannot be applied: {reason}")]
    NotApplicable { reason: String },
    #[error("the accepted work is no longer available")]
    ResultUnavailable,
    #[error("the work has a path that cannot be applied safely: {path}")]
    UnsafePath { path: String },
    #[error("only the latest apply can be undone")]
    NotLastApply,
    #[error("the apply was already undone")]
    AlreadyUndone,
}

impl From<ApplyBlocker> for Blocker {
    fn from(blocker: ApplyBlocker) -> Self {
        match blocker {
            ApplyBlocker::RepoMissing => Self::RepoMissing,
            ApplyBlocker::NotARepository => Self::NotARepository,
            ApplyBlocker::BareRepository => Self::BareRepository,
            ApplyBlocker::OperationInProgress { operation } => {
                Self::OperationInProgress { operation }
            }
            ApplyBlocker::NothingToApply => Self::NothingToApply,
            ApplyBlocker::UnsafePath { path } => Self::UnsafePath { path },
            ApplyBlocker::ResultUnavailable => Self::ResultUnavailable,
        }
    }
}

/// What an apply would do now, with what the orchestrator adds to the engine's preview.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ApplyPreviewData {
    pub(crate) preview: Preview,
    pub(crate) source: ApplySource,
    /// The user's folder.
    pub(crate) folder: String,
    /// The branch the orchestration started on (`None` for a detached `HEAD`).
    pub(crate) start_branch: Option<String>,
    /// The folder is on another branch than the one the orchestration started on.
    pub(crate) branch_differs: bool,
    /// What would be applied: the pending subtasks, or the manual worker's task.
    pub(crate) subtasks: Vec<AppliedSubtask>,
    /// When the preview was computed (Unix milliseconds); the diffs of the preview show the
    /// folder as of then (rule 41).
    pub(crate) as_of: u64,
}

/// The counts the user confirmed before conflict markers are written (rules 52 to 56): the files
/// that would get markers and the files that keep the user's version. They must equal the
/// groups of the preview being applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MarkersConfirmation {
    pub(crate) with_markers: u32,
    pub(crate) keep_yours: u32,
}

impl MarkersConfirmation {
    /// The two groups of a preview's conflicts.
    pub(crate) fn of(conflicts: &[ApplyConflict]) -> Self {
        let with_markers = conflicts
            .iter()
            .filter(|conflict| conflict.resolution == ConflictResolution::Markers)
            .count();
        Self {
            with_markers: u32::try_from(with_markers).unwrap_or(u32::MAX),
            keep_yours: u32::try_from(conflicts.len() - with_markers).unwrap_or(u32::MAX),
        }
    }
}

/// How an apply call ended. The row is re-read after the writer acknowledged.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ApplyResult {
    /// The work is in the folder.
    Applied(ApplyRow),
    /// The write failed and was rolled back: the folder is as it was (`rollback` says why).
    RolledBack(ApplyRow),
    /// The token is stale: nothing was written; confirm this preview instead.
    Changed(Box<ApplyPreviewData>),
    /// There are conflicts and the mode is `clean`: nothing was written.
    Conflicts(Box<ApplyPreviewData>),
}

// ---------------------------------------------------------------------------------------------
// Pending work and the rows an apply is computed from
// ---------------------------------------------------------------------------------------------

/// The subtasks of a leader orchestration whose accepted work no apply in state `applied`
/// carries yet (rule 3, 16): a subtask is pending when it has an accept commit and the pair
/// `(task, accept_commit)` is in no applied apply. A rerun accepted after an apply has a new
/// accept commit, so it is pending again; an undone apply no longer counts. Subtasks removed by
/// a replan are not pending. In plan order.
pub(crate) fn pending_subtasks(tasks: &[TaskRow], applies: &[ApplyRow]) -> Vec<AppliedSubtask> {
    let mut pending: Vec<&TaskRow> = tasks
        .iter()
        .filter(|task| task.removed_in_version.is_none() && task.accept_commit.is_some())
        .filter(|task| {
            !applies
                .iter()
                .filter(|apply| apply.state == ApplyState::Applied)
                .flat_map(|apply| &apply.subtasks)
                .any(|done| done.task_id == task.id && done.accept_commit == task.accept_commit)
        })
        .collect();
    pending.sort_by_key(|task| task.position);
    pending
        .into_iter()
        .map(|task| subtask_of(task, task.accept_commit.clone()))
        .collect()
}

/// The succeeded workers of a manual orchestration no applied apply carries (rule 19: at most
/// once, unless undone).
pub(crate) fn pending_workers<'a>(
    workers: &'a [WorkerRow],
    applies: &[ApplyRow],
) -> Vec<&'a WorkerRow> {
    workers
        .iter()
        .filter(|worker| {
            worker.role == WorkerRole::Worker
                && worker.task_id.is_some()
                && worker.state == WorkerState::Succeeded
        })
        .filter(|worker| !applied_worker(applies, worker.id))
        .collect()
}

fn applied_worker(applies: &[ApplyRow], worker: WorkerId) -> bool {
    applies
        .iter()
        .any(|apply| apply.state == ApplyState::Applied && apply.worker_id == Some(worker))
}

fn subtask_of(task: &TaskRow, accept_commit: Option<String>) -> AppliedSubtask {
    AppliedSubtask {
        task_id: task.id,
        reference: task.reference.clone(),
        title: task.title.clone(),
        accept_commit,
    }
}

/// An apply or undo of the orchestration is running (or was cut short by a crash and waits for
/// recovery).
fn in_flight(applies: &[ApplyRow]) -> bool {
    applies
        .iter()
        .any(|apply| matches!(apply.state, ApplyState::Applying | ApplyState::Undoing))
}

/// The newest apply that is in state `applied`: where the folder stands now.
pub(crate) fn latest_applied(applies: &[ApplyRow]) -> Option<&ApplyRow> {
    applies
        .iter()
        .filter(|apply| apply.state == ApplyState::Applied)
        .max_by_key(|apply| apply.seq)
}

/// Whether `apply` may be undone: it is `applied` and no later apply reached the folder (rules
/// 12 and 14). A later apply that was undone counts: the snapshot of this one went away when that
/// apply succeeded.
pub(crate) fn undo_blocker(applies: &[ApplyRow], apply: &ApplyRow) -> Option<Blocker> {
    match apply.state {
        ApplyState::Undone => return Some(Blocker::AlreadyUndone),
        ApplyState::Applying | ApplyState::Undoing => return Some(Blocker::ApplyInProgress),
        ApplyState::RolledBack => return Some(Blocker::NotLastApply),
        ApplyState::Applied => {}
    }
    let later = applies.iter().any(|other| {
        other.seq > apply.seq && matches!(other.state, ApplyState::Applied | ApplyState::Undone)
    });
    later.then_some(Blocker::NotLastApply)
}

/// The rows an operation works from.
struct Loaded {
    row: OrchestrationRow,
    tasks: Vec<TaskRow>,
    workers: Vec<WorkerRow>,
    applies: Vec<ApplyRow>,
}

impl Loaded {
    /// The row whose log holds the orchestration-level records of a leader orchestration.
    fn leader_id(&self) -> Result<WorkerId, OrchestratorError> {
        self.workers
            .iter()
            .find(|worker| worker.role == WorkerRole::Leader)
            .map(|worker| worker.id)
            .ok_or_else(|| LeaderError::NotLeaderOrchestration(self.row.id).into())
    }

    /// The row whose log holds the records of `apply`.
    fn entry_worker(&self, apply: &ApplyRow) -> Result<WorkerId, OrchestratorError> {
        match apply.worker_id {
            Some(worker) => Ok(worker),
            None => self.leader_id(),
        }
    }
}

async fn load(inner: &Inner, id: OrchestrationId) -> Result<Loaded, OrchestratorError> {
    let loaded = inner
        .read(move |conn| {
            let Some(row) = read::orchestration(conn, id)? else {
                return Ok(None);
            };
            Ok(Some(Loaded {
                row,
                tasks: read::tasks(conn, id)?,
                workers: read::workers_of(conn, id)?,
                applies: read::applies(conn, id)?,
            }))
        })
        .await?;
    loaded.ok_or_else(|| LeaderError::NotFound(id).into())
}

/// What one apply call works on.
struct Plan {
    source: ApplySource,
    worker_id: Option<WorkerId>,
    target: Target,
    subtasks: Vec<AppliedSubtask>,
    to_commit: Option<String>,
    /// The row whose log gets the records.
    entry_worker: WorkerId,
    /// The folder the agents' side lives in, for the diffs' "Open folder" (rule 38).
    new_folder: Option<(FolderRef, PathBuf)>,
}

/// Bounds a git call by `timing.git_timeout`.
pub(super) async fn bounded<T>(
    inner: &Inner,
    call: impl Future<Output = Result<T, GitError>>,
) -> Result<T, OrchestratorError> {
    let limit = inner.config.timing.git_timeout;
    tokio::time::timeout(limit, call)
        .await
        .map_err(|_| OrchestratorError::GitTimeout(limit))?
        .map_err(OrchestratorError::from)
}

/// Bounds an engine call that is git work plus reads by `timing.git_timeout`.
async fn bounded_engine<T>(
    inner: &Inner,
    call: impl Future<Output = Result<T, ApplyError>>,
) -> Result<T, OrchestratorError> {
    let limit = inner.config.timing.git_timeout;
    tokio::time::timeout(limit, call)
        .await
        .map_err(|_| OrchestratorError::GitTimeout(limit))?
        .map_err(engine_error)
}

fn engine_error(error: ApplyError) -> OrchestratorError {
    match error {
        ApplyError::Blocked(blocker) => OrchestratorError::ApplyBlocked(blocker.into()),
        ApplyError::Git(error) => OrchestratorError::Git(error),
        other => OrchestratorError::Apply(other.to_string()),
    }
}

fn blocked(blocker: Blocker) -> OrchestratorError {
    OrchestratorError::ApplyBlocked(blocker)
}

fn invalid(field: &str, message: &str) -> OrchestratorError {
    OrchestratorError::InvalidInput(vec![FieldError {
        field: field.to_owned(),
        message: message.to_owned(),
    }])
}

/// What to apply for `worker_id` (manual) or the pending subtasks (leader), refusing with the
/// blockers of spec 2.9 that come from rows and git.
async fn resolve(
    inner: &Inner,
    loaded: &Loaded,
    worker_id: Option<WorkerId>,
) -> Result<Plan, OrchestratorError> {
    if in_flight(&loaded.applies) {
        return Err(blocked(Blocker::ApplyInProgress));
    }
    let row = &loaded.row;
    let repo = PathBuf::from(&row.repo_path);
    if !repo_present(&repo).await {
        return Err(blocked(Blocker::RepoMissing));
    }
    let folder = repo.clone();
    match row.mode {
        OrchestrationMode::Leader => {
            if worker_id.is_some() {
                return Err(invalid(
                    "worker_id",
                    "is not used in a leader orchestration",
                ));
            }
            let subtasks = pending_subtasks(&loaded.tasks, &loaded.applies);
            if subtasks.is_empty() {
                return Err(blocked(Blocker::NothingToApply));
            }
            let (Some(branch), Some(tip)) = (
                row.orchestration_branch.as_deref(),
                row.orchestration_tip.clone(),
            ) else {
                return Err(blocked(Blocker::ResultUnavailable));
            };
            if bounded(inner, inner.git.branch_tip(&repo, branch))
                .await?
                .is_none()
            {
                return Err(blocked(Blocker::ResultUnavailable));
            }
            let base = latest_applied(&loaded.applies)
                .and_then(|apply| apply.to_commit.clone())
                .unwrap_or_else(|| row.base_commit.clone());
            Ok(Plan {
                source: ApplySource::Orchestration,
                worker_id: None,
                target: Target {
                    folder,
                    base,
                    agent: Agent::Commit { tip: tip.clone() },
                    marker_label: format!("Briareu {}", row.id.short()),
                },
                subtasks,
                to_commit: Some(tip),
                entry_worker: loaded.leader_id()?,
                new_folder: row
                    .orchestration_worktree
                    .as_ref()
                    .map(|path| (FolderRef::Orchestration, PathBuf::from(path))),
            })
        }
        OrchestrationMode::Manual => {
            let Some(worker_id) = worker_id else {
                return Err(invalid(
                    "worker_id",
                    "is required in a manual orchestration",
                ));
            };
            let worker = loaded
                .workers
                .iter()
                .find(|worker| worker.id == worker_id && worker.role == WorkerRole::Worker)
                .ok_or(OrchestratorError::WorkerNotFound(worker_id))?;
            if worker.state != WorkerState::Succeeded {
                return Err(blocked(Blocker::NotApplicable {
                    reason: format!("the worker is {}, not succeeded", worker.state.as_str()),
                }));
            }
            if applied_worker(&loaded.applies, worker.id) {
                return Err(blocked(Blocker::NotApplicable {
                    reason: "its result is already applied".to_owned(),
                }));
            }
            let branch_tip = bounded(inner, inner.git.branch_tip(&repo, &worker.branch)).await?;
            let worktree = PathBuf::from(&worker.worktree_path);
            let agent = if tokio::fs::try_exists(&worktree).await.unwrap_or(false) {
                Agent::Worktree { path: worktree }
            } else if let Some(tip) = &branch_tip {
                Agent::Commit { tip: tip.clone() }
            } else {
                return Err(blocked(Blocker::ResultUnavailable));
            };
            let task = loaded
                .tasks
                .iter()
                .find(|task| Some(task.id) == worker.task_id)
                .ok_or(OrchestratorError::WorkerNotFound(worker_id))?;
            Ok(Plan {
                source: ApplySource::Worker,
                worker_id: Some(worker.id),
                target: Target {
                    folder,
                    base: worker
                        .base_commit
                        .clone()
                        .unwrap_or_else(|| row.base_commit.clone()),
                    agent,
                    marker_label: format!("Briareu {} {}", row.id.short(), task.slug),
                },
                subtasks: vec![subtask_of(task, None)],
                to_commit: branch_tip,
                entry_worker: worker.id,
                new_folder: Some((
                    FolderRef::Worker {
                        worker_id: worker.id,
                    },
                    PathBuf::from(&worker.worktree_path),
                )),
            })
        }
    }
}

fn preview_data(loaded: &Loaded, plan: &Plan, preview: Preview, as_of: u64) -> ApplyPreviewData {
    let start_branch = loaded.row.base_ref.clone();
    ApplyPreviewData {
        branch_differs: start_branch != preview.folder_branch,
        start_branch,
        source: plan.source,
        folder: loaded.row.repo_path.clone(),
        subtasks: plan.subtasks.clone(),
        preview,
        as_of,
    }
}

impl Inner {
    /// Keeps the versions of `prepared` for its diffs and returns the preview with the time it
    /// was computed.
    fn remember_preview(
        &self,
        loaded: &Loaded,
        plan: &Plan,
        prepared: Prepared,
    ) -> ApplyPreviewData {
        let origin = PreviewOrigin {
            folder: PathBuf::from(&loaded.row.repo_path),
            new_folder: plan.new_folder.clone(),
        };
        let (preview, as_of) = self.remember(loaded.row.id, plan.worker_id, prepared, origin);
        preview_data(loaded, plan, preview, as_of)
    }
}

fn planned(files: &[AppliedFile]) -> Vec<PlannedFile> {
    files
        .iter()
        .map(|file| PlannedFile {
            path: file.path.clone(),
            old_path: file.old_path.clone(),
            change: file.change,
            combined: file.outcome == FileOutcome::Combined,
        })
        .collect()
}

fn count(files: &[AppliedFile], outcome: FileOutcome) -> u32 {
    u32::try_from(files.iter().filter(|file| file.outcome == outcome).count()).unwrap_or(u32::MAX)
}

/// Deletes the copies of a snapshot and keeps its manifest. Failures are logged: the row says
/// pruned and a leftover copy is only disk space.
pub(super) async fn prune_snapshot(dir: &str) {
    if let Err(error) = Engine::prune(std::path::Path::new(dir)).await {
        tracing::warn!(%error, dir, "could not prune a snapshot");
    }
}

impl Inner {
    /// Writes a change set, acknowledged after it was committed.
    pub(super) async fn write_changes(
        &self,
        id: OrchestrationId,
        entries: Vec<NewEntry>,
        changes: Vec<RowChange>,
    ) -> Result<(), OrchestratorError> {
        let (ack, answer) = tokio::sync::oneshot::channel();
        self.send(WriteMsg::Apply(ChangeSet {
            orchestration_id: id,
            entries,
            changes,
            ack: Some(ack),
        }))
        .await?;
        answer.await.map_err(|_| OrchestratorError::ShutDown)??;
        Ok(())
    }

    async fn apply_row(&self, id: ApplyId) -> Result<ApplyRow, OrchestratorError> {
        self.read(move |conn| read::apply(conn, id))
            .await?
            .ok_or(OrchestratorError::ApplyNotFound(id))
    }
}

// ---------------------------------------------------------------------------------------------
// The user-facing methods
// ---------------------------------------------------------------------------------------------

impl Orchestrator {
    /// What an apply would do now (rule 6): the engine's preview and token. `worker_id` is
    /// required in a manual orchestration and refused in a leader one. Writes nothing.
    pub(crate) async fn preview_apply(
        &self,
        id: OrchestrationId,
        worker_id: Option<WorkerId>,
    ) -> Result<ApplyPreviewData, OrchestratorError> {
        let inner = &self.inner;
        inner.ensure_running()?;
        let first = load(inner, id).await?;
        let lock = inner
            .registry()
            .pinned_repo_lock(&PathBuf::from(&first.row.repo_path));
        let _guard = lock.lock().await;
        let loaded = load(inner, id).await?;
        let plan = resolve(inner, &loaded, worker_id).await?;
        let engine = Engine::new(inner.git.clone());
        let prepared = bounded_engine(inner, engine.prepare(&plan.target)).await?;
        Ok(inner.remember_preview(&loaded, &plan, prepared))
    }

    /// Applies the pending work to the user's folder (rules 3 to 10). `token` is the one the
    /// preview gave: when the folder or the work changed since, nothing is written and the new
    /// preview comes back. Conflict markers are written only with the counts of the preview
    /// being applied (rules 52 to 56, spec 16.6):
    ///
    /// | recomputed preview | `conflict_markers` | outcome |
    /// |---|---|---|
    /// | token differs | any | `Changed`; nothing written |
    /// | same token, conflicts | `None` | `Conflicts`; nothing written |
    /// | same token, conflicts | equal counts | written in mode `conflict_markers` |
    /// | same token, conflicts | other counts | `invalid_input`; nothing written |
    /// | same token, no conflicts | any | written in mode `clean` |
    pub(crate) async fn apply_with_confirmation(
        &self,
        id: OrchestrationId,
        worker_id: Option<WorkerId>,
        token: &str,
        conflict_markers: Option<MarkersConfirmation>,
    ) -> Result<ApplyResult, OrchestratorError> {
        // The time the core received the call: the row's `created_at` and, with a confirmation
        // that was needed, the time the confirmation is recorded at (rule 56).
        let received_at = unix_millis();
        let inner = &self.inner;
        inner.ensure_running()?;
        let first = load(inner, id).await?;
        let lock = inner
            .registry()
            .pinned_repo_lock(&PathBuf::from(&first.row.repo_path));
        let Ok(_guard) = lock.try_lock() else {
            return Err(blocked(Blocker::ApplyInProgress));
        };
        // Read again under the lock: another apply may have finished meanwhile.
        let loaded = load(inner, id).await?;
        let plan = resolve(inner, &loaded, worker_id).await?;

        let apply_id = ApplyId::new();
        let dir = inner
            .config
            .data_dir
            .join("applies")
            .join(apply_id.to_string());
        let slot = SnapshotSlot {
            apply_id: apply_id.to_string(),
            dir: dir.clone(),
        };
        let engine = Engine::new(inner.git.clone());
        // Staging in `clean` mode writes nothing when there are conflicts, so it also tells
        // what the confirmation has to match.
        let mut mode = ApplyMode::Clean;
        let staged = match bounded_engine(inner, engine.stage(&plan.target, token, mode, &slot))
            .await
        {
            Ok(StageOutcome::Ready(staged)) => staged,
            Ok(StageOutcome::Changed(prepared)) => {
                return Ok(ApplyResult::Changed(Box::new(
                    inner.remember_preview(&loaded, &plan, prepared),
                )));
            }
            Ok(StageOutcome::Conflicts(prepared)) => {
                let Some(counts) = conflict_markers else {
                    return Ok(ApplyResult::Conflicts(Box::new(
                        inner.remember_preview(&loaded, &plan, prepared),
                    )));
                };
                if counts != MarkersConfirmation::of(&prepared.preview.conflicts) {
                    return Err(invalid(
                        "conflict_markers",
                        "the confirmation does not match the preview",
                    ));
                }
                mode = ApplyMode::ConflictMarkers;
                match bounded_engine(inner, engine.stage(&plan.target, token, mode, &slot)).await {
                    Ok(StageOutcome::Ready(staged)) => staged,
                    Ok(StageOutcome::Changed(prepared) | StageOutcome::Conflicts(prepared)) => {
                        return Ok(ApplyResult::Changed(Box::new(
                            inner.remember_preview(&loaded, &plan, prepared),
                        )));
                    }
                    Err(error) => {
                        let _ = tokio::fs::remove_dir_all(&dir).await;
                        return Err(error);
                    }
                }
            }
            Err(error) => {
                // A snapshot cut short by a timeout holds nothing the user needs.
                let _ = tokio::fs::remove_dir_all(&dir).await;
                return Err(error);
            }
        };
        let conflicts_confirmed_at = (mode == ApplyMode::ConflictMarkers).then_some(received_at);

        let seq = loaded
            .applies
            .iter()
            .map(|apply| apply.seq)
            .max()
            .unwrap_or(0)
            + 1;
        let files = staged.files().to_vec();
        let (folder_head, folder_branch) = (staged.folder_head(), staged.folder_branch());
        let row = ApplyRow {
            id: apply_id,
            orchestration_id: id,
            seq,
            source: plan.source,
            worker_id: plan.worker_id,
            folder: loaded.row.repo_path.clone(),
            folder_head,
            folder_branch: folder_branch.clone(),
            from_commit: plan.target.base.clone(),
            to_commit: plan.to_commit.clone(),
            included_uncommitted: staged.included_uncommitted(),
            mode,
            state: ApplyState::Applying,
            subtasks: plan.subtasks.clone(),
            files: files.clone(),
            rollback: None,
            undo_report: None,
            snapshot_dir: dir.display().to_string(),
            snapshot_pruned: false,
            created_at: received_at,
            applied_at: None,
            undone_at: None,
            last_event_id: 0,
        };
        let prepared = entry(
            plan.entry_worker,
            OrchestratorRecord::ApplyPrepared {
                apply_id,
                seq,
                source: plan.source,
                mode,
                files: planned(&files),
                conflicts_confirmed_at,
            },
        );
        if let Err(error) = inner
            .write_changes(id, vec![prepared], vec![RowChange::InsertApply(row)])
            .await
        {
            let _ = tokio::fs::remove_dir_all(&dir).await;
            return Err(error);
        }

        // The file writes are local I/O and are not bounded.
        let written = engine.write(staged).await.map_err(engine_error)?;
        // The folder changed (or was restored): the preview no longer describes it.
        inner.forget_preview(id, plan.worker_id);
        match written {
            WriteOutcome::Applied { files } => {
                self.finish_applied(&loaded, &plan, seq, apply_id, folder_branch, files)
                    .await?;
                Ok(ApplyResult::Applied(inner.apply_row(apply_id).await?))
            }
            WriteOutcome::RolledBack(report) => {
                let entries = vec![entry(
                    plan.entry_worker,
                    OrchestratorRecord::ApplyRolledBack {
                        apply_id,
                        reason: report.reason,
                        message: report.message.clone(),
                        left: report.left.clone(),
                    },
                )];
                let change = RowChange::PatchApply(
                    apply_id,
                    ApplyPatch {
                        state: Some(ApplyState::RolledBack),
                        snapshot_pruned: report.left.is_empty().then_some(true),
                        rollback: Some(report),
                        ..ApplyPatch::default()
                    },
                );
                inner.write_changes(id, entries, vec![change]).await?;
                Ok(ApplyResult::RolledBack(inner.apply_row(apply_id).await?))
            }
        }
    }

    /// Marks the apply `applied` with the result, queues the conflict-markers notice and drops
    /// the previous apply's snapshot (spec 2.6 step 3, 2.5 retention).
    async fn finish_applied(
        &self,
        loaded: &Loaded,
        plan: &Plan,
        seq: u32,
        apply_id: ApplyId,
        folder_branch: Option<String>,
        files: Vec<AppliedFile>,
    ) -> Result<(), OrchestratorError> {
        let inner = &self.inner;
        let now = unix_millis();
        let previous = latest_applied(&loaded.applies)
            .filter(|previous| !previous.snapshot_pruned)
            .map(|previous| (previous.id, previous.snapshot_dir.clone()));
        let with_markers = count(&files, FileOutcome::ConflictMarkers);
        let record = OrchestratorRecord::Applied {
            apply_id,
            seq,
            folder_branch,
            to_commit: plan.to_commit.clone(),
            changed: with_markers
                + count(&files, FileOutcome::Written)
                + count(&files, FileOutcome::Combined),
            combined: count(&files, FileOutcome::Combined),
            with_markers,
            kept_yours: count(&files, FileOutcome::KeptYours),
            subtask_refs: plan
                .subtasks
                .iter()
                .filter_map(|subtask| subtask.reference.clone())
                .collect(),
        };
        let mut changes = Vec::new();
        if with_markers > 0 {
            changes.push(RowChange::InsertNotice(NoticeRow {
                id: NoticeId::new(),
                orchestration_id: loaded.row.id,
                worker_id: plan.entry_worker,
                kind: NoticeKind::ConflictMarkers,
                apply_id: Some(apply_id),
                body: NoticeBody {
                    files: files
                        .iter()
                        .filter(|file| file.outcome == FileOutcome::ConflictMarkers)
                        .map(|file| file.path.clone())
                        .collect(),
                    ..NoticeBody::default()
                },
                created_at: now,
                dismissed_at: None,
                last_event_id: 0,
            }));
        }
        if let Some((previous, _)) = &previous {
            changes.push(RowChange::PatchApply(
                *previous,
                ApplyPatch {
                    snapshot_pruned: Some(true),
                    ..ApplyPatch::default()
                },
            ));
        }
        changes.push(RowChange::PatchApply(
            apply_id,
            ApplyPatch {
                state: Some(ApplyState::Applied),
                files: Some(files),
                applied_at: Some(now),
                ..ApplyPatch::default()
            },
        ));
        inner
            .write_changes(
                loaded.row.id,
                vec![entry(plan.entry_worker, record)],
                changes,
            )
            .await?;
        if let Some((_, dir)) = previous {
            prune_snapshot(&dir).await;
        }
        Ok(())
    }

    /// Undoes the latest apply of an orchestration (rules 12 to 14): every path that still holds
    /// what the apply wrote goes back, the others are left and listed.
    pub(crate) async fn undo_apply(
        &self,
        id: OrchestrationId,
        apply_id: ApplyId,
    ) -> Result<ApplyRow, OrchestratorError> {
        let inner = &self.inner;
        inner.ensure_running()?;
        let first = load(inner, id).await?;
        if !first.applies.iter().any(|apply| apply.id == apply_id) {
            return Err(OrchestratorError::ApplyNotFound(apply_id));
        }
        let repo = PathBuf::from(&first.row.repo_path);
        let lock = inner.registry().pinned_repo_lock(&repo);
        let Ok(_guard) = lock.try_lock() else {
            return Err(blocked(Blocker::ApplyInProgress));
        };
        let loaded = load(inner, id).await?;
        let apply = loaded
            .applies
            .iter()
            .find(|apply| apply.id == apply_id)
            .ok_or(OrchestratorError::ApplyNotFound(apply_id))?;
        if let Some(blocker) = undo_blocker(&loaded.applies, apply) {
            return Err(blocked(blocker));
        }
        if in_flight(&loaded.applies) {
            return Err(blocked(Blocker::ApplyInProgress));
        }
        if !repo_present(&repo).await {
            return Err(blocked(Blocker::RepoMissing));
        }
        let worker = loaded.entry_worker(apply)?;
        let started = entry(worker, OrchestratorRecord::UndoStarted { apply_id });
        let change = RowChange::PatchApply(
            apply_id,
            ApplyPatch {
                state: Some(ApplyState::Undoing),
                ..ApplyPatch::default()
            },
        );
        inner.write_changes(id, vec![started], vec![change]).await?;

        // A failure here leaves the row `undoing`: undo is idempotent and the next start
        // finishes it (recovery).
        let engine = Engine::new(inner.git.clone());
        let report = engine
            .undo(&PathBuf::from(&apply.snapshot_dir))
            .await
            .map_err(engine_error)?;
        finish_undo(inner, id, worker, apply_id, &apply.snapshot_dir, report).await?;
        inner.apply_row(apply_id).await
    }

    /// Dismisses a notice (it stays on record, no longer in Needs you). Dismissing a dismissed
    /// notice changes nothing.
    pub(crate) async fn dismiss_notice(
        &self,
        id: OrchestrationId,
        notice_id: NoticeId,
    ) -> Result<NoticeRow, OrchestratorError> {
        let inner = &self.inner;
        inner.ensure_running()?;
        let notice = inner
            .read(move |conn| read::notice(conn, notice_id))
            .await?
            .filter(|notice| notice.orchestration_id == id)
            .ok_or(OrchestratorError::NoticeNotFound(notice_id))?;
        if notice.dismissed_at.is_some() {
            return Ok(notice);
        }
        let dismissed = entry(
            notice.worker_id,
            OrchestratorRecord::NoticeDismissed { notice_id },
        );
        let change = RowChange::PatchNotice(
            notice_id,
            NoticePatch {
                dismissed_at: Some(unix_millis()),
            },
        );
        inner
            .write_changes(id, vec![dismissed], vec![change])
            .await?;
        inner
            .read(move |conn| read::notice(conn, notice_id))
            .await?
            .ok_or(OrchestratorError::NoticeNotFound(notice_id))
    }
}

/// Marks an undo done: the row `undone` with the report, one `undone` entry, then the snapshot's
/// copies go.
pub(super) async fn finish_undo(
    inner: &Inner,
    id: OrchestrationId,
    worker: WorkerId,
    apply_id: ApplyId,
    snapshot_dir: &str,
    report: UndoReport,
) -> Result<(), OrchestratorError> {
    let done = entry(
        worker,
        OrchestratorRecord::Undone {
            apply_id,
            restored: report.restored.clone(),
            left: report.left.clone(),
        },
    );
    let change = RowChange::PatchApply(
        apply_id,
        ApplyPatch {
            state: Some(ApplyState::Undone),
            undo_report: Some(report),
            snapshot_pruned: Some(true),
            undone_at: Some(unix_millis()),
            ..ApplyPatch::default()
        },
    );
    inner.write_changes(id, vec![done], vec![change]).await?;
    prune_snapshot(snapshot_dir).await;
    Ok(())
}

/// Marks an interrupted apply rolled back.
pub(super) async fn finish_rollback(
    inner: &Inner,
    id: OrchestrationId,
    worker: WorkerId,
    apply_id: ApplyId,
    report: RollbackReport,
) -> Result<(), OrchestratorError> {
    let rolled_back = entry(
        worker,
        OrchestratorRecord::ApplyRolledBack {
            apply_id,
            reason: report.reason,
            message: report.message.clone(),
            left: report.left.clone(),
        },
    );
    let change = RowChange::PatchApply(
        apply_id,
        ApplyPatch {
            state: Some(ApplyState::RolledBack),
            snapshot_pruned: report.left.is_empty().then_some(true),
            rollback: Some(report),
            ..ApplyPatch::default()
        },
    );
    inner
        .write_changes(id, vec![rolled_back], vec![change])
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::id::TaskId;
    use crate::store::rows::ApplyMode;

    fn task(position: u32, accept_commit: Option<&str>) -> TaskRow {
        TaskRow {
            id: TaskId::new(),
            orchestration_id: OrchestrationId::new(),
            reference: Some(format!("s{}", position + 1)),
            position,
            title: format!("task {position}"),
            slug: format!("task-{position}"),
            brief: String::new(),
            provider: "claude_code".into(),
            model: None,
            depends_on: Vec::new(),
            added_in_version: Some(1),
            changed_in_version: None,
            removed_in_version: None,
            accepted_worker_id: None,
            accepted_at: accept_commit.map(|_| 1),
            accept_commit: accept_commit.map(str::to_owned),
            conflict: None,
            last_event_id: 0,
        }
    }

    fn apply_row(seq: u32, state: ApplyState, tasks: &[&TaskRow]) -> ApplyRow {
        ApplyRow {
            id: ApplyId::new(),
            orchestration_id: OrchestrationId::new(),
            seq,
            source: ApplySource::Orchestration,
            worker_id: None,
            folder: "/repo".into(),
            folder_head: None,
            folder_branch: None,
            from_commit: "base".into(),
            to_commit: Some(format!("tip{seq}")),
            included_uncommitted: false,
            mode: ApplyMode::Clean,
            state,
            subtasks: tasks
                .iter()
                .map(|task| subtask_of(task, task.accept_commit.clone()))
                .collect(),
            files: Vec::new(),
            rollback: None,
            undo_report: None,
            snapshot_dir: "/data/applies/x".into(),
            snapshot_pruned: false,
            created_at: 1,
            applied_at: None,
            undone_at: None,
            last_event_id: 0,
        }
    }

    fn refs(pending: &[AppliedSubtask]) -> Vec<&str> {
        pending
            .iter()
            .filter_map(|subtask| subtask.reference.as_deref())
            .collect()
    }

    #[test]
    fn accepted_subtasks_with_a_commit_are_pending_in_plan_order() {
        let (late, early, open, empty) = (
            task(2, Some("c3")),
            task(0, Some("c1")),
            task(1, None),
            task(3, None),
        );
        let pending = pending_subtasks(&[late, early, open, empty], &[]);
        assert_eq!(refs(&pending), ["s1", "s3"]);
        assert_eq!(pending[0].accept_commit.as_deref(), Some("c1"));
    }

    #[test]
    fn an_applied_subtask_is_not_pending_but_a_rerun_with_a_new_commit_is() {
        let mut first = task(0, Some("c1"));
        let second = task(1, Some("c2"));
        let applied = apply_row(1, ApplyState::Applied, &[&first, &second]);
        assert!(
            pending_subtasks(
                &[first.clone(), second.clone()],
                std::slice::from_ref(&applied)
            )
            .is_empty()
        );
        // The leader accepted a rerun of s1: same task, new accept commit (rule 16).
        first.accept_commit = Some("c1-rerun".into());
        let pending = pending_subtasks(&[first, second], &[applied]);
        assert_eq!(refs(&pending), ["s1"]);
        assert_eq!(pending[0].accept_commit.as_deref(), Some("c1-rerun"));
    }

    #[test]
    fn undone_rolled_back_and_in_flight_applies_do_not_count_as_applied() {
        let one = task(0, Some("c1"));
        for state in [
            ApplyState::Undone,
            ApplyState::RolledBack,
            ApplyState::Applying,
            ApplyState::Undoing,
        ] {
            let apply = apply_row(1, state, &[&one]);
            assert_eq!(
                refs(&pending_subtasks(std::slice::from_ref(&one), &[apply])),
                ["s1"],
                "{state:?}"
            );
        }
    }

    #[test]
    fn a_subtask_removed_by_a_replan_is_not_pending() {
        let mut removed = task(0, Some("c1"));
        removed.removed_in_version = Some(2);
        assert!(pending_subtasks(&[removed], &[]).is_empty());
    }

    #[test]
    fn manual_workers_are_pending_until_an_applied_apply_names_them() {
        let worker = |state: WorkerState, role: WorkerRole, with_task: bool| -> WorkerRow {
            WorkerRow {
                id: WorkerId::new(),
                orchestration_id: OrchestrationId::new(),
                task_id: with_task.then(TaskId::new),
                provider: "claude_code".into(),
                model: None,
                state,
                failure: None,
                branch: "b".into(),
                worktree_path: "/w".into(),
                pid: None,
                session_id: None,
                exit_code: None,
                exit_signal: None,
                started_at: None,
                ended_at: None,
                cancel_requested_at: None,
                usage: Default::default(),
                usage_final: false,
                cost_usd: None,
                cost_final: false,
                last_step: None,
                denials: Vec::new(),
                changed_files: None,
                hints: Vec::new(),
                created_at: 1,
                last_event_id: 0,
                role,
                attempt: 1,
                base_commit: None,
                cancel_by: None,
                cancel_message: None,
                waiting_question_id: None,
                waiting_since: None,
                leftover_commit: None,
                result_commit: None,
                result_uncommitted: false,
                loaded: None,
            }
        };
        let done = worker(WorkerState::Succeeded, WorkerRole::Worker, true);
        let failed = worker(WorkerState::Failed, WorkerRole::Worker, true);
        let leader = worker(WorkerState::Succeeded, WorkerRole::Leader, false);
        let workers = [done.clone(), failed, leader];
        assert_eq!(pending_workers(&workers, &[]).len(), 1);

        let mut applied = apply_row(1, ApplyState::Applied, &[]);
        applied.source = ApplySource::Worker;
        applied.worker_id = Some(done.id);
        assert!(pending_workers(&workers, &[applied.clone()]).is_empty());
        applied.state = ApplyState::Undone;
        assert_eq!(pending_workers(&workers, &[applied]).len(), 1);
    }

    #[test]
    fn only_the_latest_applied_apply_can_be_undone() {
        let first = apply_row(1, ApplyState::Applied, &[]);
        let second = apply_row(2, ApplyState::Applied, &[]);
        let all = [first.clone(), second.clone()];
        assert_eq!(undo_blocker(&all, &first), Some(Blocker::NotLastApply));
        assert_eq!(undo_blocker(&all, &second), None);
        assert_eq!(latest_applied(&all).map(|a| a.seq), Some(2));

        // The later one was undone: the first one's snapshot is gone, so it stays final.
        let mut undone = second.clone();
        undone.state = ApplyState::Undone;
        let all = [first.clone(), undone.clone()];
        assert_eq!(undo_blocker(&all, &first), Some(Blocker::NotLastApply));
        assert_eq!(undo_blocker(&all, &undone), Some(Blocker::AlreadyUndone));
        assert_eq!(latest_applied(&all).map(|a| a.seq), Some(1));

        // A later rolled-back apply never reached the folder.
        let mut rolled = second;
        rolled.state = ApplyState::RolledBack;
        assert_eq!(undo_blocker(&[first.clone(), rolled.clone()], &first), None);
        assert_eq!(
            undo_blocker(&[first, rolled.clone()], &rolled),
            Some(Blocker::NotLastApply)
        );

        let running = apply_row(3, ApplyState::Undoing, &[]);
        assert_eq!(undo_blocker(&[], &running), Some(Blocker::ApplyInProgress));
        assert!(in_flight(&[running]));
    }
}
