//! Orchestrator tests: the real store, real temporary git repositories and the fake agent. The
//! real agent CLI is never called. Waiting is done on store broadcasts with generous timeouts,
//! never on fixed sleeps.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rusqlite::Connection;
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::sync::{broadcast, oneshot};

use super::validate::validate;
use super::*;
use crate::adapter::{
    AgentAdapter, LaunchError, LaunchRequest, LaunchSpec, Provider, StreamParser,
};
use crate::event::AgentEvent;
use crate::id::OrchestrationId;
use crate::log::{ChangedFileStatus, EntryBody, LogEntry, WorkerHint};
use crate::state::{InterruptReason, WorkerFailureReason};
use crate::support::fake_agent::{claude_fixture, fake_agent};
use crate::support::repo::{TempRepo, temp_repo};

const WAIT: Duration = Duration::from_secs(60);

// ---- harness --------------------------------------------------------------------------------

fn config(data: &Path) -> OrchestratorConfig {
    let mut config = OrchestratorConfig::new(data);
    config.agent_program = fake_agent().to_string_lossy().into_owned();
    config.timing = Timing {
        kill_grace: Duration::from_secs(10),
        pipe_drain: Duration::from_secs(2),
        ..Timing::default()
    };
    config.store = StoreConfig {
        batch_window: Duration::from_millis(2),
        ..StoreConfig::default()
    };
    config.watcher_interval = Duration::from_millis(100);
    config
}

struct Harness {
    data: TempDir,
    repo: TempRepo,
    orch: Orchestrator,
    rx: broadcast::Receiver<Arc<CommittedBatch>>,
    conn: Connection,
}

impl Harness {
    async fn new() -> Self {
        Self::with(|_| {}).await
    }

    async fn with(tweak: impl FnOnce(&mut OrchestratorConfig)) -> Self {
        let data = tempfile::tempdir().expect("data dir");
        let mut config = config(data.path());
        tweak(&mut config);
        let orch = Orchestrator::open(config, Handle::current())
            .await
            .expect("orchestrator opens");
        let rx = orch.subscribe().expect("subscribe");
        let conn = orch.reader().expect("reader");
        Self {
            data,
            repo: temp_repo(),
            orch,
            rx,
            conn,
        }
    }

    fn input(&self, tasks: Vec<NewTask>, concurrency: u8) -> NewOrchestration {
        NewOrchestration {
            goal: "a test goal".into(),
            repo_path: self.repo.path().display().to_string(),
            tasks,
            concurrency: Some(concurrency),
            model: None,
            allowed_commands: Vec::new(),
            bypass_permissions: false,
            confirm_dirty: false,
        }
    }

    async fn create(&self, tasks: Vec<NewTask>, concurrency: u8) -> CreatedOrchestration {
        self.orch
            .create(self.input(tasks, concurrency))
            .await
            .expect("the orchestration is created")
    }

    /// Waits until `check` holds on the database, re-checking after every commit.
    async fn wait(&mut self, what: &str, check: impl Fn(&Connection) -> bool) {
        let deadline = tokio::time::Instant::now() + WAIT;
        loop {
            if check(&self.conn) {
                return;
            }
            match tokio::time::timeout_at(deadline, self.rx.recv()).await {
                Ok(Ok(_) | Err(broadcast::error::RecvError::Lagged(_))) => {}
                Ok(Err(broadcast::error::RecvError::Closed)) => panic!("the store closed"),
                Err(_) => panic!("timed out waiting for {what}"),
            }
        }
    }

    async fn wait_state(&mut self, worker: WorkerId, state: WorkerState) {
        self.wait(&format!("{worker} to be {state:?}"), move |conn| {
            state_of(conn, worker) == state
        })
        .await;
    }

    async fn wait_final(&mut self, worker: WorkerId) {
        self.wait(&format!("{worker} to end"), move |conn| {
            state_of(conn, worker).is_final(crate::state::WorkerRole::Worker)
        })
        .await;
    }

    async fn wait_all_final(&mut self, created: &CreatedOrchestration) {
        for worker in &created.workers {
            self.wait_final(worker.id).await;
        }
    }

    fn row(&self, worker: WorkerId) -> WorkerRow {
        read::worker(&self.conn, worker)
            .expect("query")
            .expect("worker row")
    }

    fn orchestration(&self, id: OrchestrationId) -> OrchestrationRow {
        read::orchestration(&self.conn, id)
            .expect("query")
            .expect("orchestration row")
    }

    fn log(&self, orchestration: OrchestrationId) -> Vec<LogEntry> {
        log_of(&self.conn, orchestration)
    }

    /// Polls until `check` holds (for registry cleanup, which happens a moment after the
    /// final transition is committed).
    async fn eventually(&self, what: &str, check: impl Fn() -> bool) {
        let deadline = Instant::now() + WAIT;
        while !check() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    async fn registry_is_empty(&self) {
        self.eventually("the registry to empty", || {
            self.orch.inner.registry().sizes() == (0, 0, 0)
        })
        .await;
    }
}

fn hang() -> Value {
    json!({ "hang": true })
}

fn quick(fixture: &str) -> Value {
    json!({ "fixture": claude_fixture(fixture) })
}

fn task(title: &str, scenario: &Value) -> NewTask {
    NewTask {
        title: title.into(),
        brief: scenario.to_string(),
    }
}

fn hanging_tasks(count: usize) -> Vec<NewTask> {
    (0..count)
        .map(|index| task(&format!("task {index}"), &hang()))
        .collect()
}

fn state_of(conn: &Connection, worker: WorkerId) -> WorkerState {
    read::worker(conn, worker)
        .expect("query")
        .expect("worker row")
        .state
}

fn log_of(conn: &Connection, orchestration: OrchestrationId) -> Vec<LogEntry> {
    read::entries_after(conn, 0, Some(orchestration), 1_000_000).expect("log")
}

fn records(entries: &[LogEntry], worker: WorkerId) -> Vec<&RunnerRecord> {
    entries
        .iter()
        .filter(|entry| entry.worker_id == worker)
        .filter_map(|entry| match &entry.body {
            EntryBody::Runner { record } => Some(record),
            EntryBody::Agent { .. } | EntryBody::Orchestrator { .. } => None,
        })
        .collect()
}

fn states_of(entries: &[LogEntry], worker: WorkerId) -> Vec<WorkerState> {
    records(entries, worker)
        .into_iter()
        .filter_map(|record| match record {
            RunnerRecord::StateChanged { state, .. } => Some(*state),
            _ => None,
        })
        .collect()
}

fn was_spawned(entries: &[LogEntry], worker: WorkerId) -> bool {
    records(entries, worker)
        .iter()
        .any(|record| matches!(record, RunnerRecord::Spawned { .. }))
}

/// The reason of the last `state_changed` entry of a worker.
fn final_reason(entries: &[LogEntry], worker: WorkerId) -> Option<StateReason> {
    records(entries, worker)
        .into_iter()
        .filter_map(|record| match record {
            RunnerRecord::StateChanged { reason, .. } => Some(*reason),
            _ => None,
        })
        .next_back()
        .flatten()
}

fn app_closed() -> Option<StateReason> {
    Some(StateReason::Interrupt(InterruptReason::AppClosed))
}

fn repo_missing() -> Option<StateReason> {
    Some(StateReason::Failure(WorkerFailureReason::RepoMissing))
}

#[cfg(unix)]
fn process_exists(pid: u32) -> bool {
    if let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat"))
        && let Some((_, rest)) = stat.rsplit_once(')')
        && rest.trim_start().starts_with('Z')
    {
        return false;
    }
    Command::new("sh")
        .args(["-c", &format!("kill -0 {pid} 2>/dev/null")])
        .status()
        .expect("sh runs")
        .success()
}

/// Commits to the user's repository the way a user would.
fn user_commit(repo: &TempRepo, message: &str) {
    repo.git(&[
        "-c",
        "user.name=user",
        "-c",
        "user.email=user@localhost",
        "commit",
        "--quiet",
        "--allow-empty",
        "-m",
        message,
    ]);
}

/// Opens the data directory again after a shutdown. The lock file descriptor can still be
/// inherited for a moment by a child another test is forking in this same process, so a first
/// attempt may see `AlreadyRunning`; retry briefly.
async fn reopen(data: &Path) -> Orchestrator {
    let deadline = Instant::now() + WAIT;
    loop {
        match Orchestrator::open(config(data), Handle::current()).await {
            Err(OrchestratorError::Open(OpenError::AlreadyRunning { .. }))
                if Instant::now() < deadline =>
            {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            other => return other.expect("the data directory opens again"),
        }
    }
}

/// [`reopen`] for a plain store, to read what a shutdown left.
async fn reopen_store(data: &Path) -> Store {
    let deadline = Instant::now() + WAIT;
    loop {
        match Store::open(data, StoreConfig::default()) {
            Err(OpenError::AlreadyRunning { .. }) if Instant::now() < deadline => {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            other => return other.expect("the data directory is free again"),
        }
    }
}

// ---- concurrency and order ------------------------------------------------------------------

/// Replays the log entry by entry, which is finer than batch by batch: the number of workers
/// that are starting or running after each committed entry.
fn max_active(entries: &[LogEntry]) -> usize {
    let mut states: HashMap<WorkerId, WorkerState> = HashMap::new();
    let mut max = 0;
    for entry in entries {
        if let EntryBody::Runner {
            record: RunnerRecord::StateChanged { state, .. },
        } = &entry.body
        {
            states.insert(entry.worker_id, *state);
        }
        let active = states
            .values()
            .filter(|state| matches!(state, WorkerState::Starting | WorkerState::Running))
            .count();
        max = max.max(active);
    }
    max
}

fn start_order(entries: &[LogEntry]) -> Vec<WorkerId> {
    entries
        .iter()
        .filter(|entry| {
            matches!(
                entry.body,
                EntryBody::Runner {
                    record: RunnerRecord::StateChanged {
                        state: WorkerState::Starting,
                        ..
                    }
                }
            )
        })
        .map(|entry| entry.worker_id)
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn concurrency_two_with_five_hanging_workers_never_exceeds_two_and_starts_in_order() {
    let mut h = Harness::new().await;
    let created = h.create(hanging_tasks(5), 2).await;
    let ids: Vec<WorkerId> = created.workers.iter().map(|w| w.id).collect();
    assert!(
        created
            .workers
            .iter()
            .all(|w| w.state == WorkerState::Queued)
    );

    h.wait_state(ids[0], WorkerState::Running).await;
    h.wait_state(ids[1], WorkerState::Running).await;
    for id in &ids[2..] {
        assert_eq!(h.row(*id).state, WorkerState::Queued, "waits for a permit");
    }

    // Each cancel frees one slot, which the next worker in written order takes.
    h.orch.cancel(ids[0]).await.expect("cancel running");
    h.wait_state(ids[2], WorkerState::Running).await;
    h.orch.cancel(ids[1]).await.expect("cancel running");
    h.wait_state(ids[3], WorkerState::Running).await;
    h.orch.cancel(ids[2]).await.expect("cancel running");
    h.wait_state(ids[4], WorkerState::Running).await;
    assert_eq!(h.row(ids[3]).state, WorkerState::Running);

    h.orch.cancel(ids[3]).await.expect("cancel running");
    h.orch.cancel(ids[4]).await.expect("cancel running");
    h.wait_all_final(&created).await;

    let log = h.log(created.orchestration.id);
    assert_eq!(max_active(&log), 2, "two at once, never three");
    assert_eq!(start_order(&log), ids, "start order is the written order");
    for id in &ids {
        assert_eq!(h.row(*id).state, WorkerState::Cancelled);
    }
    h.eventually("the orchestration to finish", || {
        h.orchestration(created.orchestration.id)
            .finished_at
            .is_some()
    })
    .await;
    h.registry_is_empty().await;
}

/// With every worker allowed to run at once the runner tasks race to write their `starting`
/// transition; the dispatcher must still commit them in written order.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn start_order_is_the_written_order_even_when_all_workers_start_at_once() {
    let mut h = Harness::new().await;
    for round in 0..6 {
        let created = h.create(hanging_tasks(8), 8).await;
        let ids: Vec<WorkerId> = created.workers.iter().map(|w| w.id).collect();
        for id in &ids {
            h.wait_state(*id, WorkerState::Running).await;
        }
        assert_eq!(
            start_order(&h.log(created.orchestration.id)),
            ids,
            "round {round}"
        );
        for id in &ids {
            h.orch.cancel(*id).await.expect("cancel");
        }
        h.wait_all_final(&created).await;
    }
    h.registry_is_empty().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_default_concurrency_is_four() {
    let mut h = Harness::new().await;
    let mut input = h.input(hanging_tasks(6), 1);
    input.concurrency = None;
    let created = h.orch.create(input).await.expect("created");
    assert_eq!(
        created.orchestration.concurrency,
        h.orch.limits().concurrency.default
    );
    assert_eq!(created.orchestration.concurrency, 4);

    for worker in &created.workers[..4] {
        h.wait_state(worker.id, WorkerState::Running).await;
    }
    for worker in &created.workers[4..] {
        assert_eq!(h.row(worker.id).state, WorkerState::Queued);
    }
    h.orch.shutdown().await;
}

// ---- cancel ---------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn cancelling_a_queued_worker_means_it_never_spawns() {
    let mut h = Harness::new().await;
    let created = h.create(hanging_tasks(3), 1).await;
    let ids: Vec<WorkerId> = created.workers.iter().map(|w| w.id).collect();
    h.wait_state(ids[0], WorkerState::Running).await;

    let row = h.orch.cancel(ids[1]).await.expect("cancel queued");
    assert_eq!(row.state, WorkerState::Cancelled);
    assert!(row.cancel_requested_at.is_some() && row.ended_at.is_some());

    // The worker behind it still gets its turn.
    h.orch.cancel(ids[0]).await.expect("cancel running");
    h.wait_state(ids[2], WorkerState::Running).await;
    h.orch.cancel(ids[2]).await.expect("cancel running");
    h.wait_all_final(&created).await;

    let log = h.log(created.orchestration.id);
    assert_eq!(
        states_of(&log, ids[1]),
        [WorkerState::Queued, WorkerState::Cancelled]
    );
    assert!(
        !was_spawned(&log, ids[1]),
        "a cancelled queued worker never spawns"
    );
    assert!(
        !Path::new(&created.workers[1].worktree_path).exists(),
        "no worktree was created for it"
    );
    assert_eq!(start_order(&log), [ids[0], ids[2]]);
    h.registry_is_empty().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cancelling_a_running_worker_ends_it_cancelled() {
    let mut h = Harness::new().await;
    let created = h.create(hanging_tasks(1), 1).await;
    let id = created.workers[0].id;
    h.wait_state(id, WorkerState::Running).await;
    let pid = h.row(id).pid.expect("a running worker has a pid");

    h.orch.cancel(id).await.expect("cancel running");
    h.wait_final(id).await;

    let row = h.row(id);
    assert_eq!(row.state, WorkerState::Cancelled);
    assert!(row.failure.is_none());
    assert!(!process_exists(pid), "the agent is gone");
    let log = h.log(created.orchestration.id);
    assert!(
        records(&log, id)
            .iter()
            .any(|r| matches!(r, RunnerRecord::CancelRequested))
    );
    h.registry_is_empty().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cancelling_a_final_worker_is_a_conflict_and_an_unknown_one_is_not_found() {
    let mut h = Harness::new().await;
    let created = h
        .create(vec![task("quick", &quick("bash_tool.jsonl"))], 1)
        .await;
    let id = created.workers[0].id;
    h.wait_final(id).await;
    h.registry_is_empty().await;

    let error = h.orch.cancel(id).await.expect_err("already final");
    assert!(
        matches!(error, OrchestratorError::Conflict { worker_id, state } if worker_id == id && state == WorkerState::Succeeded),
        "{error:?}"
    );
    // A second cancel of a cancelled worker is a conflict too.
    let created = h.create(hanging_tasks(1), 1).await;
    let id = created.workers[0].id;
    h.wait_state(id, WorkerState::Running).await;
    h.orch.cancel(id).await.expect("first cancel");
    h.wait_final(id).await;
    h.registry_is_empty().await;
    assert!(matches!(
        h.orch.cancel(id).await,
        Err(OrchestratorError::Conflict {
            state: WorkerState::Cancelled,
            ..
        })
    ));

    let unknown = WorkerId::new();
    assert!(matches!(
        h.orch.cancel(unknown).await,
        Err(OrchestratorError::WorkerNotFound(found)) if found == unknown
    ));
}

/// The hammer for the cancel-versus-dispatch race. With concurrency 1 a blocker runs and a
/// racer waits behind it. The blocker is cancelled and, the moment its end is committed (about
/// when the dispatcher gets the freed permit), the racer is cancelled too. Either the cancel
/// wins the claim (`queued -> cancelled`, never spawned) or the dispatcher does (the worker
/// starts and the stop signal ends it). Whatever happens, a cancelled racer must not be
/// spawned after its cancellation, must end cancelled, and nothing may leak.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_cancel_racing_the_dispatcher_never_spawns_a_cancelled_worker() {
    const PAIRS: usize = 200;
    let mut h = Harness::with(|config| config.limits.tasks_max = PAIRS * 2).await;
    let created = h.create(hanging_tasks(PAIRS * 2), 1).await;
    let ids: Vec<WorkerId> = created.workers.iter().map(|w| w.id).collect();

    for (pair, ids) in ids.chunks(2).enumerate() {
        let (blocker, racer) = (ids[0], ids[1]);
        h.wait_state(blocker, WorkerState::Running).await;
        h.orch.cancel(blocker).await.expect("cancel the blocker");
        h.wait_final(blocker).await;
        // Jitter, not synchronization: sweeps the cancel across the moment the dispatcher takes
        // the freed permit.
        let jitter = Duration::from_micros(u64::try_from(pair).expect("small") * 53 % 1500);
        let spin = Instant::now();
        while spin.elapsed() < jitter {
            std::hint::spin_loop();
        }
        h.orch.cancel(racer).await.expect("cancel the racer");
        h.wait_final(racer).await;
    }

    let log = h.log(created.orchestration.id);
    let (mut won_by_cancel, mut won_by_dispatcher) = (0, 0);
    for racer in ids.chunks(2).map(|pair| pair[1]) {
        assert_eq!(h.row(racer).state, WorkerState::Cancelled);
        let states = states_of(&log, racer);
        let cancelled_at = log
            .iter()
            .find(|entry| {
                entry.worker_id == racer
                    && matches!(
                        entry.body,
                        EntryBody::Runner {
                            record: RunnerRecord::StateChanged {
                                state: WorkerState::Cancelled,
                                ..
                            }
                        }
                    )
            })
            .map(|entry| entry.id)
            .expect("a cancelled entry");
        if states == [WorkerState::Queued, WorkerState::Cancelled] {
            won_by_cancel += 1;
            assert!(
                !was_spawned(&log, racer),
                "cancelled while queued, so never spawned"
            );
        } else {
            won_by_dispatcher += 1;
            assert_eq!(states.first(), Some(&WorkerState::Queued));
            assert_eq!(states.get(1), Some(&WorkerState::Starting), "{states:?}");
            assert_eq!(states.last(), Some(&WorkerState::Cancelled));
        }
        // Nothing happens to the worker after its cancellation was committed.
        assert!(
            log.iter()
                .filter(|entry| entry.worker_id == racer && entry.id > cancelled_at)
                .all(|entry| matches!(
                    entry.body,
                    EntryBody::Runner {
                        record: RunnerRecord::Exited { .. }
                            | RunnerRecord::ChangedFiles { .. }
                            | RunnerRecord::ChangedFilesError { .. }
                            | RunnerRecord::Stderr { .. }
                    }
                )),
            "a record after the cancellation that is not part of winding down"
        );
    }
    eprintln!(
        "race outcomes over {PAIRS} pairs: cancel won {won_by_cancel}, dispatcher won {won_by_dispatcher}"
    );
    assert_eq!(won_by_cancel + won_by_dispatcher, PAIRS);
    assert_eq!(max_active(&log), 1);
    h.eventually("the orchestration to finish", || {
        h.orchestration(created.orchestration.id)
            .finished_at
            .is_some()
    })
    .await;
    h.registry_is_empty().await;
}

// ---- repository watcher ---------------------------------------------------------------------

async fn assert_repo_missing_failure(h: &mut Harness, break_repo: impl FnOnce(&Path)) {
    let created = h.create(hanging_tasks(3), 1).await;
    let ids: Vec<WorkerId> = created.workers.iter().map(|w| w.id).collect();
    h.wait_state(ids[0], WorkerState::Running).await;

    break_repo(h.repo.path());
    h.wait_all_final(&created).await;

    let log = h.log(created.orchestration.id);
    for id in &ids {
        let row = h.row(*id);
        assert_eq!(row.state, WorkerState::Failed);
        assert_eq!(
            row.failure.as_ref().map(|f| f.reason),
            Some(WorkerFailureReason::RepoMissing)
        );
        assert_eq!(final_reason(&log, *id), repo_missing());
    }
    assert!(
        !was_spawned(&log, ids[1]) && !was_spawned(&log, ids[2]),
        "queued ones never spawn"
    );
    assert_eq!(
        states_of(&log, ids[1]),
        [WorkerState::Queued, WorkerState::Failed]
    );
    h.eventually("the orchestration to finish", || {
        h.orchestration(created.orchestration.id)
            .finished_at
            .is_some()
    })
    .await;
    h.registry_is_empty().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_repository_fails_running_and_queued_workers_with_repo_missing() {
    let mut h = Harness::new().await;
    assert_repo_missing_failure(&mut h, |repo| {
        std::fs::remove_dir_all(repo).expect("delete the repository");
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_removed_git_directory_counts_as_a_missing_repository() {
    let mut h = Harness::new().await;
    assert_repo_missing_failure(&mut h, |repo| {
        std::fs::remove_dir_all(repo.join(".git")).expect("delete .git");
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_present_repository_leaves_the_workers_alone_and_the_watcher_ends_with_the_orchestration()
{
    let mut h = Harness::with(|config| config.watcher_interval = Duration::from_millis(10)).await;
    let created = h.create(hanging_tasks(1), 1).await;
    let id = created.workers[0].id;
    h.wait_state(id, WorkerState::Running).await;
    // Many watcher rounds pass with the repository in place.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(h.row(id).state, WorkerState::Running);

    let watcher = h
        .orch
        .inner
        .registry()
        .entry_mut(created.orchestration.id)
        .and_then(|entry| entry.watcher.take())
        .expect("a watcher while workers are active");
    h.orch.cancel(id).await.expect("cancel");
    h.wait_final(id).await;
    tokio::time::timeout(WAIT, watcher)
        .await
        .expect("the watcher ends once no worker is active")
        .expect("the watcher does not panic");
    h.registry_is_empty().await;
}

#[test]
fn a_dotgit_file_counts_as_present() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    runtime.block_on(async {
        let dir = tempfile::tempdir().expect("dir");
        assert!(!dispatch::repo_present(&dir.path().join("nope")).await);
        assert!(!dispatch::repo_present(dir.path()).await, "no .git");
        std::fs::write(dir.path().join(".git"), "gitdir: /elsewhere\n").expect("write");
        assert!(
            dispatch::repo_present(dir.path()).await,
            "a linked worktree has a .git file"
        );
    });
}

// ---- base commit and the user's checkout ---------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn the_base_commit_stays_fixed_when_the_user_commits_mid_run() {
    let mut h = Harness::new().await;
    let base = h.repo.git(&["rev-parse", "HEAD"]).trim().to_owned();
    let created = h.create(hanging_tasks(2), 1).await;
    assert_eq!(created.orchestration.base_commit, base);
    assert_eq!(created.orchestration.base_ref.as_deref(), Some("main"));
    let ids: Vec<WorkerId> = created.workers.iter().map(|w| w.id).collect();
    h.wait_state(ids[0], WorkerState::Running).await;

    user_commit(&h.repo, "the user keeps working");
    let moved = h.repo.git(&["rev-parse", "HEAD"]).trim().to_owned();
    assert_ne!(moved, base);
    let index_before = h.repo.git(&["ls-files", "-s"]);

    // The second worker starts only now, after HEAD moved.
    h.orch.cancel(ids[0]).await.expect("cancel");
    h.wait_state(ids[1], WorkerState::Running).await;

    let branch = &created.workers[1].branch;
    assert_eq!(
        h.repo.git(&["rev-parse", branch]).trim(),
        base,
        "branches from the base commit"
    );
    assert_eq!(h.orchestration(created.orchestration.id).base_commit, base);
    assert_eq!(
        h.repo.git(&["rev-parse", "HEAD"]).trim(),
        moved,
        "the user's branch is theirs"
    );
    assert_eq!(
        h.repo.git(&["symbolic-ref", "--short", "HEAD"]).trim(),
        "main"
    );
    assert_eq!(h.repo.git(&["ls-files", "-s"]), index_before);
    assert!(h.repo.git(&["status", "--porcelain"]).is_empty());

    h.orch.cancel(ids[1]).await.expect("cancel");
    h.wait_all_final(&created).await;
    assert!(h.repo.git(&["status", "--porcelain"]).is_empty());
}

// ---- validation -----------------------------------------------------------------------------

fn valid_input() -> NewOrchestration {
    NewOrchestration {
        goal: "goal".into(),
        repo_path: "/repo".into(),
        tasks: vec![NewTask {
            title: "one".into(),
            brief: "do it".into(),
        }],
        concurrency: None,
        model: None,
        allowed_commands: Vec::new(),
        bypass_permissions: false,
        confirm_dirty: false,
    }
}

fn problems(input: &NewOrchestration) -> Vec<String> {
    validate(input, &Limits::default())
        .into_iter()
        .map(|error| error.field)
        .collect()
}

fn with_tasks(titles_and_briefs: &[(&str, &str)]) -> NewOrchestration {
    NewOrchestration {
        tasks: titles_and_briefs
            .iter()
            .map(|(title, brief)| NewTask {
                title: (*title).into(),
                brief: (*brief).into(),
            })
            .collect(),
        ..valid_input()
    }
}

#[test]
fn a_valid_input_has_no_problems() {
    assert!(problems(&valid_input()).is_empty());
    let mut full = valid_input();
    full.concurrency = Some(8);
    full.model = Some("haiku".into());
    full.allowed_commands = vec!["npm test".into(), "cargo test".into()];
    assert!(problems(&full).is_empty());
}

#[test]
fn the_goal_must_be_present_and_within_the_limit() {
    for goal in ["", "   \n\t "] {
        let input = NewOrchestration {
            goal: goal.into(),
            ..valid_input()
        };
        assert_eq!(problems(&input), ["goal"]);
    }
    let at_limit = NewOrchestration {
        goal: "g".repeat(4000),
        ..valid_input()
    };
    assert!(problems(&at_limit).is_empty());
    let over = NewOrchestration {
        goal: "g".repeat(4001),
        ..valid_input()
    };
    assert_eq!(problems(&over), ["goal"]);
    // Characters, not bytes.
    let wide = NewOrchestration {
        goal: "é".repeat(4000),
        ..valid_input()
    };
    assert!(problems(&wide).is_empty());
}

#[test]
fn the_repository_path_must_not_be_blank() {
    for path in ["", "  "] {
        let input = NewOrchestration {
            repo_path: path.into(),
            ..valid_input()
        };
        assert_eq!(problems(&input), ["repo_path"]);
    }
}

#[test]
fn the_number_of_tasks_is_bounded() {
    let none = NewOrchestration {
        tasks: Vec::new(),
        ..valid_input()
    };
    assert_eq!(problems(&none), ["tasks"]);

    let many = |count: usize| NewOrchestration {
        tasks: (0..count)
            .map(|i| NewTask {
                title: format!("t{i}"),
                brief: "b".into(),
            })
            .collect(),
        ..valid_input()
    };
    assert!(problems(&many(50)).is_empty());
    assert_eq!(problems(&many(51)), ["tasks"]);
}

#[test]
fn titles_are_present_short_and_unique_after_trimming() {
    assert_eq!(
        problems(&with_tasks(&[("", "b"), ("  ", "b")])),
        ["tasks[0].title", "tasks[1].title"]
    );
    assert!(problems(&with_tasks(&[(&"t".repeat(120), "b")])).is_empty());
    assert_eq!(
        problems(&with_tasks(&[(&"t".repeat(121), "b")])),
        ["tasks[0].title"]
    );

    let errors = validate(
        &with_tasks(&[("A", "b"), ("B", "b"), (" A ", "b")]),
        &Limits::default(),
    );
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].field, "tasks[2].title");
    assert!(
        errors[0].message.contains("tasks[0]"),
        "{}",
        errors[0].message
    );

    // Exact match after trim: a different case is a different title.
    assert!(problems(&with_tasks(&[("fix", "b"), ("Fix", "b")])).is_empty());
}

#[test]
fn briefs_are_present_and_within_the_limit() {
    assert_eq!(
        problems(&with_tasks(&[("a", ""), ("b", " \n ")])),
        ["tasks[0].brief", "tasks[1].brief"]
    );
    assert!(problems(&with_tasks(&[("a", &"b".repeat(100_000))])).is_empty());
    assert_eq!(
        problems(&with_tasks(&[("a", &"b".repeat(100_001))])),
        ["tasks[0].brief"]
    );
}

#[test]
fn concurrency_is_one_to_eight() {
    for (concurrency, ok) in [
        (0, false),
        (1, true),
        (4, true),
        (8, true),
        (9, false),
        (255, false),
    ] {
        let input = NewOrchestration {
            concurrency: Some(concurrency),
            ..valid_input()
        };
        assert_eq!(problems(&input).is_empty(), ok, "concurrency {concurrency}");
        if !ok {
            assert_eq!(problems(&input), ["concurrency"]);
        }
    }
}

#[test]
fn a_model_must_not_be_blank_when_set() {
    for model in ["", "   "] {
        let input = NewOrchestration {
            model: Some(model.into()),
            ..valid_input()
        };
        assert_eq!(problems(&input), ["model"]);
    }
    let input = NewOrchestration {
        model: Some("claude-haiku-4-5".into()),
        ..valid_input()
    };
    assert!(problems(&input).is_empty());
}

#[test]
fn the_allowlist_follows_the_limits_and_the_launch_rules() {
    let list = |entries: &[&str]| NewOrchestration {
        allowed_commands: entries.iter().map(|e| (*e).to_owned()).collect(),
        ..valid_input()
    };
    // The launch request's own rules: empty, parenthesis, control character, duplicate.
    assert_eq!(
        problems(&list(&[
            "",
            "a(b",
            "x\ny",
            "npm test",
            "npm test",
            " npm test "
        ])),
        [
            "allowed_commands[0]",
            "allowed_commands[1]",
            "allowed_commands[2]",
            "allowed_commands[4]",
            "allowed_commands[5]",
        ]
    );
    // Length: 200 characters are fine, 201 are not.
    assert!(problems(&list(&[&"c".repeat(200)])).is_empty());
    assert_eq!(
        problems(&list(&[&"c".repeat(201)])),
        ["allowed_commands[0]"]
    );
    // Count: 50 entries are fine, 51 are not.
    let entries: Vec<String> = (0..51).map(|i| format!("cmd{i}")).collect();
    let refs = |n: usize| entries[..n].iter().map(String::as_str).collect::<Vec<_>>();
    assert!(problems(&list(&refs(50))).is_empty());
    assert_eq!(problems(&list(&refs(51))), ["allowed_commands"]);
}

#[test]
fn several_problems_are_reported_together_with_their_field_paths() {
    let input = NewOrchestration {
        goal: " ".into(),
        repo_path: String::new(),
        tasks: vec![
            NewTask {
                title: "ok".into(),
                brief: "fine".into(),
            },
            NewTask {
                title: "ok".into(),
                brief: String::new(),
            },
            NewTask {
                title: String::new(),
                brief: "fine".into(),
            },
        ],
        concurrency: Some(0),
        model: Some(" ".into()),
        allowed_commands: vec!["bad(".into()],
        bypass_permissions: false,
        confirm_dirty: false,
    };

    assert_eq!(
        problems(&input),
        [
            "goal",
            "repo_path",
            "tasks[1].title",
            "tasks[1].brief",
            "tasks[2].title",
            "concurrency",
            "model",
            "allowed_commands[0]",
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn invalid_input_is_refused_before_anything_touches_git_or_the_store() {
    let h = Harness::new().await;
    let mut input = h.input(vec![task("", &hang()), task("", &hang())], 9);
    input.goal.clear();
    // Not even a repository: validation comes first, so this is not a repository error.
    input.repo_path = "/does/not/exist".into();

    let error = h.orch.create(input).await.expect_err("invalid");

    let OrchestratorError::InvalidInput(fields) = error else {
        panic!("expected invalid input, got {error:?}");
    };
    assert!(fields.len() >= 4);
    assert_eq!(
        read::max_event_id(&h.conn).expect("cursor"),
        0,
        "nothing was written"
    );
    assert!(!h.data.path().join("worktrees").exists());
}

// ---- repository errors and the dirty tree -------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn repository_errors_are_typed() {
    let h = Harness::new().await;
    let attempt = |path: PathBuf| {
        let mut input = h.input(hanging_tasks(1), 1);
        input.repo_path = path.display().to_string();
        h.orch.create(input)
    };

    let missing = h.data.path().join("no-such-directory");
    assert!(matches!(
        attempt(missing.clone()).await,
        Err(OrchestratorError::RepoNotFound { path }) if path == missing
    ));

    let plain = tempfile::tempdir().expect("dir");
    assert!(matches!(
        attempt(plain.path().to_owned()).await,
        Err(OrchestratorError::RepoNotGit { .. })
    ));

    let bare = tempfile::tempdir().expect("dir");
    let git = |dir: &Path, args: &[&str]| {
        let status = Command::new("git")
            .args(args)
            .current_dir(dir)
            .status()
            .expect("git");
        assert!(status.success());
    };
    git(bare.path(), &["init", "--quiet", "--bare"]);
    assert!(matches!(
        attempt(bare.path().to_owned()).await,
        Err(OrchestratorError::RepoBare { .. })
    ));

    let empty = tempfile::tempdir().expect("dir");
    git(empty.path(), &["init", "--quiet", "--initial-branch=main"]);
    assert!(matches!(
        attempt(empty.path().to_owned()).await,
        Err(OrchestratorError::RepoNoCommits { .. })
    ));

    assert_eq!(
        read::max_event_id(&h.conn).expect("cursor"),
        0,
        "no refusal wrote anything"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn preflight_reports_head_and_the_first_fifty_dirty_paths() {
    let h = Harness::new().await;
    let clean = h
        .orch
        .preflight_repository(h.repo.path())
        .await
        .expect("preflight");
    assert_eq!(clean.head_commit, h.repo.git(&["rev-parse", "HEAD"]).trim());
    assert_eq!(clean.head_ref.as_deref(), Some("main"));
    assert_eq!(clean.dirty_count, 0);
    assert!(clean.dirty_paths.is_empty());
    assert_eq!(
        clean.repo_root.canonicalize().expect("canonical"),
        h.repo.path().canonicalize().expect("canonical")
    );

    for i in 0..60 {
        std::fs::write(h.repo.path().join(format!("scratch-{i:02}.txt")), "x").expect("write");
    }
    let sub = h.repo.path().join("sub");
    std::fs::create_dir(&sub).expect("mkdir");
    let dirty = h
        .orch
        .preflight_repository(&sub)
        .await
        .expect("preflight from a subdirectory");
    assert_eq!(
        dirty.repo_root, clean.repo_root,
        "the root, not the subdirectory"
    );
    assert_eq!(dirty.dirty_count, 60);
    assert_eq!(dirty.dirty_paths.len(), 50);

    assert!(matches!(
        h.orch.preflight_repository(Path::new("")).await,
        Err(OrchestratorError::RepoNotFound { .. })
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dirty_tree_is_refused_without_confirmation_and_accepted_with_it() {
    let mut h = Harness::new().await;
    std::fs::write(h.repo.path().join("scratch.txt"), "unsaved work").expect("write");
    std::fs::write(h.repo.path().join("README.md"), "# edited\n").expect("write");

    let error = h
        .orch
        .create(h.input(vec![task("quick", &quick("bash_tool.jsonl"))], 1))
        .await
        .expect_err("dirty");
    let OrchestratorError::DirtyTreeUnconfirmed {
        dirty_count,
        dirty_paths,
    } = error
    else {
        panic!("expected the dirty error, got {error:?}");
    };
    assert_eq!(dirty_count, 2);
    assert!(dirty_paths.contains(&"scratch.txt".to_owned()));
    assert!(dirty_paths.contains(&"README.md".to_owned()));
    assert_eq!(
        read::max_event_id(&h.conn).expect("cursor"),
        0,
        "nothing was written"
    );

    let mut input = h.input(vec![task("quick", &quick("bash_tool.jsonl"))], 1);
    input.confirm_dirty = true;
    let created = h.orch.create(input).await.expect("confirmed");
    assert!(created.orchestration.dirty_at_start);
    assert!(h.orchestration(created.orchestration.id).dirty_at_start);
    h.wait_all_final(&created).await;
    assert_eq!(h.row(created.workers[0].id).state, WorkerState::Succeeded);
    // The user's uncommitted work is untouched.
    assert_eq!(
        std::fs::read_to_string(h.repo.path().join("scratch.txt")).expect("read"),
        "unsaved work"
    );
    assert_eq!(
        std::fs::read_to_string(h.repo.path().join("README.md")).expect("read"),
        "# edited\n"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_clean_tree_is_not_dirty_at_start() {
    let mut h = Harness::new().await;
    let created = h
        .create(vec![task("quick", &quick("bash_tool.jsonl"))], 1)
        .await;
    assert!(!created.orchestration.dirty_at_start);
    h.wait_all_final(&created).await;
}

// ---- what create stores ---------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn slugs_branches_and_worktree_paths_follow_slug_rs_including_duplicates() {
    let mut h = Harness::new().await;
    let quick_task = quick("bash_tool.jsonl");
    let mut input = h.input(
        vec![
            task("  Fix the bug  ", &quick_task),
            task("Fix the bug!", &quick_task),
            task("Fix the bug?", &quick_task),
            task("日本語のタイトル", &quick_task),
        ],
        2,
    );
    input.goal = "  trimmed goal \n".into();
    input.model = Some(" haiku ".into());
    input.allowed_commands = vec!["npm test".into()];
    input.bypass_permissions = true;
    let created = h.orch.create(input).await.expect("created");

    let orchestration = &created.orchestration;
    let short = orchestration.id.short();
    assert_eq!(orchestration.short_id, short);
    assert_eq!(orchestration.goal, "trimmed goal");
    assert_eq!(orchestration.model.as_deref(), Some("haiku"));
    assert_eq!(
        orchestration.permission_mode,
        PermissionMode::BypassPermissions
    );
    assert_eq!(orchestration.allowed_commands, ["npm test"]);
    assert_eq!(orchestration.provider, "claude_code");
    assert_eq!(
        PathBuf::from(&orchestration.repo_path)
            .canonicalize()
            .expect("canonical"),
        h.repo.path().canonicalize().expect("canonical")
    );

    let slugs = ["fix-the-bug", "fix-the-bug-2", "fix-the-bug-3", "task"];
    assert_eq!(
        created
            .tasks
            .iter()
            .map(|t| t.slug.as_str())
            .collect::<Vec<_>>(),
        slugs
    );
    assert_eq!(
        created.tasks[0].title, "Fix the bug",
        "titles are stored trimmed"
    );
    for (index, slug) in slugs.iter().enumerate() {
        let worker = &created.workers[index];
        assert_eq!(
            created.tasks[index].position,
            u32::try_from(index).expect("small")
        );
        assert_eq!(worker.task_id, Some(created.tasks[index].id));
        assert_eq!(worker.branch, format!("orquestra/{short}/{slug}"));
        assert_eq!(
            PathBuf::from(&worker.worktree_path),
            h.orch.data_dir().join("worktrees").join(&short).join(slug)
        );
        assert_eq!(worker.state, WorkerState::Queued);
        assert_eq!(worker.model.as_deref(), Some("haiku"));
    }

    h.wait_all_final(&created).await;
    let branches = h.repo.git(&[
        "branch",
        "--list",
        "orquestra/*",
        "--format=%(refname:short)",
    ]);
    for slug in slugs {
        assert!(
            branches
                .lines()
                .any(|b| b == format!("orquestra/{short}/{slug}")),
            "{branches}"
        );
        assert!(
            h.orch
                .data_dir()
                .join("worktrees")
                .join(&short)
                .join(slug)
                .is_dir()
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn workers_are_launched_with_the_orchestrations_settings() {
    let mut h = Harness::new().await;
    let echo = json!({ "fixture": claude_fixture("bash_tool.jsonl"), "echo_invocation": true });
    let mut input = h.input(vec![task("echo", &echo)], 1);
    input.model = Some("haiku".into());
    input.allowed_commands = vec!["npm test".into(), "cargo test".into()];
    input.bypass_permissions = true;
    let created = h.orch.create(input).await.expect("created");
    h.wait_all_final(&created).await;

    let log = h.log(created.orchestration.id);
    let invocation = records(&log, created.workers[0].id)
        .into_iter()
        .find_map(|record| match record {
            RunnerRecord::Stderr { text } => text
                .strip_prefix("fake-agent-invocation ")
                .map(str::to_owned),
            _ => None,
        })
        .expect("the invocation echo");
    let args: Value = serde_json::from_str(&invocation).expect("json");
    let args: Vec<String> = args["args"]
        .as_array()
        .expect("args")
        .iter()
        .map(|a| a.as_str().expect("string").to_owned())
        .collect();
    let has = |wanted: &str| args.iter().any(|arg| arg == wanted);
    assert!(
        has("--permission-mode=bypassPermissions")
            || args
                .windows(2)
                .any(|w| w[0] == "--permission-mode" && w[1] == "bypassPermissions"),
        "{args:?}"
    );
    assert!(has("--allowedTools=Bash(npm test *)"), "{args:?}");
    assert!(has("--allowedTools=Bash(cargo test *)"), "{args:?}");
    assert!(args.iter().any(|a| a.contains("haiku")), "{args:?}");
    assert!(
        args.iter().any(|a| a.contains("--strict-mcp-config")),
        "{args:?}"
    );
}

// ---- a worker task that panics --------------------------------------------------------------

/// An adapter whose launch panics, to see what the dispatcher makes of a crashed runner task.
struct PanickingAdapter;

impl AgentAdapter for PanickingAdapter {
    fn provider(&self) -> Provider {
        Provider::ClaudeCode
    }

    fn launch_spec(&self, _request: &LaunchRequest) -> Result<LaunchSpec, LaunchError> {
        panic!("the adapter blew up (expected by the test)");
    }

    fn parser(&self) -> Box<dyn StreamParser> {
        unreachable!("never launched")
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_panicking_worker_task_fails_that_worker_and_frees_its_permit() {
    let data = tempfile::tempdir().expect("data");
    let orch = Orchestrator::open_with_adapter(
        config(data.path()),
        Handle::current(),
        Arc::new(PanickingAdapter),
    )
    .await
    .expect("opens");
    let conn = orch.reader().expect("reader");
    let mut h = Harness {
        data,
        repo: temp_repo(),
        rx: orch.subscribe().expect("subscribe"),
        orch,
        conn,
    };
    // One permit: the second worker can only run if the first one's permit was released.
    let created = h.create(hanging_tasks(2), 1).await;
    h.wait_all_final(&created).await;

    let log = h.log(created.orchestration.id);
    for worker in &created.workers {
        let row = h.row(worker.id);
        assert_eq!(row.state, WorkerState::Failed);
        assert_eq!(
            row.failure.as_ref().map(|f| f.reason),
            Some(WorkerFailureReason::Internal)
        );
        assert!(records(&log, worker.id).iter().any(
            |r| matches!(r, RunnerRecord::InternalError { message } if message.contains("panicked"))
        ));
        assert_eq!(
            states_of(&log, worker.id),
            [
                WorkerState::Queued,
                WorkerState::Starting,
                WorkerState::Failed
            ]
        );
    }
    h.eventually("the orchestration to finish", || {
        h.orchestration(created.orchestration.id)
            .finished_at
            .is_some()
    })
    .await;
    h.registry_is_empty().await;
}

// ---- end to end ----------------------------------------------------------------------------

fn fixture_result(name: &str) -> crate::event::RunResult {
    let mut parser = ClaudeCodeAdapter::new().parser();
    std::fs::read_to_string(claude_fixture(name))
        .expect("fixture")
        .lines()
        .filter(|line| !line.is_empty())
        .flat_map(|line| parser.parse_line(line).expect("fixture line parses"))
        .find_map(|event| match event {
            AgentEvent::Completed(result) => Some(result),
            _ => None,
        })
        .expect("a result")
}

#[tokio::test(flavor = "multi_thread")]
async fn two_workers_replaying_real_fixtures_both_succeed_with_files_and_totals() {
    let mut h = Harness::new().await;
    let mut write_edit = quick("write_edit.jsonl");
    write_edit["write_files"] = json!([{ "path": "from-a.txt", "content": "a" }]);
    let mut bash = quick("bash_tool.jsonl");
    bash["write_files"] = json!([{ "path": "from-b.txt", "content": "b" }]);
    let created = h
        .create(
            vec![task("write and edit", &write_edit), task("bash", &bash)],
            2,
        )
        .await;
    h.wait_all_final(&created).await;

    let expected = [
        fixture_result("write_edit.jsonl"),
        fixture_result("bash_tool.jsonl"),
    ];
    let files = ["from-a.txt", "from-b.txt"];
    let mut total_cost = 0.0;
    for ((worker, expected), file) in created.workers.iter().zip(&expected).zip(files) {
        let row = h.row(worker.id);
        assert_eq!(row.state, WorkerState::Succeeded);
        assert!(row.failure.is_none());
        assert_eq!(row.usage, expected.usage, "the provider's totals");
        assert!(row.usage_final && row.cost_final);
        assert_eq!(row.cost_usd, expected.cost_usd);
        total_cost += expected.cost_usd.unwrap_or_default();
        let changed = row.changed_files.expect("changed files are recorded");
        assert!(
            changed
                .iter()
                .any(|f| f.path == file && f.status == ChangedFileStatus::Added),
            "{changed:?}"
        );
        assert_eq!(
            states_of(&h.log(created.orchestration.id), worker.id),
            [
                WorkerState::Queued,
                WorkerState::Starting,
                WorkerState::Running,
                WorkerState::Succeeded
            ]
        );
    }
    assert!(total_cost > 0.0, "the fixtures report a cost");
    let finished = h.orchestration(created.orchestration.id);
    assert!(finished.finished_at.is_some());
    h.registry_is_empty().await;
    assert!(h.repo.git(&["status", "--porcelain"]).is_empty());
}

// ---- recovery -------------------------------------------------------------------------------

struct SeedWorker {
    title: &'static str,
    worktree: PathBuf,
    /// The transitions to apply after `queued`, with the patch of each.
    steps: Vec<(WorkerState, WorkerPatch)>,
}

fn step(state: WorkerState) -> (WorkerState, WorkerPatch) {
    (state, WorkerPatch::default())
}

fn running_with_pid(pid: u32) -> Vec<(WorkerState, WorkerPatch)> {
    vec![
        step(WorkerState::Starting),
        (
            WorkerState::Running,
            WorkerPatch {
                pid: Some(pid),
                started_at: Some(1),
                ..WorkerPatch::default()
            },
        ),
    ]
}

/// Writes an orchestration straight through a store and drops the store without any
/// recovery or orchestrator, which is what a crash leaves behind.
async fn seed(
    data: &Path,
    repo: &Path,
    workers: Vec<SeedWorker>,
) -> (OrchestrationId, Vec<WorkerId>) {
    let store = Store::open(
        data,
        StoreConfig {
            batch_window: Duration::from_millis(2),
            ..StoreConfig::default()
        },
    )
    .expect("store opens");
    let tx = store.sender();
    let id = OrchestrationId::new();
    let orchestration = OrchestrationInsert {
        id,
        short_id: id.short(),
        goal: "seeded".into(),
        repo_path: repo.display().to_string(),
        base_commit: "0".repeat(40),
        base_ref: None,
        dirty_at_start: false,
        provider: PROVIDER.into(),
        model: None,
        concurrency: 2,
        permission_mode: PermissionMode::AcceptEdits,
        allowed_commands: Vec::new(),
        created_at: 1,
        leader: None,
    };
    let mut tasks = Vec::new();
    let mut inserts = Vec::new();
    for (position, worker) in workers.iter().enumerate() {
        let task_id = TaskId::new();
        tasks.push(TaskRow::manual(
            task_id,
            &orchestration,
            u32::try_from(position).expect("small"),
            worker.title.into(),
            format!("seed-{position}"),
            "brief".into(),
        ));
        inserts.push(WorkerInsert {
            id: WorkerId::new(),
            orchestration_id: id,
            task_id: Some(task_id),
            role: WorkerRole::Worker,
            provider: PROVIDER.into(),
            model: None,
            branch: format!("orquestra/seed/seed-{position}"),
            worktree_path: worker.worktree.display().to_string(),
            created_at: 1,
            attempt: 1,
            base_commit: Some(orchestration.base_commit.clone()),
        });
    }
    let worker_ids: Vec<WorkerId> = inserts.iter().map(|w| w.id).collect();
    let (ack, answer) = oneshot::channel();
    tx.send(WriteMsg::CreateOrchestration {
        orchestration,
        tasks,
        workers: inserts,
        ack,
    })
    .await
    .expect("writer runs");
    answer.await.expect("answer").expect("created");
    for (worker, id) in workers.into_iter().zip(&worker_ids) {
        for (state, patch) in worker.steps {
            let (ack, answer) = oneshot::channel();
            tx.send(WriteMsg::Transition {
                worker_id: *id,
                to: state,
                reason: None,
                message: None,
                patch,
                ack: Some(ack),
            })
            .await
            .expect("writer runs");
            answer.await.expect("answer").expect("transition");
        }
    }
    drop(tx);
    drop(store);
    (id, worker_ids)
}

fn read_all(data: &Path) -> (Vec<LogEntry>, Connection) {
    let db = data.join("orquestra.sqlite3");
    let conn =
        Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).expect("open");
    let entries = read::entries_after(&conn, 0, None, 1_000_000).expect("log");
    (entries, conn)
}

#[tokio::test(flavor = "multi_thread")]
async fn recovery_interrupts_active_workers_and_keeps_everything_recorded_before() {
    let data = tempfile::tempdir().expect("data");
    let repo = temp_repo();
    let wt = |name: &str| data.path().join("worktrees").join(name);
    let (first, first_workers) = seed(
        data.path(),
        repo.path(),
        vec![
            SeedWorker {
                title: "running",
                worktree: wt("a"),
                steps: vec![step(WorkerState::Starting), step(WorkerState::Running)],
            },
            SeedWorker {
                title: "queued",
                worktree: wt("b"),
                steps: vec![],
            },
            SeedWorker {
                title: "starting",
                worktree: wt("c"),
                steps: vec![step(WorkerState::Starting)],
            },
            SeedWorker {
                title: "done",
                worktree: wt("d"),
                steps: vec![
                    step(WorkerState::Starting),
                    step(WorkerState::Running),
                    step(WorkerState::Succeeded),
                ],
            },
        ],
    )
    .await;
    let (second, second_workers) = seed(
        data.path(),
        repo.path(),
        vec![SeedWorker {
            title: "failed long ago",
            worktree: wt("e"),
            steps: vec![step(WorkerState::Starting), step(WorkerState::Failed)],
        }],
    )
    .await;
    let (before, _) = read_all(data.path());
    let (_, conn) = read_all(data.path());
    let second_before = read::orchestration(&conn, second).expect("q").expect("row");
    let done_before = read::worker(&conn, first_workers[3])
        .expect("q")
        .expect("row");
    assert!(
        read::orchestration(&conn, first)
            .expect("q")
            .expect("row")
            .finished_at
            .is_none()
    );
    drop(conn);

    let orch = Orchestrator::open(config(data.path()), Handle::current())
        .await
        .expect("opens");
    let conn = orch.reader().expect("reader");

    assert_eq!(
        orch.recovery().interrupted,
        [first_workers[0], first_workers[1], first_workers[2]]
    );
    assert!(orch.recovery().terminated.is_empty() && orch.recovery().unverified.is_empty());
    for (index, id) in first_workers.iter().take(3).enumerate() {
        let row = read::worker(&conn, *id).expect("q").expect("row");
        assert_eq!(row.state, WorkerState::Interrupted, "worker {index}");
        assert!(row.ended_at.is_some());
        assert!(row.failure.is_none(), "interrupted is not a failure");
    }
    assert_eq!(
        read::worker(&conn, first_workers[3])
            .expect("q")
            .expect("row"),
        done_before
    );
    assert!(
        read::orchestration(&conn, first)
            .expect("q")
            .expect("row")
            .finished_at
            .is_some()
    );
    assert_eq!(
        read::orchestration(&conn, second).expect("q").expect("row"),
        second_before
    );
    assert_eq!(state_of(&conn, second_workers[0]), WorkerState::Failed);

    let after = read::entries_after(&conn, 0, None, 1_000_000).expect("log");
    assert_eq!(
        after[..before.len()],
        before[..],
        "earlier entries are unchanged"
    );
    let added = &after[before.len()..];
    assert_eq!(
        added.len(),
        3,
        "one state_changed entry per interrupted worker"
    );
    for entry in added {
        assert!(matches!(
            &entry.body,
            EntryBody::Runner { record: RunnerRecord::StateChanged { state: WorkerState::Interrupted, reason, .. } }
                if *reason == app_closed()
        ));
    }

    // Recovery is idempotent: a second start finds nothing to do.
    orch.shutdown().await;
    let orch = reopen(data.path()).await;
    assert!(orch.recovery().interrupted.is_empty());
    let conn = orch.reader().expect("reader");
    assert_eq!(
        read::entries_after(&conn, 0, None, 1_000_000)
            .expect("log")
            .len(),
        after.len()
    );
    orch.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_orchestrator_cannot_open_a_data_directory_in_use() {
    let h = Harness::new().await;
    let error = Orchestrator::open(config(h.data.path()), Handle::current())
        .await
        .expect_err("locked");
    assert!(
        matches!(
            error,
            OrchestratorError::Open(OpenError::AlreadyRunning { .. })
        ),
        "{error:?}"
    );
    h.orch.shutdown().await;
}

#[cfg(unix)]
mod orphans {
    use std::os::unix::process::{CommandExt, ExitStatusExt};

    use super::*;

    /// Kills the process when the test ends, whatever the outcome.
    struct Child(std::process::Child);

    impl Child {
        /// A `sleep` that leads its own process group, like a worker's agent, running in `cwd`.
        fn sleeper(cwd: &Path) -> Self {
            std::fs::create_dir_all(cwd).expect("cwd");
            Self(
                Command::new("sleep")
                    .arg("1000")
                    .current_dir(cwd)
                    .process_group(0)
                    .spawn()
                    .expect("sleep starts"),
            )
        }

        fn pid(&self) -> u32 {
            self.0.id()
        }
    }

    impl Drop for Child {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    async fn seed_one(data: &Path, repo: &Path, worktree: &Path, pid: u32) -> WorkerId {
        let (_, ids) = seed(
            data,
            repo,
            vec![SeedWorker {
                title: "orphan",
                worktree: worktree.to_owned(),
                steps: running_with_pid(pid),
            }],
        )
        .await;
        ids[0]
    }

    fn short_config(data: &Path) -> OrchestratorConfig {
        let mut config = config(data);
        config.timing.kill_grace = Duration::from_secs(5);
        config
    }

    #[cfg(target_os = "linux")]
    #[tokio::test(flavor = "multi_thread")]
    async fn an_orphan_whose_cwd_is_the_worktree_is_terminated_and_recorded() {
        let data = tempfile::tempdir().expect("data");
        let repo = temp_repo();
        let worktree = data.path().join("worktrees/o/orphan");
        let mut orphan = Child::sleeper(&worktree);
        let worker = seed_one(data.path(), repo.path(), &worktree, orphan.pid()).await;

        let orch = Orchestrator::open(short_config(data.path()), Handle::current())
            .await
            .expect("opens");

        assert_eq!(orch.recovery().terminated, [worker]);
        assert!(orch.recovery().unverified.is_empty());
        let status = tokio::time::timeout(WAIT, async {
            loop {
                if let Some(status) = orphan.0.try_wait().expect("try_wait") {
                    return status;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the orphan is gone");
        assert_eq!(status.signal(), Some(15), "ended by the group's SIGTERM");

        let conn = orch.reader().expect("reader");
        let row = read::worker(&conn, worker).expect("q").expect("row");
        assert_eq!(row.state, WorkerState::Interrupted);
        assert!(row.hints.is_empty());
        let entries = read::worker_log_page(&conn, worker, 0, 1000).expect("log");
        let orphan_pid = orphan.pid();
        assert!(entries.iter().any(|entry| matches!(
            &entry.body,
            EntryBody::Runner { record: RunnerRecord::OrphanTerminated { pid } } if *pid == orphan_pid
        )));
        orch.shutdown().await;
    }

    #[cfg(target_os = "linux")]
    #[tokio::test(flavor = "multi_thread")]
    async fn an_orphan_that_ignores_sigterm_is_killed_after_the_grace() {
        let data = tempfile::tempdir().expect("data");
        let repo = temp_repo();
        let worktree = data.path().join("worktrees/o/stubborn");
        std::fs::create_dir_all(&worktree).expect("cwd");
        let mut stubborn = Child(
            Command::new("sh")
                .args(["-c", "trap '' TERM; while :; do sleep 1; done"])
                .current_dir(&worktree)
                .process_group(0)
                .spawn()
                .expect("sh starts"),
        );
        // Let the shell install its trap before recovery signals it.
        tokio::time::sleep(Duration::from_millis(300)).await;
        let worker = seed_one(data.path(), repo.path(), &worktree, stubborn.pid()).await;
        let mut config = config(data.path());
        config.timing.kill_grace = Duration::from_millis(500);

        let orch = Orchestrator::open(config, Handle::current())
            .await
            .expect("opens");

        assert_eq!(orch.recovery().terminated, [worker]);
        let status = tokio::time::timeout(WAIT, async {
            loop {
                if let Some(status) = stubborn.0.try_wait().expect("try_wait") {
                    return status;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the stubborn orphan is gone");
        assert_eq!(status.signal(), Some(9), "SIGKILL after the grace");
        orch.shutdown().await;
    }

    #[cfg(target_os = "linux")]
    #[tokio::test(flavor = "multi_thread")]
    async fn a_process_with_another_cwd_gets_the_hint_and_is_left_alone() {
        let data = tempfile::tempdir().expect("data");
        let repo = temp_repo();
        let elsewhere = tempfile::tempdir().expect("elsewhere");
        let mut stranger = Child::sleeper(elsewhere.path());
        let worktree = data.path().join("worktrees/o/orphan");
        let worker = seed_one(data.path(), repo.path(), &worktree, stranger.pid()).await;

        let orch = Orchestrator::open(short_config(data.path()), Handle::current())
            .await
            .expect("opens");

        assert_eq!(orch.recovery().unverified, [worker]);
        assert!(orch.recovery().terminated.is_empty());
        assert!(
            stranger.0.try_wait().expect("try_wait").is_none(),
            "an unrelated process is not killed"
        );
        assert!(process_exists(stranger.pid()));

        let conn = orch.reader().expect("reader");
        let row = read::worker(&conn, worker).expect("q").expect("row");
        assert_eq!(row.state, WorkerState::Interrupted);
        assert_eq!(
            row.hints,
            [WorkerHint::MayStillBeRunning {
                pid: stranger.pid()
            }]
        );
        let entries = read::worker_log_page(&conn, worker, 0, 1000).expect("log");
        let last = entries.last().expect("entries");
        assert!(matches!(
            &last.body,
            EntryBody::Runner { record: RunnerRecord::OrphanUnverified { pid } } if *pid == stranger.pid()
        ));
        assert_eq!(
            row.last_event_id, last.id,
            "the row change came with its log entry"
        );
        orch.shutdown().await;
    }

    #[cfg(target_os = "linux")]
    #[tokio::test(flavor = "multi_thread")]
    async fn a_vanished_pid_and_a_zombie_count_as_gone() {
        let data = tempfile::tempdir().expect("data");
        let repo = temp_repo();
        let worktree = data.path().join("worktrees/o/orphan");

        let mut reaped = Command::new("true").spawn().expect("true runs");
        let reaped_pid = reaped.id();
        reaped.wait().expect("reaped");
        // Exited but not reaped: a zombie until `wait` is called.
        let mut zombie = Command::new("true")
            .process_group(0)
            .spawn()
            .expect("true runs");
        let zombie_pid = zombie.id();
        tokio::time::timeout(WAIT, async {
            while !std::fs::read_to_string(format!("/proc/{zombie_pid}/stat"))
                .is_ok_and(|s| s.contains(") Z"))
            {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the process becomes a zombie");
        let (_, ids) = seed(
            data.path(),
            repo.path(),
            vec![
                SeedWorker {
                    title: "gone",
                    worktree: worktree.clone(),
                    steps: running_with_pid(reaped_pid),
                },
                SeedWorker {
                    title: "zombie",
                    worktree: worktree.clone(),
                    steps: running_with_pid(zombie_pid),
                },
                SeedWorker {
                    title: "no pid",
                    worktree: worktree.clone(),
                    steps: vec![step(WorkerState::Starting)],
                },
            ],
        )
        .await;

        let orch = Orchestrator::open(short_config(data.path()), Handle::current())
            .await
            .expect("opens");

        assert_eq!(orch.recovery().interrupted, ids);
        assert!(orch.recovery().terminated.is_empty() && orch.recovery().unverified.is_empty());
        let conn = orch.reader().expect("reader");
        for id in ids {
            let entries = read::worker_log_page(&conn, id, 0, 1000).expect("log");
            assert!(entries.iter().all(|e| !matches!(
                &e.body,
                EntryBody::Runner {
                    record: RunnerRecord::OrphanTerminated { .. }
                        | RunnerRecord::OrphanUnverified { .. }
                }
            )));
            assert!(
                read::worker(&conn, id)
                    .expect("q")
                    .expect("row")
                    .hints
                    .is_empty()
            );
        }
        zombie.wait().expect("reaped");
        orch.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn pids_that_must_never_be_signalled_are_ignored() {
        let data = tempfile::tempdir().expect("data");
        let repo = temp_repo();
        let worktree = data.path().join("worktrees/o/orphan");
        let (_, ids) = seed(
            data.path(),
            repo.path(),
            vec![
                SeedWorker {
                    title: "zero",
                    worktree: worktree.clone(),
                    steps: running_with_pid(0),
                },
                SeedWorker {
                    title: "init",
                    worktree: worktree.clone(),
                    steps: running_with_pid(1),
                },
                SeedWorker {
                    title: "huge",
                    worktree: worktree.clone(),
                    steps: running_with_pid(u32::MAX),
                },
            ],
        )
        .await;

        let orch = Orchestrator::open(short_config(data.path()), Handle::current())
            .await
            .expect("opens");

        assert_eq!(orch.recovery().interrupted, ids);
        assert!(orch.recovery().terminated.is_empty() && orch.recovery().unverified.is_empty());
        orch.shutdown().await;
    }
}

// ---- shutdown -------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn shutdown_interrupts_running_and_queued_workers_and_releases_the_store() {
    let mut h = Harness::new().await;
    let created = h.create(hanging_tasks(5), 2).await;
    let ids: Vec<WorkerId> = created.workers.iter().map(|w| w.id).collect();
    h.wait_state(ids[0], WorkerState::Running).await;
    h.wait_state(ids[1], WorkerState::Running).await;
    let pids = [
        h.row(ids[0]).pid.expect("pid"),
        h.row(ids[1]).pid.expect("pid"),
    ];
    let Harness { data, orch, .. } = h;

    let started = Instant::now();
    orch.shutdown().await;
    assert!(
        started.elapsed() < Duration::from_secs(8),
        "workers stop in parallel, well inside the grace"
    );

    // The lock is released: the data directory opens again, with no recovery run.
    let store = reopen_store(data.path()).await;
    let conn = store.reader().expect("reader");
    let log = log_of(&conn, created.orchestration.id);
    for id in &ids {
        let row = read::worker(&conn, *id).expect("q").expect("row");
        assert_eq!(row.state, WorkerState::Interrupted, "{id}");
        assert!(row.failure.is_none());
        assert_eq!(final_reason(&log, *id), app_closed());
    }
    for id in &ids[2..] {
        assert!(!was_spawned(&log, *id), "queued workers never spawned");
        assert_eq!(
            states_of(&log, *id),
            [WorkerState::Queued, WorkerState::Interrupted]
        );
    }
    assert!(
        read::orchestration(&conn, created.orchestration.id)
            .expect("q")
            .expect("row")
            .finished_at
            .is_some()
    );
    for pid in pids {
        assert!(!process_exists(pid), "agent {pid} is gone");
    }
    // Recovery would find nothing left to do.
    drop(conn);
    drop(store);
    let again = reopen(data.path()).await;
    assert!(again.recovery().interrupted.is_empty());
    again.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn shutdown_forces_an_agent_that_ignores_sigterm_after_the_grace() {
    let mut h = Harness::with(|config| config.timing.kill_grace = Duration::from_millis(400)).await;
    let stubborn = json!({ "hang": true, "ignore_term": true, "stderr": ["ready"] });
    let created = h.create(vec![task("stubborn", &stubborn)], 1).await;
    let id = created.workers[0].id;
    h.wait_state(id, WorkerState::Running).await;
    // The agent has to be past its signal setup, which comes before its first stderr line.
    let orchestration = created.orchestration.id;
    h.wait("the agent to be ready", move |conn| {
        records(&log_of(conn, orchestration), id)
            .iter()
            .any(|r| matches!(r, RunnerRecord::Stderr { text } if text == "ready"))
    })
    .await;
    let pid = h.row(id).pid.expect("pid");
    let Harness { data, orch, .. } = h;

    let started = Instant::now();
    orch.shutdown().await;
    assert!(started.elapsed() < Duration::from_secs(8));

    let store = reopen_store(data.path()).await;
    let conn = store.reader().expect("reader");
    assert_eq!(state_of(&conn, id), WorkerState::Interrupted);
    assert!(!process_exists(pid));
}

#[tokio::test(flavor = "multi_thread")]
async fn dropping_the_orchestrator_stops_the_work_and_eventually_frees_the_store() {
    let mut h = Harness::new().await;
    let created = h.create(hanging_tasks(2), 1).await;
    let ids: Vec<WorkerId> = created.workers.iter().map(|w| w.id).collect();
    h.wait_state(ids[0], WorkerState::Running).await;
    let pid = h.row(ids[0]).pid.expect("pid");
    let Harness { data, orch, .. } = h;

    drop(orch);

    let deadline = Instant::now() + WAIT;
    let store = loop {
        match Store::open(data.path(), StoreConfig::default()) {
            Ok(store) => break store,
            Err(OpenError::AlreadyRunning { .. }) => {
                assert!(Instant::now() < deadline, "the store was never released");
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            Err(error) => panic!("{error}"),
        }
    };
    let conn = store.reader().expect("reader");
    for id in ids {
        assert_eq!(state_of(&conn, id), WorkerState::Interrupted);
    }
    assert!(!process_exists(pid));
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_can_be_started_or_cancelled_while_shutting_down() {
    let h = Harness::new().await;
    let begun = h.orch.inner.begin_shutdown();
    assert!(begun.is_some());
    assert!(h.orch.inner.begin_shutdown().is_none(), "only once");

    let created = h.orch.create(h.input(hanging_tasks(1), 1)).await;
    assert!(matches!(created, Err(OrchestratorError::ShutDown)));
    assert!(matches!(
        h.orch.cancel(WorkerId::new()).await,
        Err(OrchestratorError::ShutDown)
    ));
    h.orch.shutdown().await;
}
