//! The dispatcher (one tokio task per orchestration) and the repository watcher (spec 4.5).

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use tokio::sync::{OwnedSemaphorePermit, Semaphore, oneshot};
use tokio::task::{self, JoinSet};
use tokio_util::sync::CancellationToken;

use super::Inner;
use super::registry::WorkerSlot;
use crate::adapter::{self, LaunchRequest};
use crate::id::{OrchestrationId, WorkerId};
use crate::log::RunnerRecord;
use crate::runner::{WorkerContext, WorkerOutcome, run_worker};
use crate::state::{StateReason, StopReason, WorkerFailureReason, WorkerState};
use crate::store::rows::{OrchestrationRow, PermissionMode, WorkerPatch, WorkerRow};
use crate::store::unix_millis;

/// One worker waiting to be started.
pub(super) struct Job {
    pub(super) worker: WorkerRow,
    pub(super) brief: String,
    pub(super) slot: Arc<WorkerSlot>,
}

/// Starts the workers of one orchestration in written order, at most `concurrency` at a time.
pub(super) struct Dispatcher {
    pub(super) inner: Arc<Inner>,
    pub(super) orchestration: OrchestrationRow,
    /// In position order.
    pub(super) jobs: Vec<Job>,
    /// Fired by shutdown.
    pub(super) halt: CancellationToken,
    pub(super) repo_lock: Arc<tokio::sync::Mutex<()>>,
}

/// The worker tasks of a dispatcher, with the worker each one belongs to.
#[derive(Default)]
struct Running {
    tasks: JoinSet<WorkerOutcome>,
    workers: HashMap<task::Id, WorkerId>,
}

/// Removes a worker from the registry when its task ends, however it ends (including a panic
/// or an abort), so no entry leaks.
struct SlotGuard {
    inner: Arc<Inner>,
    worker_id: WorkerId,
}

impl Drop for SlotGuard {
    fn drop(&mut self) {
        self.inner.registry().remove_worker(self.worker_id);
    }
}

/// Forgets the orchestration when its dispatcher ends (or is aborted), and ends its watcher.
struct EndGuard {
    inner: Arc<Inner>,
    orchestration: OrchestrationId,
}

impl Drop for EndGuard {
    fn drop(&mut self) {
        let entry = self
            .inner
            .registry()
            .remove_orchestration(self.orchestration);
        if let Some(entry) = entry {
            // The watcher stops on `done`; its handle is detached.
            entry.done.cancel();
        }
    }
}

impl Dispatcher {
    pub(super) async fn run(self) {
        let Self {
            inner,
            orchestration,
            jobs,
            halt,
            repo_lock,
        } = self;
        let _end = EndGuard {
            inner: Arc::clone(&inner),
            orchestration: orchestration.id,
        };
        let semaphore = Arc::new(Semaphore::new(usize::from(orchestration.concurrency)));
        let mut running = Running::default();
        let mut pending: VecDeque<Job> = jobs.into();

        while let Some(job) = pending.pop_front() {
            let permit = {
                let acquire = Arc::clone(&semaphore).acquire_owned();
                tokio::pin!(acquire);
                loop {
                    tokio::select! {
                        biased;
                        () = halt.cancelled() => break None,
                        joined = running.tasks.join_next_with_id(), if !running.tasks.is_empty() => {
                            running.reaped(joined, &inner).await;
                        }
                        // The semaphore is never closed, so an error cannot happen; it would
                        // end the loop like a halt does.
                        permit = &mut acquire => break permit.ok(),
                    }
                }
            };
            let Some(permit) = permit else {
                pending.push_front(job);
                break;
            };
            start_job(
                &inner,
                &orchestration,
                &repo_lock,
                &halt,
                job,
                permit,
                &mut running,
            )
            .await;
        }

        // Halted with workers left in the queue: they never started and never will.
        for job in pending {
            if job.slot.claim_settle() {
                let reason = job.slot.stop.reason().unwrap_or(StopReason::Shutdown);
                inner.settle_unstarted(job.slot.worker_id, reason).await;
            }
            inner.registry().remove_worker(job.slot.worker_id);
        }

        // The orchestration is over when its last worker task is.
        while let Some(joined) = running.tasks.join_next_with_id().await {
            running.reaped(Some(joined), &inner).await;
        }
    }
}

/// Decides what happens to the next worker now that a permit is free (still in written order),
/// and spawns it.
async fn start_job(
    inner: &Arc<Inner>,
    orchestration: &OrchestrationRow,
    repo_lock: &Arc<tokio::sync::Mutex<()>>,
    halt: &CancellationToken,
    job: Job,
    permit: OwnedSemaphorePermit,
    running: &mut Running,
) {
    let Job {
        worker,
        brief,
        slot,
    } = job;
    let worker_id = worker.id;

    // Stopped while queued. A cancel already wrote its own transition (it holds the claim);
    // the other reasons (shutdown, repository gone) are settled here.
    if let Some(reason) = slot.stop.reason() {
        drop(permit);
        if reason != StopReason::Cancel && slot.claim_settle() {
            inner.settle_unstarted(worker_id, reason).await;
        }
        inner.registry().remove_worker(worker_id);
        return;
    }

    let repo_root = PathBuf::from(&orchestration.repo_path);
    if !repo_present(&repo_root).await {
        drop(permit);
        if slot.claim_settle() {
            let message = format!(
                "the repository is no longer available: {}",
                repo_root.display()
            );
            let result = inner
                .write_transition(
                    worker_id,
                    WorkerState::Failed,
                    Some(StateReason::Failure(WorkerFailureReason::RepoMissing)),
                    Some(message),
                    WorkerPatch {
                        ended_at: Some(unix_millis()),
                        ..WorkerPatch::default()
                    },
                )
                .await;
            if let Err(error) = result {
                tracing::error!(%error, %worker_id, "could not fail a queued worker whose repository is gone");
            }
        }
        inner.registry().remove_worker(worker_id);
        return;
    }

    // The decision point against a concurrent cancel: whoever wins the claim writes the
    // worker's next transition. Losing means the worker was cancelled in the meantime.
    if !slot.claim_start() {
        drop(permit);
        inner.registry().remove_worker(worker_id);
        return;
    }

    let (started, started_rx) = oneshot::channel();
    let context = WorkerContext {
        adapter: Arc::clone(&inner.adapter),
        request: launch_request(orchestration, &worker, brief),
        worker_id,
        orchestration_id: orchestration.id,
        repo_root,
        base_commit: orchestration.base_commit.clone(),
        branch: worker.branch.clone(),
        worktree: PathBuf::from(&worker.worktree_path),
        git: inner.git.clone(),
        store: inner.tx.clone(),
        repo_lock: Arc::clone(repo_lock),
        timing: inner.config.timing,
        started: Some(started),
        leader: None,
        leftover_commit: false,
    };
    let guard = SlotGuard {
        inner: Arc::clone(inner),
        worker_id,
    };
    let stop = slot.stop.clone();
    let handle = running.tasks.spawn_on(
        async move {
            // Both are released when the worker ends, whatever the way.
            let _permit = permit;
            let _guard = guard;
            run_worker(context, stop).await
        },
        &inner.runtime,
    );
    running.workers.insert(handle.id(), worker_id);

    // The next worker may only start after this one's `starting` entry is committed: the
    // runner tasks race each other otherwise, and the start order would depend on scheduling
    // (rule 8). An error means the run ended before it got that far, which settles it too.
    tokio::select! {
        _ = started_rx => {}
        () = halt.cancelled() => {}
    }
}

/// The launch request of one worker (phase 1: no budget, no resume, no MCP configuration).
fn launch_request(
    orchestration: &OrchestrationRow,
    worker: &WorkerRow,
    brief: String,
) -> LaunchRequest {
    let mut request = LaunchRequest::new(brief, &worker.worktree_path);
    request.model.clone_from(&worker.model);
    request.permission_mode = match orchestration.permission_mode {
        PermissionMode::AcceptEdits => adapter::PermissionMode::AcceptEdits,
        PermissionMode::BypassPermissions => adapter::PermissionMode::BypassPermissions,
    };
    request
        .allowed_commands
        .clone_from(&orchestration.allowed_commands);
    request
}

impl Running {
    /// Handles one finished worker task. A panic is recorded and fails the worker (spec 4.3).
    async fn reaped(
        &mut self,
        joined: Option<Result<(task::Id, WorkerOutcome), task::JoinError>>,
        inner: &Inner,
    ) {
        let Some(joined) = joined else { return };
        match joined {
            Ok((id, outcome)) => {
                self.workers.remove(&id);
                tracing::debug!(state = outcome.state.as_str(), "a worker task ended");
            }
            Err(error) => {
                let worker = self.workers.remove(&error.id());
                if !error.is_panic() {
                    return;
                }
                tracing::error!(%error, "a worker task panicked");
                let Some(worker_id) = worker else { return };
                let message = "the worker task panicked".to_owned();
                let _ = inner
                    .write_record(
                        worker_id,
                        RunnerRecord::InternalError {
                            message: message.clone(),
                        },
                        WorkerPatch::default(),
                    )
                    .await;
                // Refused (and ignored) when the runner had already recorded an end.
                let _ = inner
                    .write_transition(
                        worker_id,
                        WorkerState::Failed,
                        Some(StateReason::Failure(WorkerFailureReason::Internal)),
                        Some(message),
                        WorkerPatch {
                            ended_at: Some(unix_millis()),
                            ..WorkerPatch::default()
                        },
                    )
                    .await;
            }
        }
    }
}

/// The repository watcher of one orchestration (spec 4.5): every `watcher_interval` it checks
/// that the repository and its `.git` entry still exist. When they do not, every worker of the
/// orchestration is stopped with [`StopReason::RepoMissing`]: starting and running ones end
/// `failed(repo_missing)` through the runner, queued ones when the dispatcher reaches them.
/// It ends after that, when `done` fires (the dispatcher finished: no active worker is left) or
/// when `halt` fires (shutdown).
pub(super) async fn watch(
    inner: Arc<Inner>,
    orchestration: OrchestrationId,
    repo_root: PathBuf,
    halt: CancellationToken,
    done: CancellationToken,
) {
    let interval = inner.config.watcher_interval;
    loop {
        tokio::select! {
            () = done.cancelled() => return,
            () = halt.cancelled() => return,
            () = tokio::time::sleep(interval) => {}
        }
        if repo_present(&repo_root).await {
            continue;
        }
        tracing::warn!(%orchestration, repo = %repo_root.display(), "the repository is gone; stopping its workers");
        let slots = inner.registry().slots_of(orchestration);
        for slot in slots {
            slot.stop.stop(StopReason::RepoMissing);
        }
        return;
    }
}

/// Whether the repository directory and its `.git` entry (a directory, or a file for a linked
/// worktree) exist. Only a definite "not found" counts as missing: any other error (for
/// example a permission problem) keeps the workers running.
pub(super) async fn repo_present(root: &Path) -> bool {
    exists(root).await && exists(&root.join(".git")).await
}

/// [`repo_present`] for blocking code (the API computes `repo_missing` while reading).
pub(crate) fn repo_present_blocking(root: &Path) -> bool {
    fn exists(path: &Path) -> bool {
        match std::fs::metadata(path) {
            Ok(_) => true,
            Err(error) => error.kind() != std::io::ErrorKind::NotFound,
        }
    }
    exists(root) && exists(&root.join(".git"))
}

async fn exists(path: &Path) -> bool {
    match tokio::fs::metadata(path).await {
        Ok(_) => true,
        Err(error) => error.kind() != std::io::ErrorKind::NotFound,
    }
}
