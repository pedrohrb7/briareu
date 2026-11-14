//! What the orchestrator keeps in memory about live work: one [`WorkerSlot`] per active worker,
//! one entry per running orchestration (its dispatcher and watcher) and the per-repository git
//! mutexes. Everything sits behind one `std::sync::Mutex` that is never held across an await.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use super::leader::ConductorCommand;
use crate::id::{OrchestrationId, WorkerId};
use crate::runner::StopSignal;

const QUEUED: u8 = 0;
const STARTED: u8 = 1;
const SETTLED: u8 = 2;

/// One worker the orchestrator still owns: how to stop it, and who may decide its fate while
/// it is queued.
///
/// `queued -> cancelled` and `queued -> starting` are both legal in the state table, and
/// `starting -> cancelled` is legal too, so letting the writer alone arbitrate would allow a
/// cancel that lands after the start to overwrite a live worker's row. The claim is therefore
/// decided in memory first: exactly one of [`claim_start`](Self::claim_start) (the dispatcher)
/// and [`claim_settle`](Self::claim_settle) (cancel, shutdown, repository check) succeeds, and
/// only the winner writes the transition. The writer's table stays the second line of defense.
#[derive(Debug)]
pub(super) struct WorkerSlot {
    pub(super) worker_id: WorkerId,
    pub(super) orchestration_id: OrchestrationId,
    pub(super) stop: StopSignal,
    claim: AtomicU8,
}

impl WorkerSlot {
    pub(super) fn new(worker_id: WorkerId, orchestration_id: OrchestrationId) -> Self {
        Self {
            worker_id,
            orchestration_id,
            stop: StopSignal::new(),
            claim: AtomicU8::new(QUEUED),
        }
    }

    fn claim_from_queued(&self, to: u8) -> bool {
        self.claim
            .compare_exchange(QUEUED, to, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    /// The dispatcher takes the worker to run it. False when it was settled first.
    pub(super) fn claim_start(&self) -> bool {
        self.claim_from_queued(STARTED)
    }

    /// The caller takes the right (and the duty) to write the final transition of a worker that
    /// never ran. False when the dispatcher started it or somebody else settled it.
    pub(super) fn claim_settle(&self) -> bool {
        self.claim_from_queued(SETTLED)
    }

    /// Whether the dispatcher handed the worker to the runner.
    pub(super) fn is_started(&self) -> bool {
        self.claim.load(Ordering::Acquire) == STARTED
    }
}

/// The background tasks and shared state of one running orchestration.
#[derive(Debug)]
pub(super) struct OrchestrationEntry {
    pub(super) repo_root: PathBuf,
    /// Fired by shutdown: the dispatcher settles what it did not start and stops.
    pub(super) halt: CancellationToken,
    /// Fired when the dispatcher ended (no active worker is left): ends the watcher.
    pub(super) done: CancellationToken,
    pub(super) dispatcher: Option<JoinHandle<()>>,
    pub(super) watcher: Option<JoinHandle<()>>,
    /// The mailbox of the conductor of a leader orchestration (`None` in manual mode).
    pub(super) commands: Option<mpsc::Sender<ConductorCommand>>,
    /// The conductor task of a leader orchestration, joined by shutdown.
    pub(super) conductor: Option<JoinHandle<()>>,
}

#[derive(Debug, Default)]
pub(super) struct Registry {
    workers: HashMap<WorkerId, Arc<WorkerSlot>>,
    orchestrations: HashMap<OrchestrationId, OrchestrationEntry>,
    repo_locks: HashMap<PathBuf, Arc<tokio::sync::Mutex<()>>>,
    /// Repositories whose mutex an apply, undo or preview uses: it is never dropped, so an apply
    /// holding it and the next one always meet on the same mutex.
    pinned_repos: std::collections::HashSet<PathBuf>,
}

impl Registry {
    /// Registers a new orchestration with its worker slots and returns the mutex that
    /// serializes git mutations in its repository.
    pub(super) fn insert_orchestration(
        &mut self,
        id: OrchestrationId,
        entry: OrchestrationEntry,
        slots: &[Arc<WorkerSlot>],
    ) -> Arc<tokio::sync::Mutex<()>> {
        let lock = Arc::clone(self.repo_locks.entry(entry.repo_root.clone()).or_default());
        for slot in slots {
            self.workers.insert(slot.worker_id, Arc::clone(slot));
        }
        self.orchestrations.insert(id, entry);
        lock
    }

    /// The mutex that serializes git mutations in `root`, created when no orchestration of that
    /// repository registered one yet. Call [`Self::prune_repo_lock`] if the orchestration then
    /// fails to register.
    pub(super) fn repo_lock(&mut self, root: &std::path::Path) -> Arc<tokio::sync::Mutex<()>> {
        Arc::clone(self.repo_locks.entry(root.to_path_buf()).or_default())
    }

    /// [`Self::repo_lock`] for an apply, undo or preview, which run on orchestrations that may
    /// have ended: the mutex stays registered for good. Otherwise the end of the last running
    /// orchestration of the repository would drop it while an apply holds it, and the next apply
    /// would create a second mutex for the same folder.
    pub(super) fn pinned_repo_lock(
        &mut self,
        root: &std::path::Path,
    ) -> Arc<tokio::sync::Mutex<()>> {
        self.pinned_repos.insert(root.to_path_buf());
        self.repo_lock(root)
    }

    /// Drops the mutex of `root` when no orchestration uses the repository.
    pub(super) fn prune_repo_lock(&mut self, root: &std::path::Path) {
        if !self
            .orchestrations
            .values()
            .any(|entry| entry.repo_root == root)
            && !self.pinned_repos.contains(root)
        {
            self.repo_locks.remove(root);
        }
    }

    /// The mailbox of the conductor of `id`, when one is running.
    pub(super) fn commands_of(
        &self,
        id: OrchestrationId,
    ) -> Option<mpsc::Sender<ConductorCommand>> {
        self.orchestrations
            .get(&id)
            .and_then(|entry| entry.commands.clone())
    }

    /// Registers the slot of a worker started after its orchestration (leader mode).
    pub(super) fn insert_worker(&mut self, slot: Arc<WorkerSlot>) {
        self.workers.insert(slot.worker_id, slot);
    }

    pub(super) fn slot(&self, id: WorkerId) -> Option<Arc<WorkerSlot>> {
        self.workers.get(&id).cloned()
    }

    pub(super) fn slots(&self) -> Vec<Arc<WorkerSlot>> {
        self.workers.values().cloned().collect()
    }

    pub(super) fn slots_of(&self, orchestration: OrchestrationId) -> Vec<Arc<WorkerSlot>> {
        self.workers
            .values()
            .filter(|slot| slot.orchestration_id == orchestration)
            .cloned()
            .collect()
    }

    pub(super) fn remove_worker(&mut self, id: WorkerId) {
        self.workers.remove(&id);
    }

    pub(super) fn entry_mut(&mut self, id: OrchestrationId) -> Option<&mut OrchestrationEntry> {
        self.orchestrations.get_mut(&id)
    }

    pub(super) fn entries_mut(&mut self) -> impl Iterator<Item = &mut OrchestrationEntry> {
        self.orchestrations.values_mut()
    }

    /// Forgets an orchestration that ended: its entry, any slot left over and, when no other
    /// orchestration uses the repository, the repository mutex.
    pub(super) fn remove_orchestration(
        &mut self,
        id: OrchestrationId,
    ) -> Option<OrchestrationEntry> {
        self.workers.retain(|_, slot| slot.orchestration_id != id);
        let entry = self.orchestrations.remove(&id)?;
        if !self
            .orchestrations
            .values()
            .any(|other| other.repo_root == entry.repo_root)
            && !self.pinned_repos.contains(&entry.repo_root)
        {
            self.repo_locks.remove(&entry.repo_root);
        }
        Some(entry)
    }

    /// Counts for tests and leak checks: (worker slots, orchestrations, repository mutexes).
    #[cfg(test)]
    pub(super) fn sizes(&self) -> (usize, usize, usize) {
        (
            self.workers.len(),
            self.orchestrations.len(),
            self.repo_locks.len(),
        )
    }
}
