//! Restart recovery (spec 4.7, rule 19).
//!
//! 1. One `Recover` message: every queued, starting or running worker becomes
//!    `interrupted(app_closed)`, and their orchestrations get `finished_at`.
//! 2. Orphans: a crash does not kill process groups on Unix, so a worker's agent may still be
//!    running. For each recovered worker that has a pid, [`inspect`] decides whether the
//!    process is gone, provably the worker's (then its process group is terminated and
//!    `orphan_terminated` is recorded) or merely might be (then the row gets the
//!    `may_still_be_running` hint, carried by an `orphan_unverified` entry so the row change has
//!    a log entry).
//!
//! 3. Applies ([`recover_applies`], spec 2.6 and 2.7): an apply left in `applying` is rolled back
//!    (reason `interrupted`: the user never saw its result), an undo left in `undoing` is done
//!    again (undo is idempotent). The entries go to the leader row's log (orchestration apply) or
//!    the applied worker's log (manual apply). This runs before any conductor resumes.
//!
//! # What proves a process is the worker's
//!
//! Only Linux can tell: `/proc/<pid>/cwd` must resolve to the worker's worktree (or a directory
//! inside it). Any other working directory, a link that cannot be read for lack of permission,
//! or a system without `/proc` leaves the process alone. A pid that has no process, or whose
//! process is a zombie (dead, waiting to be reaped), counts as gone. On other Unix systems the
//! existence of the pid is all that can be checked, so a live pid is always only "unverified".
//! On Windows nothing is checked: the job object around the agent ends the whole tree when the
//! app dies (spec open question 5).

use std::path::PathBuf;

use tokio::sync::oneshot;

use super::apply::{finish_rollback, finish_undo};
use super::{Inner, OrchestratorError};
use crate::apply::Engine;
use crate::id::{ApplyId, WorkerId};
use crate::log::{RunnerRecord, WorkerHint};
use crate::state::WorkerRole;
use crate::store::read;
use crate::store::rows::{ApplyRow, ApplyState, WorkerPatch, WorkerRow};
use crate::store::writer::WriteMsg;

/// What recovery did, for the caller and the tests.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RecoveryReport {
    /// Workers that were queued, starting or running and are now `interrupted(app_closed)`.
    pub(crate) interrupted: Vec<WorkerId>,
    /// Workers whose leftover process group was terminated.
    pub(crate) terminated: Vec<WorkerId>,
    /// Workers with a live process that could not be tied to them (hint added, process left
    /// alone).
    pub(crate) unverified: Vec<WorkerId>,
    /// Applies that were `applying` and are now `rolled_back` (reason `interrupted`).
    pub(crate) rolled_back_applies: Vec<ApplyId>,
    /// Undos that were `undoing` and are now `undone`.
    pub(crate) finished_undos: Vec<ApplyId>,
    /// First commits a crash cut short that turned out complete; their notes are written.
    pub(crate) completed_first_commits: Vec<String>,
}

/// What [`inspect`] found, and did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    /// No such process, or a zombie.
    Gone,
    /// It was the worker's agent and its process group was terminated.
    Terminated,
    /// A process with this pid exists but is not provably the worker's. Left alone.
    Unverified,
}

pub(super) async fn recover(inner: &Inner) -> Result<RecoveryReport, OrchestratorError> {
    let (ack, answer) = oneshot::channel();
    inner.send(WriteMsg::Recover { ack }).await?;
    let interrupted = answer.await.map_err(|_| OrchestratorError::ShutDown)??;

    let ids = interrupted.clone();
    let rows = inner
        .read(move |conn| {
            ids.iter()
                .map(|id| read::worker(conn, *id))
                .collect::<rusqlite::Result<Vec<_>>>()
        })
        .await?;

    // Inspect every orphan in parallel: terminating one waits up to the kill grace.
    let grace = inner.config.timing.kill_grace;
    let mut inspections = Vec::new();
    for row in rows.into_iter().flatten() {
        let Some(pid) = row.pid else { continue };
        let worktree = PathBuf::from(&row.worktree_path);
        let task = inner
            .runtime
            .spawn_blocking(move || inspect(pid, &worktree, grace));
        inspections.push((row, pid, task));
    }

    let mut report = RecoveryReport {
        interrupted,
        ..RecoveryReport::default()
    };
    for (row, pid, task) in inspections {
        let verdict = task
            .await
            .map_err(|error| OrchestratorError::Task(error.to_string()))?;
        match verdict {
            Verdict::Gone => {}
            Verdict::Terminated => {
                tracing::info!(worker_id = %row.id, pid, "terminated a leftover agent process group");
                inner
                    .write_record(
                        row.id,
                        RunnerRecord::OrphanTerminated { pid },
                        WorkerPatch::default(),
                    )
                    .await?;
                report.terminated.push(row.id);
            }
            Verdict::Unverified => {
                tracing::warn!(worker_id = %row.id, pid, "a process with the worker's pid exists but could not be verified; leaving it alone");
                inner
                    .write_record(
                        row.id,
                        RunnerRecord::OrphanUnverified { pid },
                        WorkerPatch {
                            hints: Some(with_hint(&row, WorkerHint::MayStillBeRunning { pid })),
                            ..WorkerPatch::default()
                        },
                    )
                    .await?;
                report.unverified.push(row.id);
            }
        }
    }
    check_interrupted_repositories(inner, &report.interrupted).await;
    recover_applies(inner, &mut report).await?;
    recover_first_commits(inner, &mut report).await;
    Ok(report)
}

/// Design 8.2, recovery: a worker the crash interrupted may have changed the user's repository,
/// so the check runs from its snapshot file (the "after" is now), once the worker rows are
/// settled and its process is gone. The snapshot files left by workers in a final state are then
/// deleted. A failure to check one worker is logged and does not stop the others.
async fn check_interrupted_repositories(inner: &Inner, interrupted: &[WorkerId]) {
    for worker_id in interrupted {
        let id = *worker_id;
        let loaded = inner
            .read(move |conn| {
                let Some(worker) = read::worker(conn, id)? else {
                    return Ok(None);
                };
                let orchestration = read::orchestration(conn, worker.orchestration_id)?;
                Ok(orchestration.map(|orchestration| (worker, orchestration)))
            })
            .await;
        let (worker, orchestration) = match loaded {
            Ok(Some(found)) => found,
            Ok(None) => continue,
            Err(error) => {
                tracing::warn!(%error, worker_id = %id, "could not load a recovered worker for the repository check");
                continue;
            }
        };
        let snapshot_path =
            super::repo_check::snapshot_path(&inner.config.data_dir, worker.id, worker.attempt);
        if !snapshot_path.exists() {
            continue;
        }
        inner
            .check_repository(super::repo_check::CheckTarget {
                orchestration_id: orchestration.id,
                worker_id: worker.id,
                repo_root: PathBuf::from(&orchestration.repo_path),
                snapshot_path,
                remotes_allowed: orchestration.allow_git_remotes,
                snapshot_error: None,
                spawned: true,
            })
            .await;
    }
    match super::repo_check::sweep(&inner.config.data_dir.join("run")).await {
        Ok(0) => {}
        Ok(removed) => tracing::info!(removed, "removed leftover repository snapshot files"),
        Err(error) => tracing::warn!(%error, "could not remove leftover repository snapshot files"),
    }
}

/// Spec 17.5: finishes the first commits a crash interrupted, then writes the note of each one
/// that completed (a note already stored for the commit is kept). A failure is logged: the
/// commit exists either way. Runs before any command is accepted.
async fn recover_first_commits(inner: &Inner, report: &mut RecoveryReport) {
    let recovery = inner.first_commit_engine().recover().await;
    if recovery.left_alone > 0 {
        tracing::warn!(
            attempts = recovery.left_alone,
            "first commit attempts left the folder as it was"
        );
    }
    for done in recovery.completed {
        match inner.note_first_commit(&done.folder, &done.made).await {
            Ok(()) => report.completed_first_commits.push(done.made.commit),
            Err(error) => {
                tracing::warn!(%error, "could not write the note of a recovered first commit");
            }
        }
    }
}

/// Finishes what a crash cut short in the user's folder. A failure of one apply (for example its
/// snapshot cannot be read) is logged and leaves its row as it is; the others go on.
async fn recover_applies(
    inner: &Inner,
    report: &mut RecoveryReport,
) -> Result<(), OrchestratorError> {
    let rows = inner.read(read::applies_in_flight).await?;
    let engine = Engine::new(inner.git.clone());
    for apply in rows {
        let Some(worker) = entry_worker(inner, &apply).await? else {
            tracing::warn!(apply_id = %apply.id, "an apply has no row to write its record to");
            continue;
        };
        let dir = std::path::PathBuf::from(&apply.snapshot_dir);
        match apply.state {
            ApplyState::Applying => match engine.recover_applying(&dir).await {
                Ok(rolled_back) => {
                    tracing::info!(apply_id = %apply.id, "rolled back an interrupted apply");
                    finish_rollback(inner, apply.orchestration_id, worker, apply.id, rolled_back)
                        .await?;
                    report.rolled_back_applies.push(apply.id);
                }
                Err(error) => {
                    tracing::error!(%error, apply_id = %apply.id, "could not roll back an interrupted apply");
                }
            },
            ApplyState::Undoing => match engine.recover_undoing(&dir).await {
                Ok(undone) => {
                    tracing::info!(apply_id = %apply.id, "finished an interrupted undo");
                    finish_undo(
                        inner,
                        apply.orchestration_id,
                        worker,
                        apply.id,
                        &apply.snapshot_dir,
                        undone,
                    )
                    .await?;
                    report.finished_undos.push(apply.id);
                }
                Err(error) => {
                    tracing::error!(%error, apply_id = %apply.id, "could not finish an interrupted undo");
                }
            },
            ApplyState::Applied | ApplyState::RolledBack | ApplyState::Undone => {}
        }
    }
    Ok(())
}

/// The row whose log holds an apply's records: the applied worker, or the leader.
async fn entry_worker(
    inner: &Inner,
    apply: &ApplyRow,
) -> Result<Option<WorkerId>, OrchestratorError> {
    if let Some(worker) = apply.worker_id {
        return Ok(Some(worker));
    }
    let orchestration = apply.orchestration_id;
    let workers = inner
        .read(move |conn| read::workers_of(conn, orchestration))
        .await?;
    Ok(workers
        .into_iter()
        .find(|worker| worker.role == WorkerRole::Leader)
        .map(|worker| worker.id))
}

/// The row's hints plus `hint` (a patch replaces the whole list).
fn with_hint(row: &WorkerRow, hint: WorkerHint) -> Vec<WorkerHint> {
    let mut hints = row.hints.clone();
    if !hints.contains(&hint) {
        hints.push(hint);
    }
    hints
}

#[cfg(unix)]
use unix::inspect;

/// Windows: the job object ends the tree with the app; there is nothing to check.
#[cfg(not(unix))]
fn inspect(_pid: u32, _worktree: &std::path::Path, _grace: std::time::Duration) -> Verdict {
    Verdict::Gone
}

#[cfg(unix)]
mod unix {
    use std::path::Path;
    use std::time::{Duration, Instant};

    use nix::errno::Errno;
    use nix::sys::signal::{Signal, kill, killpg};
    use nix::unistd::Pid;

    use super::Verdict;

    /// How often the termination loops look at the process.
    const POLL: Duration = Duration::from_millis(20);
    /// How long a process gets to die after `SIGKILL`.
    const KILL_WAIT: Duration = Duration::from_secs(2);

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Probe {
        Gone,
        /// A live process that is provably the worker's agent.
        Ours,
        /// A live process that may or may not be.
        Unverified,
    }

    /// Looks at the process with this pid and terminates its process group when it is the
    /// worker's. Blocking (sleeps while waiting for the group to die): run it on the blocking
    /// pool.
    pub(super) fn inspect(pid: u32, worktree: &Path, grace: Duration) -> Verdict {
        // Never signal pid 0 (our own group), 1, or anything that does not fit a pid_t: a
        // negative number would address a whole group.
        let Some(pid) = i32::try_from(pid)
            .ok()
            .filter(|pid| *pid > 1)
            .map(Pid::from_raw)
        else {
            return Verdict::Gone;
        };
        match probe(pid, worktree) {
            Probe::Gone => Verdict::Gone,
            Probe::Unverified => Verdict::Unverified,
            Probe::Ours => terminate(pid, worktree, grace),
        }
    }

    /// The agent was started as the leader of its own process group, so its pid is the group id.
    fn terminate(pid: Pid, worktree: &Path, grace: Duration) -> Verdict {
        match killpg(pid, Signal::SIGTERM) {
            Ok(()) => {}
            Err(Errno::ESRCH) => return Verdict::Gone,
            Err(error) => {
                tracing::warn!(%error, pid = pid.as_raw(), "cannot signal the leftover process group");
                return Verdict::Unverified;
            }
        }
        wait_until_gone(pid, worktree, grace);
        // Checked again right before the kill: if the process died meanwhile and the pid was
        // reused, it is no longer provably ours and must not be killed.
        if probe(pid, worktree) == Probe::Ours {
            tracing::warn!(
                pid = pid.as_raw(),
                "the leftover agent ignored SIGTERM; killing its process group"
            );
            let _ = killpg(pid, Signal::SIGKILL);
            wait_until_gone(pid, worktree, KILL_WAIT);
        }
        Verdict::Terminated
    }

    fn wait_until_gone(pid: Pid, worktree: &Path, limit: Duration) {
        let deadline = Instant::now() + limit;
        while probe(pid, worktree) != Probe::Gone && Instant::now() < deadline {
            std::thread::sleep(POLL);
        }
    }

    /// Linux: `/proc/<pid>/cwd` ties the process to the worktree.
    #[cfg(target_os = "linux")]
    fn probe(pid: Pid, worktree: &Path) -> Probe {
        use std::io::ErrorKind;

        // Containers without a procfs: all that is left is the signal check.
        if !Path::new("/proc/self").exists() {
            return probe_by_signal(pid);
        }
        let raw = pid.as_raw();
        if is_zombie(raw) {
            return Probe::Gone;
        }
        match std::fs::read_link(format!("/proc/{raw}/cwd")) {
            Ok(cwd) if is_inside(&cwd, worktree) => Probe::Ours,
            Ok(_) => Probe::Unverified,
            Err(error) if error.kind() == ErrorKind::NotFound => Probe::Gone,
            // No permission to look: it exists, and that is all that is known.
            Err(_) => Probe::Unverified,
        }
    }

    /// Other Unixes: the pid either exists or not.
    #[cfg(not(target_os = "linux"))]
    fn probe(pid: Pid, _worktree: &Path) -> Probe {
        probe_by_signal(pid)
    }

    fn probe_by_signal(pid: Pid) -> Probe {
        match kill(pid, None) {
            Err(Errno::ESRCH) => Probe::Gone,
            // Alive (or alive but owned by somebody else): not verifiable here.
            Ok(()) | Err(_) => Probe::Unverified,
        }
    }

    /// `/proc/<pid>/stat` is `pid (comm) S ...`; the state follows the last `)` because the
    /// command name may itself contain parentheses.
    #[cfg(target_os = "linux")]
    fn is_zombie(pid: i32) -> bool {
        std::fs::read_to_string(format!("/proc/{pid}/stat"))
            .ok()
            .and_then(|stat| {
                stat.rsplit_once(')')
                    .map(|(_, rest)| rest.trim_start().starts_with('Z'))
            })
            .unwrap_or(false)
    }

    /// The process's cwd is the worktree or a directory below it. Both the path as stored and
    /// its canonical form are tried, since `/proc` shows the resolved path.
    #[cfg(target_os = "linux")]
    fn is_inside(cwd: &Path, worktree: &Path) -> bool {
        cwd.starts_with(worktree)
            || std::fs::canonicalize(worktree).is_ok_and(|canonical| cwd.starts_with(canonical))
    }
}
