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
use crate::log::{
    ChangedFileStatus, EntryBody, GitReach, LogEntry, RefChange, RefChangeKind, WorkerHint,
};
use crate::state::{InterruptReason, WorkerFailureReason};
use crate::store::rows::{NoticeKind, NoticeRow};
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
    // Workers' private temporary folders never go under the real home.
    config.temp_root = data.join("tmp-root");
    // The user's agents come from a folder of the test, never from the real home.
    config.claude_config_dir = Some(data.join("claude-config"));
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
            allow_git_remotes: false,
            confirm_dirty: false,
            workers_config: crate::adapter::ConfigSource::Isolated,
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

/// A task whose brief is a scenario in the fenced block Briareu's footer leaves intact (every
/// worker's brief ends with notes, so the whole text is no longer JSON).
fn task(title: &str, scenario: &Value) -> NewTask {
    NewTask {
        title: title.into(),
        brief: format!("```fake-agent-scenario\n{scenario}\n```"),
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
        allow_git_remotes: false,
        confirm_dirty: false,
        workers_config: crate::adapter::ConfigSource::Isolated,
    }
}

fn problems(input: &NewOrchestration) -> Vec<String> {
    validate(input, &Limits::default(), &ClaudeCodeAdapter::new())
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
        &ClaudeCodeAdapter::new(),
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
        allow_git_remotes: false,
        confirm_dirty: false,
        workers_config: crate::adapter::ConfigSource::Isolated,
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

// ---- the sandbox and the git remotes opt-in -------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn bypass_is_refused_without_the_sandbox_and_nothing_is_created() {
    use super::sandbox::SandboxSupport;
    for (support, text) in [
        (
            SandboxSupport::Missing {
                packages: vec!["bwrap".into(), "socat".into()],
            },
            "bubblewrap and socat",
        ),
        (SandboxSupport::UnsupportedPlatform, "Windows"),
    ] {
        let h = Harness::with(|config| config.sandbox_support = Some(support)).await;
        let mut input = h.input(vec![task("a", &quick("bash_tool.jsonl"))], 1);
        input.bypass_permissions = true;
        let error = h.orch.create(input).await.expect_err("refused");
        let OrchestratorError::BypassUnavailable { reason } = &error else {
            panic!("unexpected error: {error:?}");
        };
        assert!(reason.contains(text), "{reason}");
        let rows: i64 = h
            .conn
            .query_row("SELECT COUNT(*) FROM orchestrations", [], |row| row.get(0))
            .expect("count");
        assert_eq!(rows, 0);
        // Without bypass the same input is not affected.
        assert!(
            h.orch
                .create(h.input(vec![task("a", &quick("bash_tool.jsonl"))], 1))
                .await
                .is_ok()
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn allow_git_remotes_is_stored_and_defaults_to_off() {
    let mut h = Harness::new().await;
    let quick_task = quick("bash_tool.jsonl");
    let off = h.create(vec![task("a", &quick_task)], 1).await;
    assert!(!off.orchestration.allow_git_remotes);
    let mut input = h.input(vec![task("b", &quick_task)], 1);
    input.allow_git_remotes = true;
    let on = h.orch.create(input).await.expect("created");
    assert!(on.orchestration.allow_git_remotes);
    let stored: bool = h
        .conn
        .query_row(
            "SELECT allow_git_remotes FROM orchestrations WHERE id = ?1",
            [on.orchestration.id],
            |row| row.get(0),
        )
        .expect("stored");
    assert!(stored);
    h.wait_all_final(&off).await;
    h.wait_all_final(&on).await;
}

// ---- what create stores ---------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn slugs_branches_and_worktree_paths_follow_slug_rs_including_duplicates() {
    let mut h = Harness::with(|config| {
        config.sandbox_support = Some(super::sandbox::SandboxSupport::Available);
    })
    .await;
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
        assert_eq!(worker.branch, format!("briareu/{short}/{slug}"));
        assert_eq!(
            PathBuf::from(&worker.worktree_path),
            h.orch.data_dir().join("worktrees").join(&short).join(slug)
        );
        assert_eq!(worker.state, WorkerState::Queued);
        assert_eq!(worker.model.as_deref(), Some("haiku"));
    }

    h.wait_all_final(&created).await;
    let branches = h
        .repo
        .git(&["branch", "--list", "briareu/*", "--format=%(refname:short)"]);
    for slug in slugs {
        assert!(
            branches
                .lines()
                .any(|b| b == format!("briareu/{short}/{slug}")),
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
        allow_git_remotes: false,
        workers_config: crate::adapter::ConfigSource::Isolated,
        leader_config: None,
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
            branch: format!("briareu/seed/seed-{position}"),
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
    let db = data.join("briareu.sqlite3");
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

// ---- apply to the user's folder (manual mode, the repository lock, recovery) -------------------

use self::apply::{ApplyResult, Blocker, pending_workers};
use crate::log::{FileOutcome, OrchestratorRecord, RollbackReason};
use crate::store::rows::{ApplyMode, ApplyPatch, ApplyRow, ApplySource, ApplyState};
use crate::store::writer::apply::RowChange;

/// A worker that writes `file` (and commits when asked) and succeeds.
fn writing(file: &str, content: &str, commit: bool) -> Value {
    let mut scenario = quick("write_edit.jsonl");
    scenario["write_files"] = json!([{ "path": file, "content": content }]);
    if commit {
        scenario["commit"] = json!(true);
    }
    scenario
}

fn blocker_of<T>(result: &Result<T, OrchestratorError>) -> Option<&Blocker> {
    match result {
        Err(OrchestratorError::ApplyBlocked(blocker)) => Some(blocker),
        _ => None,
    }
}

fn applies_of(conn: &Connection, id: OrchestrationId) -> Vec<ApplyRow> {
    read::applies(conn, id).expect("applies")
}

/// Puts an apply row back in `state` with an entry in `worker`'s log, like a crash leaves it.
async fn set_state(
    orch: &Orchestrator,
    id: OrchestrationId,
    worker: WorkerId,
    apply: crate::id::ApplyId,
    state: ApplyState,
) {
    orch.inner
        .write_changes(
            id,
            vec![leader::entry(
                worker,
                OrchestratorRecord::UndoStarted { apply_id: apply },
            )],
            vec![RowChange::PatchApply(
                apply,
                ApplyPatch {
                    state: Some(state),
                    ..ApplyPatch::default()
                },
            )],
        )
        .await
        .expect("patched");
}

/// Previews and applies one worker's result in clean mode; the apply must go through.
async fn apply_worker(orch: &Orchestrator, id: OrchestrationId, worker: WorkerId) -> ApplyRow {
    let token = orch
        .preview_apply(id, Some(worker))
        .await
        .expect("preview")
        .preview
        .token;
    match orch
        .apply_with_confirmation(id, Some(worker), &token, None)
        .await
        .expect("apply")
    {
        ApplyResult::Applied(row) => row,
        other => panic!("expected an applied result, got {other:?}"),
    }
}

fn folder_file(repo: &TempRepo, name: &str) -> Option<String> {
    std::fs::read_to_string(repo.path().join(name)).ok()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_manual_worker_is_applied_once_and_again_after_an_undo() {
    let mut h = Harness::new().await;
    let created = h
        .create(
            vec![
                task("uncommitted", &writing("a.txt", "a", false)),
                task("committed", &writing("b.txt", "b", true)),
                task("hangs", &hang()),
            ],
            3,
        )
        .await;
    let id = created.orchestration.id;
    let [a, b, hanging] = [0, 1, 2].map(|i| created.workers[i].id);
    h.wait_final(a).await;
    h.wait_final(b).await;
    h.wait_state(hanging, WorkerState::Running).await;

    // A worker is required, and only a succeeded one can be applied.
    let none = h.orch.preview_apply(id, None).await;
    assert!(matches!(none, Err(OrchestratorError::InvalidInput(_))));
    let running = h.orch.preview_apply(id, Some(hanging)).await;
    assert!(matches!(
        blocker_of(&running),
        Some(Blocker::NotApplicable { .. })
    ));
    let unknown = h.orch.preview_apply(id, Some(WorkerId::new())).await;
    assert!(matches!(unknown, Err(OrchestratorError::WorkerNotFound(_))));

    // Pending: both succeeded workers (rule 19).
    let workers = read::workers_of(&h.conn, id).expect("workers");
    let pending: Vec<_> = pending_workers(&workers, &[])
        .iter()
        .map(|w| w.id)
        .collect();
    assert_eq!(pending, [a, b]);

    // The uncommitted result is applied from the worktree.
    let preview = h.orch.preview_apply(id, Some(a)).await.expect("preview");
    assert_eq!(preview.source, ApplySource::Worker);
    assert!(preview.preview.included_uncommitted);
    assert_eq!(preview.subtasks[0].reference, None);
    assert_eq!(preview.subtasks[0].accept_commit, None);
    assert_eq!(preview.preview.files[0].path, "a.txt");
    let first = apply_worker(&h.orch, id, a).await;
    assert_eq!((first.seq, first.state), (1, ApplyState::Applied));
    assert_eq!(first.worker_id, Some(a));
    assert!(first.included_uncommitted);
    assert_eq!(first.from_commit, created.orchestration.base_commit);
    assert_eq!(folder_file(&h.repo, "a.txt").as_deref(), Some("a"));

    // At most once (rule 19).
    let again = h.orch.preview_apply(id, Some(a)).await;
    assert!(matches!(
        blocker_of(&again),
        Some(Blocker::NotApplicable { .. })
    ));
    let workers = read::workers_of(&h.conn, id).expect("workers");
    let applies = applies_of(&h.conn, id);
    let pending: Vec<_> = pending_workers(&workers, &applies)
        .iter()
        .map(|w| w.id)
        .collect();
    assert_eq!(pending, [b]);

    // The committed one is applied from its branch commit; the first is no longer undoable.
    let second = apply_worker(&h.orch, id, b).await;
    assert_eq!(second.seq, 2);
    assert!(!second.included_uncommitted);
    assert_eq!(folder_file(&h.repo, "b.txt").as_deref(), Some("b"));
    let late = h.orch.undo_apply(id, first.id).await;
    assert_eq!(blocker_of(&late), Some(&Blocker::NotLastApply));

    // Undo the latest: its worker is pending again (rule 19), the first apply stays.
    let undone = h.orch.undo_apply(id, second.id).await.expect("undone");
    assert_eq!(undone.state, ApplyState::Undone);
    assert_eq!(folder_file(&h.repo, "b.txt"), None);
    assert_eq!(folder_file(&h.repo, "a.txt").as_deref(), Some("a"));
    let stuck = h.orch.undo_apply(id, first.id).await;
    assert_eq!(
        blocker_of(&stuck),
        Some(&Blocker::NotLastApply),
        "its snapshot went away when the next apply succeeded"
    );
    let third = apply_worker(&h.orch, id, b).await;
    assert_eq!(third.seq, 3);
    assert_eq!(folder_file(&h.repo, "b.txt").as_deref(), Some("b"));
    assert_eq!(third.files[0].outcome, FileOutcome::Written);

    h.orch.cancel(hanging).await.expect("cancel");
    h.wait_final(hanging).await;
    h.orch.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn two_orchestrations_of_one_repository_never_apply_at_once() {
    let mut h = Harness::new().await;
    let first = h
        .create(vec![task("first", &writing("one.txt", "1", true))], 1)
        .await;
    let second = h
        .create(vec![task("second", &writing("two.txt", "2", true))], 1)
        .await;
    let (a, b) = (first.workers[0].id, second.workers[0].id);
    h.wait_final(a).await;
    h.wait_final(b).await;
    let (id_a, id_b) = (first.orchestration.id, second.orchestration.id);
    h.registry_is_empty().await;

    // Whoever holds the repository's mutex (another apply, an accept merge) blocks the others.
    let repo = PathBuf::from(&first.orchestration.repo_path);
    let lock = h.orch.inner.registry().pinned_repo_lock(&repo);
    let guard = lock.lock().await;
    let blocked = h
        .orch
        .apply_with_confirmation(id_b, Some(b), "any", None)
        .await;
    assert_eq!(blocker_of(&blocked), Some(&Blocker::ApplyInProgress));
    let waiting = tokio::time::timeout(
        Duration::from_millis(300),
        h.orch.preview_apply(id_a, Some(a)),
    )
    .await;
    assert!(waiting.is_err(), "a preview waits for the lock");
    assert!(applies_of(&h.conn, id_a).is_empty() && applies_of(&h.conn, id_b).is_empty());
    drop(guard);

    // Released, both go through, one after the other.
    let applied_a = apply_worker(&h.orch, id_a, a).await;
    let applied_b = apply_worker(&h.orch, id_b, b).await;
    assert_eq!(
        (applied_a.seq, applied_b.seq),
        (1, 1),
        "seq is per orchestration"
    );
    assert_eq!(folder_file(&h.repo, "one.txt").as_deref(), Some("1"));
    assert_eq!(folder_file(&h.repo, "two.txt").as_deref(), Some("2"));
    h.orch.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn startup_recovers_manual_applies_into_the_workers_log() {
    let mut h = Harness::new().await;
    let created = h
        .create(
            vec![
                task("one", &writing("one.txt", "1", true)),
                task("two", &writing("two.txt", "2", true)),
            ],
            2,
        )
        .await;
    let id = created.orchestration.id;
    let (a, b) = (created.workers[0].id, created.workers[1].id);
    h.wait_final(a).await;
    h.wait_final(b).await;

    // An apply was cut short (the row says `applying`, the file is in the folder).
    let rolled = apply_worker(&h.orch, id, a).await;
    set_state(&h.orch, id, a, rolled.id, ApplyState::Applying).await;
    assert_eq!(folder_file(&h.repo, "one.txt").as_deref(), Some("1"));
    let Harness {
        data, orch, repo, ..
    } = h;
    orch.shutdown().await;
    let orch = reopen(data.path()).await;
    let conn = orch.reader().expect("reader");
    let rolled_row = read::apply(&conn, rolled.id).expect("query").expect("row");
    assert_eq!(rolled_row.state, ApplyState::RolledBack);
    assert_eq!(
        rolled_row.rollback.expect("report").reason,
        RollbackReason::Interrupted
    );
    assert_eq!(folder_file(&repo, "one.txt"), None);
    assert_eq!(orch.recovery().rolled_back_applies, [rolled.id]);

    // An undo was cut short: it is done again.
    let undoing = apply_worker(&orch, id, b).await;
    set_state(&orch, id, b, undoing.id, ApplyState::Undoing).await;
    orch.shutdown().await;
    let orch = reopen(data.path()).await;
    let conn = orch.reader().expect("reader");
    let undone_row = read::apply(&conn, undoing.id).expect("query").expect("row");
    assert_eq!(undone_row.state, ApplyState::Undone);
    assert_eq!(folder_file(&repo, "two.txt"), None);
    assert_eq!(orch.recovery().finished_undos, [undoing.id]);

    // The records are in the applied workers' logs.
    let entries = log_of(&conn, id);
    let in_log = |worker: WorkerId, wanted: fn(&OrchestratorRecord) -> bool| {
        entries.iter().any(|entry| {
            entry.worker_id == worker
                && matches!(&entry.body, EntryBody::Orchestrator { record } if wanted(record))
        })
    };
    assert!(in_log(a, |r| matches!(
        r,
        OrchestratorRecord::ApplyRolledBack { .. }
    )));
    assert!(in_log(b, |r| matches!(
        r,
        OrchestratorRecord::Undone { .. }
    )));
    orch.shutdown().await;
}

// ---- guard hooks and the repository check (apply feature, task 11) --------------------------

fn orch_records(entries: &[LogEntry], worker: WorkerId) -> Vec<OrchestratorRecord> {
    entries
        .iter()
        .filter(|entry| entry.worker_id == worker)
        .filter_map(|entry| match &entry.body {
            EntryBody::Orchestrator { record } => Some(record.clone()),
            _ => None,
        })
        .collect()
}

/// A worker that runs the `bash` steps in order, then ends its turn.
fn bash_steps(bashes: &[Value]) -> Value {
    let mut steps: Vec<Value> = bashes.iter().map(|bash| json!({ "bash": bash })).collect();
    steps.push(json!({ "end_turn": {} }));
    json!({ "steps": steps })
}

fn refs_files(data: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(data.join("run"))
        .map(|dir| {
            dir.filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|path| path.to_string_lossy().ends_with(".refs.json"))
                .collect()
        })
        .unwrap_or_default()
}

/// `git rev-parse HEAD > <common dir>/refs/heads/brandnew`: a new ref the guard does not
/// classify, because it is a shell redirect.
fn brandnew_redirect() -> Value {
    json!({
        "command": "git rev-parse HEAD > \"$(git rev-parse --git-common-dir)/refs/heads/brandnew\"",
        "description": "write a ref by hand",
    })
}

fn notices(h: &Harness, id: OrchestrationId) -> Vec<NoticeRow> {
    read::notices(&h.conn, id).expect("notices")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_push_is_denied_and_recorded_and_the_worker_finishes() {
    let mut h = Harness::new().await;
    let push = json!({ "command": "git push origin main", "description": "push" });
    let created = h.create(vec![task("push", &bash_steps(&[push]))], 1).await;
    let id = created.orchestration.id;
    let worker = created.workers[0].id;

    h.wait_all_final(&created).await;
    h.registry_is_empty().await;

    assert_eq!(h.row(worker).state, WorkerState::Succeeded);
    let records = orch_records(&h.log(id), worker);
    assert!(
        matches!(
            records.as_slice(),
            [OrchestratorRecord::GitCommandRefused {
                command,
                reach: GitReach::Remote { op },
                ..
            }] if command == "git push origin main" && op == "push"
        ),
        "{records:?}"
    );
    assert!(
        notices(&h, id).is_empty(),
        "a refusal is a record, not a notice"
    );
    assert!(
        refs_files(h.data.path()).is_empty(),
        "the snapshot file is deleted"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_call_the_hook_never_saw_stops_the_worker_with_guard_bypassed() {
    let mut h = Harness::new().await;
    let unseen = json!({ "command": "echo unseen", "skip_hooks": true });
    let created = h
        .create(vec![task("skip", &bash_steps(&[unseen]))], 1)
        .await;
    let id = created.orchestration.id;
    let worker = created.workers[0].id;

    h.wait_all_final(&created).await;
    h.registry_is_empty().await;

    let entries = h.log(id);
    assert_eq!(
        final_reason(&entries, worker),
        Some(StateReason::Failure(WorkerFailureReason::GuardBypassed))
    );
    let records = orch_records(&entries, worker);
    assert!(
        matches!(
            records.as_slice(),
            [OrchestratorRecord::GuardBypassed { tool, .. }] if tool == "Bash"
        ),
        "{records:?}"
    );
    assert_eq!(h.row(worker).state, WorkerState::Failed);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hooked_command_that_is_not_refused_does_not_stop_the_worker() {
    let mut h = Harness::new().await;
    let status = json!({ "command": "git status --short", "description": "look" });
    let created = h
        .create(vec![task("status", &bash_steps(&[status]))], 1)
        .await;
    let id = created.orchestration.id;

    h.wait_all_final(&created).await;
    h.registry_is_empty().await;

    assert_eq!(h.row(created.workers[0].id).state, WorkerState::Succeeded);
    assert!(orch_records(&h.log(id), created.workers[0].id).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_redirect_that_creates_a_ref_gives_one_record_and_one_notice() {
    let mut h = Harness::new().await;
    let created = h
        .create(
            vec![task("redirect", &bash_steps(&[brandnew_redirect()]))],
            1,
        )
        .await;
    let id = created.orchestration.id;
    let worker = created.workers[0].id;

    h.wait("the repository notice", move |conn| {
        !read::notices(conn, id).expect("notices").is_empty()
    })
    .await;
    h.wait_all_final(&created).await;
    h.registry_is_empty().await;

    let rows = notices(&h, id);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].kind, NoticeKind::RepositoryChanged);
    assert_eq!(rows[0].worker_id, worker);
    assert!(rows[0].apply_id.is_none() && rows[0].dismissed_at.is_none());
    let [change] = rows[0].body.refs.as_slice() else {
        panic!("one ref change expected: {:?}", rows[0].body);
    };
    assert_eq!(change.name, "refs/heads/brandnew");
    assert_eq!(change.change, RefChangeKind::Created);
    assert!(change.from.is_none() && change.to.as_deref().is_some_and(|oid| oid.len() == 40));
    assert!(rows[0].body.head.is_none());
    let records = orch_records(&h.log(id), worker);
    assert!(
        matches!(
            records.as_slice(),
            [OrchestratorRecord::RepositoryChanged { refs, head: None }] if refs == &rows[0].body.refs
        ),
        "{records:?}"
    );
    assert!(refs_files(h.data.path()).is_empty());
    assert!(
        h.repo
            .git(&["branch", "--list", "brandnew"])
            .contains("brandnew")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_snapshot_that_cannot_be_read_or_is_gone_gives_repository_unchecked() {
    let mut h = Harness::new().await;
    let run = h.data.path().join("run").display().to_string();
    let spoil = json!({
        "command": format!("for f in {run}/*.refs.json; do echo garbage > \"$f\"; done"),
        "description": "spoil the snapshot",
    });
    let remove = json!({
        "command": format!("rm -f {run}/*.refs.json"),
        "description": "remove the snapshot",
    });
    // One at a time, so each worker's glob sees only its own file.
    let created = h
        .create(
            vec![
                task("spoil", &bash_steps(&[spoil])),
                task("remove", &bash_steps(&[remove])),
            ],
            1,
        )
        .await;
    let id = created.orchestration.id;

    h.wait("both notices", move |conn| {
        read::notices(conn, id).expect("notices").len() == 2
    })
    .await;
    h.wait_all_final(&created).await;
    h.registry_is_empty().await;

    let rows = notices(&h, id);
    assert!(
        rows.iter()
            .all(|row| row.kind == NoticeKind::RepositoryUnchecked)
    );
    let messages: Vec<String> = rows
        .iter()
        .map(|row| row.body.message.clone().expect("a reason"))
        .collect();
    assert!(
        messages.iter().any(|m| m.contains("could not be read")),
        "{messages:?}"
    );
    assert!(
        messages.iter().any(|m| m.contains("is missing")),
        "{messages:?}"
    );
    let records = orch_records(&h.log(id), created.workers[0].id);
    assert!(matches!(
        records.as_slice(),
        [OrchestratorRecord::RepositoryUnchecked { .. }]
    ));
}

/// The repository check on a real repository, without an agent: the orchestration is created
/// with one quick worker, and the test writes a snapshot, changes the repository and calls the
/// check itself.
struct CheckBed {
    h: Harness,
    created: CreatedOrchestration,
}

impl CheckBed {
    async fn new() -> Self {
        let mut h = Harness::new().await;
        let mut quick_worker = quick("write_edit.jsonl");
        quick_worker["write_files"] = json!([{ "path": "q.txt", "content": "q" }]);
        let created = h.create(vec![task("quick", &quick_worker)], 1).await;
        h.wait_all_final(&created).await;
        h.registry_is_empty().await;
        Self { h, created }
    }

    fn id(&self) -> OrchestrationId {
        self.created.orchestration.id
    }

    async fn snapshot(&self) -> crate::git::RefSnapshot {
        crate::git::Git::default()
            .ref_snapshot(self.h.repo.path())
            .await
            .expect("snapshot")
    }

    /// Runs the check against `before` and returns the notices of the orchestration now.
    async fn check(
        &self,
        before: &crate::git::RefSnapshot,
        remotes_allowed: bool,
    ) -> Vec<NoticeRow> {
        let path = self.h.data.path().join("run").join("bed.refs.json");
        std::fs::create_dir_all(path.parent().expect("dir")).expect("run dir");
        std::fs::write(&path, serde_json::to_vec(before).expect("json")).expect("snapshot file");
        self.check_target(repo_check::CheckTarget {
            orchestration_id: self.id(),
            worker_id: self.created.workers[0].id,
            repo_root: self.h.repo.path().to_owned(),
            snapshot_path: path,
            remotes_allowed,
            snapshot_error: None,
            spawned: true,
        })
        .await
    }

    async fn check_target(&self, target: repo_check::CheckTarget) -> Vec<NoticeRow> {
        let path = target.snapshot_path.clone();
        self.h.orch.inner.check_repository(target).await;
        assert!(!path.exists(), "the snapshot file is deleted");
        notices(&self.h, self.id())
    }

    async fn check_without_file(
        &self,
        path: &Path,
        spawned: bool,
        error: Option<&str>,
    ) -> Vec<NoticeRow> {
        self.check_target(repo_check::CheckTarget {
            orchestration_id: self.id(),
            worker_id: self.created.workers[0].id,
            repo_root: self.h.repo.path().to_owned(),
            snapshot_path: path.to_owned(),
            remotes_allowed: false,
            snapshot_error: error.map(str::to_owned),
            spawned,
        })
        .await
    }
}

fn change<'a>(row: &'a NoticeRow, name: &str) -> &'a RefChange {
    row.body
        .refs
        .iter()
        .find(|change| change.name == name)
        .unwrap_or_else(|| panic!("no change for {name}: {:?}", row.body))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repository_that_did_not_change_writes_nothing() {
    let bed = CheckBed::new().await;
    let before = bed.snapshot().await;

    let rows = bed.check(&before, false).await;

    assert!(rows.is_empty());
    assert!(
        orch_records(&bed.h.log(bed.id()), bed.created.workers[0].id)
            .iter()
            .all(|record| !matches!(
                record,
                OrchestratorRecord::RepositoryChanged { .. }
                    | OrchestratorRecord::RepositoryUnchecked { .. }
            ))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn every_kind_of_change_is_reported_with_its_oids_and_the_head() {
    let bed = CheckBed::new().await;
    let repo = &bed.h.repo;
    let branch = repo
        .git(&["symbolic-ref", "--short", "HEAD"])
        .trim()
        .to_owned();
    repo.git(&["tag", "v1"]);
    let before = bed.snapshot().await;
    let old_tip = repo.git(&["rev-parse", "HEAD"]).trim().to_owned();

    repo.write("moved.txt", b"x");
    let new_tip = repo.commit_all("move the branch");
    repo.git(&["tag", "-d", "v1"]);
    repo.git(&["branch", "brandnew"]);
    std::fs::write(repo.path().join(".git/refs/heads/hollow"), "").expect("empty ref file");
    repo.git(&["checkout", "--quiet", "--detach"]);

    let rows = bed.check(&before, false).await;

    let [row] = rows.as_slice() else {
        panic!("one notice expected: {rows:?}");
    };
    assert_eq!(row.kind, NoticeKind::RepositoryChanged);
    let moved = change(row, &format!("refs/heads/{branch}"));
    assert_eq!(moved.change, RefChangeKind::Moved);
    assert_eq!(moved.from.as_deref(), Some(old_tip.as_str()));
    assert_eq!(moved.to.as_deref(), Some(new_tip.as_str()));
    assert_eq!(
        change(row, "refs/heads/brandnew").change,
        RefChangeKind::Created
    );
    let deleted = change(row, "refs/tags/v1");
    assert_eq!(deleted.change, RefChangeKind::Deleted);
    assert_eq!(deleted.from.as_deref(), Some(old_tip.as_str()));
    assert_eq!(
        change(row, "refs/heads/hollow").change,
        RefChangeKind::Broken
    );
    let head = row.body.head.as_ref().expect("HEAD changed");
    assert_eq!(head.from, format!("refs/heads/{branch}"));
    assert_eq!(head.to, new_tip);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_orchestrations_own_branches_and_recorded_ones_are_ignored_but_a_stranger_is_not() {
    let bed = CheckBed::new().await;
    let repo = &bed.h.repo;
    let short = bed.id().short();
    let worker_branch = bed.created.workers[0].branch.clone();
    let before = bed.snapshot().await;
    repo.git(&["branch", &format!("briareu/{short}/extra")]);
    // Briareu itself moves a recorded branch (an accept merge) and an unrecorded one is a
    // stranger's.
    repo.write("later.txt", b"l");
    let tip = repo.commit_all("later");
    repo.git(&["update-ref", &format!("refs/heads/{worker_branch}"), &tip]);
    repo.git(&["branch", "briareu/ffffffff/other-1"]);

    let rows = bed.check(&before, false).await;

    let [row] = rows.as_slice() else {
        panic!("one notice expected: {rows:?}");
    };
    let names: Vec<&str> = row.body.refs.iter().map(|c| c.name.as_str()).collect();
    assert!(
        names.contains(&"refs/heads/briareu/ffffffff/other-1"),
        "{names:?}"
    );
    assert!(
        names
            .iter()
            .all(|name| !name.contains(&short) && !name.ends_with(&worker_branch)),
        "{names:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn remote_tracking_refs_are_ignored_only_when_remotes_are_allowed() {
    let bed = CheckBed::new().await;
    let tip = bed.h.repo.git(&["rev-parse", "HEAD"]).trim().to_owned();
    let before = bed.snapshot().await;
    bed.h
        .repo
        .git(&["update-ref", "refs/remotes/origin/feature", &tip]);

    let allowed = bed.check(&before, true).await;
    assert!(allowed.is_empty(), "{allowed:?}");
    let refused = bed.check(&before, false).await;
    let [row] = refused.as_slice() else {
        panic!("one notice expected: {refused:?}");
    };
    assert_eq!(
        change(row, "refs/remotes/origin/feature").change,
        RefChangeKind::Created
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn two_overlapping_workers_report_the_same_change_once() {
    let bed = CheckBed::new().await;
    let before = bed.snapshot().await;
    bed.h.repo.git(&["branch", "brandnew"]);

    let first = bed.check(&before, false).await;
    assert_eq!(first.len(), 1);
    // Dismissed or not, the change is not reported again.
    bed.h
        .orch
        .dismiss_notice(bed.id(), first[0].id)
        .await
        .expect("dismissed");
    let second = bed.check(&before, false).await;
    assert_eq!(second.len(), 1, "{second:?}");

    bed.h.repo.git(&["branch", "second"]);
    let third = bed.check(&before, false).await;
    assert_eq!(third.len(), 2, "a change that is new is reported");
    assert_eq!(
        change(&third[1], "refs/heads/second").change,
        RefChangeKind::Created
    );
    assert!(
        third[1]
            .body
            .refs
            .iter()
            .all(|c| c.name != "refs/heads/brandnew"),
        "{:?}",
        third[1].body
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_git_failure_gives_repository_unchecked_with_the_reason() {
    let bed = CheckBed::new().await;
    let before = bed.snapshot().await;
    let path = bed.h.data.path().join("run").join("failing.refs.json");
    std::fs::create_dir_all(path.parent().expect("dir")).expect("run dir");
    std::fs::write(&path, serde_json::to_vec(&before).expect("json")).expect("file");

    let rows = bed
        .check_target(repo_check::CheckTarget {
            orchestration_id: bed.id(),
            worker_id: bed.created.workers[0].id,
            repo_root: bed.h.data.path().join("no-such-repository"),
            snapshot_path: path,
            remotes_allowed: false,
            snapshot_error: None,
            spawned: true,
        })
        .await;

    let [row] = rows.as_slice() else {
        panic!("one notice expected: {rows:?}");
    };
    assert_eq!(row.kind, NoticeKind::RepositoryUnchecked);
    assert!(
        row.body
            .message
            .as_deref()
            .is_some_and(|m| m.contains("git could not read")),
        "{:?}",
        row.body
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_that_never_spawned_has_no_snapshot_and_no_check() {
    let bed = CheckBed::new().await;
    let missing = bed.h.data.path().join("run").join("never.refs.json");

    let nothing = bed.check_without_file(&missing, false, None).await;
    let recorded_late = bed
        .check_without_file(&missing, false, Some("git is slow"))
        .await;

    assert!(nothing.is_empty());
    let [row] = recorded_late.as_slice() else {
        panic!("one notice expected: {recorded_late:?}");
    };
    assert_eq!(row.kind, NoticeKind::RepositoryUnchecked);
    assert!(
        row.body
            .message
            .as_deref()
            .is_some_and(|m| m.contains("git is slow"))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn recovery_checks_an_interrupted_worker_from_its_snapshot_and_sweeps_the_rest() {
    let data = tempfile::tempdir().expect("data");
    let repo = temp_repo();
    let (id, workers) = seed(
        data.path(),
        repo.path(),
        vec![
            SeedWorker {
                title: "running",
                worktree: data.path().join("worktrees").join("a"),
                steps: vec![step(WorkerState::Starting), step(WorkerState::Running)],
            },
            SeedWorker {
                title: "done",
                worktree: data.path().join("worktrees").join("b"),
                steps: vec![
                    step(WorkerState::Starting),
                    step(WorkerState::Running),
                    step(WorkerState::Succeeded),
                ],
            },
        ],
    )
    .await;
    let before = crate::git::Git::default()
        .ref_snapshot(repo.path())
        .await
        .expect("snapshot");
    let write = |worker: WorkerId| {
        let path = repo_check::snapshot_path(data.path(), worker, 1);
        std::fs::create_dir_all(path.parent().expect("dir")).expect("run dir");
        std::fs::write(&path, serde_json::to_vec(&before).expect("json")).expect("file");
        path
    };
    let interrupted_file = write(workers[0]);
    let finished_file = write(workers[1]);
    repo.git(&["branch", "while-the-app-was-away"]);

    let orch = Orchestrator::open(config(data.path()), Handle::current())
        .await
        .expect("opens");

    assert_eq!(orch.recovery().interrupted, [workers[0]]);
    let conn = orch.reader().expect("reader");
    let rows = read::notices(&conn, id).expect("notices");
    let [row] = rows.as_slice() else {
        panic!("one notice expected: {rows:?}");
    };
    assert_eq!(row.kind, NoticeKind::RepositoryChanged);
    assert_eq!(row.worker_id, workers[0]);
    assert_eq!(row.body.refs[0].name, "refs/heads/while-the-app-was-away");
    assert!(!interrupted_file.exists() && !finished_file.exists());
    orch.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn in_bypass_a_refused_push_is_denied_and_a_redirect_is_reported() {
    let mut h = Harness::new().await;
    let push = json!({ "command": "git push origin main", "description": "push" });
    let scenario = bash_steps(&[push, brandnew_redirect()]);
    let mut input = h.input(vec![task("bypass", &scenario)], 1);
    input.bypass_permissions = true;
    let created = h.orch.create(input).await.expect("created");
    let id = created.orchestration.id;
    let worker = created.workers[0].id;

    h.wait("the repository notice", move |conn| {
        !read::notices(conn, id).expect("notices").is_empty()
    })
    .await;
    h.wait_all_final(&created).await;
    h.registry_is_empty().await;

    assert_eq!(h.row(worker).state, WorkerState::Succeeded);
    let records = orch_records(&h.log(id), worker);
    assert!(
        records.iter().any(|record| matches!(
            record,
            OrchestratorRecord::GitCommandRefused {
                reach: GitReach::Remote { .. },
                ..
            }
        )),
        "{records:?}"
    );
    let rows = notices(&h, id);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].body.refs[0].name, "refs/heads/brandnew");
}

// ---- code diffs: preview cache, diff sources, markers confirmation (apply feature, task 27) ---

use self::apply::MarkersConfirmation;
use self::diff::{
    ApplyDiffView, ApplyFileViewData, ChangeSource, ConflictViews, DiffError, MarkersViewData,
    ReadFrom,
};
use crate::diff::{CodeChange, CodeDiff, CodeDiffBody, CodeLineKind, DiffUnavailableReason};
use crate::id::SummaryId;
use crate::store::rows::{SummaryRow, SummaryState};

/// A worker that writes every `(path, content)` and optionally commits.
fn writes(files: &[(&str, &str)], commit: bool) -> Value {
    let mut scenario = quick("write_edit.jsonl");
    let files: Vec<Value> = files
        .iter()
        .map(|(path, content)| json!({ "path": path, "content": content }))
        .collect();
    scenario["write_files"] = json!(files);
    if commit {
        scenario["commit"] = json!(true);
    }
    scenario
}

/// A manual orchestration of one worker that already ended.
async fn one_worker(h: &mut Harness, scenario: &Value) -> (OrchestrationId, WorkerId) {
    let created = h.create(vec![task("w", scenario)], 1).await;
    let worker = created.workers[0].id;
    h.wait_final(worker).await;
    (created.orchestration.id, worker)
}

/// `(kind, text, marker)` of every line of a text diff.
fn lines_of(diff: &CodeDiff) -> Vec<(CodeLineKind, String, bool)> {
    let CodeDiffBody::Text { hunks, .. } = &diff.body else {
        panic!("expected a text diff, got {:?}", diff.body);
    };
    hunks
        .iter()
        .flat_map(|hunk| &hunk.lines)
        .map(|line| (line.kind, line.text.clone(), line.marker))
        .collect()
}

fn has(diff: &CodeDiff, kind: CodeLineKind, text: &str) -> bool {
    lines_of(diff)
        .iter()
        .any(|(k, t, _)| *k == kind && t == text)
}

fn is_marker_text(text: &str) -> bool {
    ["<<<<<<<", "=======", ">>>>>>>", "|||||||"]
        .iter()
        .any(|marker| text.starts_with(marker))
}

fn write_diff(view: ApplyFileViewData) -> (CodeDiff, bool) {
    match view {
        ApplyFileViewData::Write { diff, combined } => (diff, combined),
        other => panic!("expected a write view, got {other:?}"),
    }
}

fn set_folder(h: &Harness, path: &str, content: &str) {
    std::fs::write(h.repo.path().join(path), content).expect("edit the folder");
}

#[tokio::test(flavor = "multi_thread")]
async fn apply_diffs_show_the_preview_moment_and_the_markers_need_a_confirmation() {
    let mut h = Harness::new().await;
    let scenario = writes(&[("new.txt", "n\n"), ("README.md", "agent\n")], true);
    let (id, w) = one_worker(&mut h, &scenario).await;
    let preview = h.orch.preview_apply(id, Some(w)).await.expect("preview");
    let token = preview.preview.token.clone();

    // The views of rule 25.
    let created = h
        .orch
        .get_apply_diff(id, Some(w), &token, "new.txt", None)
        .await
        .expect("diff");
    assert_eq!(created.as_of, preview.as_of);
    let (diff, combined) = write_diff(created.view);
    assert!(!combined);
    assert_eq!(diff.change, CodeChange::Added);
    assert!(has(&diff, CodeLineKind::Added, "n"));
    let readme = h
        .orch
        .get_apply_diff(id, Some(w), &token, "README.md", Some(ApplyDiffView::Write))
        .await
        .expect("diff");
    let (diff, _) = write_diff(readme.view);
    assert!(has(&diff, CodeLineKind::Removed, "# test repository"));
    assert!(has(&diff, CodeLineKind::Added, "agent"));
    assert!(matches!(
        diff.body,
        CodeDiffBody::Text {
            whole_file: true,
            ..
        }
    ));

    // Unknown token, another key and an unlisted path.
    let expired = h
        .orch
        .get_apply_diff(id, Some(w), "other", "new.txt", None)
        .await;
    assert!(matches!(expired, Err(DiffError::PreviewExpired)));
    let other_key = h
        .orch
        .get_apply_diff(id, None, &token, "new.txt", None)
        .await;
    assert!(matches!(other_key, Err(DiffError::PreviewExpired)));
    let missing = h
        .orch
        .get_apply_diff(id, Some(w), &token, "nope.txt", None)
        .await;
    assert!(matches!(missing, Err(DiffError::PathNotFound(path)) if path == "nope.txt"));

    // An edit after the preview does not change the diff (rule 41) ...
    set_folder(&h, "README.md", "user\n");
    let still = h
        .orch
        .get_apply_diff(id, Some(w), &token, "README.md", None)
        .await
        .expect("diff");
    let (diff, _) = write_diff(still.view);
    assert!(has(&diff, CodeLineKind::Removed, "# test repository"));
    assert!(!has(&diff, CodeLineKind::Removed, "user"));

    // ... and what the apply writes is decided by the token: it is stale.
    let ApplyResult::Changed(changed) = h
        .orch
        .apply_with_confirmation(id, Some(w), &token, None)
        .await
        .expect("answered")
    else {
        panic!("expected a changed preview");
    };
    assert_eq!(changed.preview.conflicts.len(), 1);
    assert!(applies_of(&h.conn, id).is_empty());
    let expired = h
        .orch
        .get_apply_diff(id, Some(w), &token, "new.txt", None)
        .await;
    assert!(
        matches!(expired, Err(DiffError::PreviewExpired)),
        "the new preview replaced the old one"
    );

    // The three views of a conflict (rule 26).
    let token = changed.preview.token.clone();
    let conflict = h
        .orch
        .get_apply_diff(id, Some(w), &token, "README.md", None)
        .await
        .expect("diff");
    let ApplyFileViewData::Conflict(views) = conflict.view else {
        panic!("expected a conflict view");
    };
    let ConflictViews {
        yours,
        agents,
        markers,
        ..
    } = *views;
    assert!(has(&yours, CodeLineKind::Removed, "# test repository"));
    assert!(has(&yours, CodeLineKind::Added, "user"));
    assert!(has(&agents, CodeLineKind::Added, "agent"));
    let MarkersViewData::WithMarkers {
        diff: marked,
        marker_lines,
    } = markers
    else {
        panic!("expected the markers view");
    };
    let flagged: Vec<String> = lines_of(&marked)
        .into_iter()
        .filter(|(_, _, marker)| *marker)
        .map(|(kind, text, _)| {
            assert_eq!(kind, CodeLineKind::Added, "{text}");
            text
        })
        .collect();
    assert!(flagged.len() >= 3, "{flagged:?}");
    assert!(
        flagged.iter().all(|text| is_marker_text(text)),
        "{flagged:?}"
    );
    assert_eq!(usize::try_from(marker_lines).unwrap(), flagged.len());
    assert!(has(&marked, CodeLineKind::Added, "agent"));
    assert!(
        !lines_of(&marked)
            .iter()
            .any(|(_, text, marker)| !marker && is_marker_text(text))
    );

    // Rule 52: nothing writes markers without the counts of this preview.
    let none = h
        .orch
        .apply_with_confirmation(id, Some(w), &token, None)
        .await
        .expect("answered");
    assert!(matches!(none, ApplyResult::Conflicts(_)), "{none:?}");
    let wrong = h
        .orch
        .apply_with_confirmation(
            id,
            Some(w),
            &token,
            Some(MarkersConfirmation {
                with_markers: 0,
                keep_yours: 1,
            }),
        )
        .await;
    assert!(
        matches!(wrong, Err(OrchestratorError::InvalidInput(_))),
        "{wrong:?}"
    );
    assert!(applies_of(&h.conn, id).is_empty());
    assert_eq!(folder_file(&h.repo, "README.md").as_deref(), Some("user\n"));

    // The confirmation is recorded with the time the core received the call.
    let before = crate::store::unix_millis();
    let ApplyResult::Applied(row) = h
        .orch
        .apply_with_confirmation(
            id,
            Some(w),
            &token,
            Some(MarkersConfirmation {
                with_markers: 1,
                keep_yours: 0,
            }),
        )
        .await
        .expect("applied")
    else {
        panic!("expected an applied result");
    };
    let after = crate::store::unix_millis();
    assert_eq!(row.mode, ApplyMode::ConflictMarkers);
    assert!((before..=after).contains(&row.created_at));
    let entries = log_of(&h.conn, id);
    let confirmed: Vec<Option<u64>> = orch_records(&entries, w)
        .into_iter()
        .filter_map(|record| match record {
            OrchestratorRecord::ApplyPrepared {
                conflicts_confirmed_at,
                ..
            } => Some(conflicts_confirmed_at),
            _ => None,
        })
        .collect();
    assert_eq!(confirmed, [Some(row.created_at)]);
    let gone = h
        .orch
        .get_apply_diff(id, Some(w), &token, "README.md", None)
        .await;
    assert!(
        matches!(gone, Err(DiffError::PreviewExpired)),
        "an apply that reached the folder drops its preview"
    );
    h.orch.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_preview_without_conflicts_is_applied_clean_whatever_the_confirmation_says() {
    let mut h = Harness::new().await;
    let (id, w) = one_worker(&mut h, &writes(&[("new.txt", "n\n")], true)).await;
    let token = h
        .orch
        .preview_apply(id, Some(w))
        .await
        .expect("preview")
        .preview
        .token;
    let ApplyResult::Applied(row) = h
        .orch
        .apply_with_confirmation(
            id,
            Some(w),
            &token,
            Some(MarkersConfirmation {
                with_markers: 3,
                keep_yours: 4,
            }),
        )
        .await
        .expect("applied")
    else {
        panic!("expected an applied result");
    };
    assert_eq!(row.mode, ApplyMode::Clean);
    let entries = log_of(&h.conn, id);
    assert!(orch_records(&entries, w).iter().any(|record| matches!(
        record,
        OrchestratorRecord::ApplyPrepared {
            conflicts_confirmed_at: None,
            ..
        }
    )));
    assert_eq!(folder_file(&h.repo, "new.txt").as_deref(), Some("n\n"));
    h.orch.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn apply_diffs_of_kept_conflicts_unchanged_files_and_renames() {
    let mut h = Harness::new().await;
    let scenario = writes(&[("README.md", "agent\n"), ("same.txt", "s\n")], true);
    let (id, w) = one_worker(&mut h, &scenario).await;
    // The user deleted the file the agent edited, and already has the agent's other file.
    std::fs::remove_file(h.repo.path().join("README.md")).expect("delete");
    set_folder(&h, "same.txt", "s\n");
    let preview = h.orch.preview_apply(id, Some(w)).await.expect("preview");
    let token = preview.preview.token.clone();
    assert_eq!(preview.preview.unchanged, ["same.txt"]);

    let same = h
        .orch
        .get_apply_diff(id, Some(w), &token, "same.txt", None)
        .await
        .expect("diff");
    assert_eq!(same.view, ApplyFileViewData::AlreadyInFolder);
    let kept = h
        .orch
        .get_apply_diff(id, Some(w), &token, "README.md", None)
        .await
        .expect("diff");
    let ApplyFileViewData::Conflict(views) = kept.view else {
        panic!("expected a conflict view");
    };
    let ConflictViews {
        conflict,
        yours,
        agents,
        markers,
    } = *views;
    assert_eq!(conflict.kind, crate::apply::ConflictKind::DeletedByYou);
    assert_eq!(yours.change, CodeChange::Deleted);
    assert_eq!(agents.change, CodeChange::Modified);
    assert!(matches!(
        markers,
        MarkersViewData::KeepsYours {
            agent_version: Some(_)
        }
    ));
    h.orch.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_renamed_by_the_user_is_shown_at_its_new_name() {
    let mut h = Harness::new().await;
    let (id, w) = one_worker(&mut h, &writes(&[("README.md", "agent\n")], true)).await;
    h.repo.git(&["mv", "README.md", "DOCS.md"]);
    let token = h
        .orch
        .preview_apply(id, Some(w))
        .await
        .expect("preview")
        .preview
        .token;
    let answer = h
        .orch
        .get_apply_diff(id, Some(w), &token, "README.md", None)
        .await
        .expect("diff");
    let ApplyFileViewData::Conflict(views) = answer.view else {
        panic!("expected a conflict view");
    };
    let ConflictViews {
        conflict, yours, ..
    } = *views;
    assert_eq!(conflict.kind, crate::apply::ConflictKind::RenamedByYou);
    assert_eq!(yours.path, "DOCS.md");
    assert_eq!(yours.old_path.as_deref(), Some("README.md"));
    assert_eq!(yours.change, CodeChange::Renamed);
    h.orch.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worker_diff_is_read_from_the_worktree_then_from_the_recorded_commit() {
    let mut h = Harness::new().await;
    let scenario = writes(&[("x.txt", "x\n"), ("README.md", "changed\n")], true);
    let (id, w) = one_worker(&mut h, &scenario).await;
    let source = ChangeSource::Worker(w);
    let events = read::max_event_id(&h.conn).expect("event id");

    let added = h
        .orch
        .get_change_diff(id, source, "x.txt", false)
        .await
        .expect("diff");
    assert_eq!(added.read_from, ReadFrom::Worktree);
    assert!(!added.uncommitted_unavailable);
    assert_eq!(added.diff.change, CodeChange::Added);
    assert!(has(&added.diff, CodeLineKind::Added, "x"));
    let readme = h
        .orch
        .get_change_diff(id, source, "README.md", true)
        .await
        .expect("diff");
    assert!(has(
        &readme.diff,
        CodeLineKind::Removed,
        "# test repository"
    ));
    assert!(matches!(
        readme.diff.body,
        CodeDiffBody::Text {
            whole_file: true,
            ..
        }
    ));
    let unlisted = h.orch.get_change_diff(id, source, "nope.txt", false).await;
    assert!(matches!(unlisted, Err(DiffError::PathNotFound(_))));

    // Neither method writes an entry or waits for the repository lock (rule 47).
    let lock = h
        .orch
        .inner
        .registry()
        .pinned_repo_lock(&PathBuf::from(&h.repo.path()));
    let guard = lock.lock().await;
    let held = tokio::time::timeout(
        Duration::from_secs(20),
        h.orch.get_change_diff(id, source, "x.txt", false),
    )
    .await
    .expect("does not wait for the repository lock")
    .expect("diff");
    assert_eq!(held, added);
    drop(guard);

    // After the clean-up of the worker's folder the same diff comes from its commit.
    let row = h.row(w);
    h.repo
        .git(&["worktree", "remove", "--force", &row.worktree_path]);
    let from_commit = h
        .orch
        .get_change_diff(id, source, "x.txt", false)
        .await
        .expect("diff");
    assert_eq!(
        from_commit.read_from,
        ReadFrom::Commit(row.result_commit.clone().expect("recorded"))
    );
    assert_eq!(from_commit.diff, added.diff);
    assert_eq!(read::max_event_id(&h.conn).expect("event id"), events);
    h.orch.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_running_worker_has_no_diff_yet() {
    let mut h = Harness::new().await;
    let created = h.create(vec![task("hangs", &hang())], 1).await;
    let (id, w) = (created.orchestration.id, created.workers[0].id);
    h.wait_state(w, WorkerState::Running).await;
    let running = h
        .orch
        .get_change_diff(id, ChangeSource::Worker(w), "a.txt", false)
        .await;
    assert!(matches!(
        running,
        Err(DiffError::Orchestrator(OrchestratorError::Conflict { .. }))
    ));
    h.orch.cancel(w).await.expect("cancel");
    h.wait_final(w).await;
    h.orch.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worker_diff_follows_the_working_tree_form_of_the_files() {
    let mut h = Harness::new().await;
    h.repo.write(".gitattributes", b"*.txt text eol=crlf\n");
    h.repo.commit_all("attributes");
    let (id, w) = one_worker(&mut h, &writes(&[("x.txt", "a\r\nb\r\n")], true)).await;
    let source = ChangeSource::Worker(w);
    let from_worktree = h
        .orch
        .get_change_diff(id, source, "x.txt", false)
        .await
        .expect("diff");
    h.repo
        .git(&["worktree", "remove", "--force", &h.row(w).worktree_path]);
    let from_commit = h
        .orch
        .get_change_diff(id, source, "x.txt", false)
        .await
        .expect("diff");
    assert!(matches!(from_commit.read_from, ReadFrom::Commit(_)));
    assert_eq!(from_commit.diff, from_worktree.diff);
    assert!(has(&from_worktree.diff, CodeLineKind::Added, "a"));
    h.orch.shutdown().await;
}

fn unavailable_reason(data: &diff::ChangeDiffData) -> DiffUnavailableReason {
    assert_eq!(data.read_from, ReadFrom::None);
    match &data.diff.body {
        CodeDiffBody::Unavailable { reason, message } => {
            assert_eq!(message, reason.message());
            *reason
        }
        other => panic!("expected an unavailable body, got {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn every_unavailable_reason_of_a_worker_diff() {
    let mut h = Harness::new().await;
    let created = h
        .create(
            vec![
                task("gc", &writes(&[("a.txt", "a\n")], true)),
                task("unrecorded", &writes(&[("b.txt", "b\n")], true)),
                task("loose", &writes(&[("c.txt", "c\n")], false)),
                task("linked", &writes(&[("sub/f.txt", "f\n")], false)),
            ],
            4,
        )
        .await;
    h.wait_all_final(&created).await;
    let id = created.orchestration.id;
    let [gc, unrecorded, loose, linked] = [0, 1, 2, 3].map(|i| created.workers[i].id);
    let diff_of = |worker: WorkerId, path: &'static str| {
        h.orch
            .get_change_diff(id, ChangeSource::Worker(worker), path, false)
    };

    // Outside the folder: a directory on the way became a symbolic link.
    let worktree = PathBuf::from(h.row(linked).worktree_path);
    std::fs::remove_dir_all(worktree.join("sub")).expect("remove");
    let away = tempfile::tempdir().expect("elsewhere");
    std::os::unix::fs::symlink(away.path(), worktree.join("sub")).expect("link");
    let data = diff_of(linked, "sub/f.txt").await.expect("answered");
    assert_eq!(
        unavailable_reason(&data),
        DiffUnavailableReason::OutsideFolder
    );

    // Clean up every worker's folder.
    for worker in [gc, unrecorded, loose, linked] {
        h.repo.git(&[
            "worktree",
            "remove",
            "--force",
            &h.row(worker).worktree_path,
        ]);
    }

    // Uncommitted files left with the folder (rule 44).
    let data = diff_of(loose, "c.txt").await.expect("answered");
    assert_eq!(
        unavailable_reason(&data),
        DiffUnavailableReason::UncommittedGone
    );
    assert!(data.uncommitted_unavailable);

    // The repository no longer has the commit: its branch is gone and git cleaned up.
    h.repo.git(&["branch", "-D", &h.row(gc).branch]);
    h.repo.git(&["reflog", "expire", "--expire=now", "--all"]);
    h.repo.git(&["gc", "--quiet", "--prune=now"]);
    let data = diff_of(gc, "a.txt").await.expect("answered");
    assert_eq!(
        unavailable_reason(&data),
        DiffUnavailableReason::CommitMissing
    );
    assert!(!data.uncommitted_unavailable);

    // A worker of an older version: nothing was recorded and the branch is gone.
    let db = rusqlite::Connection::open(h.orch.db_path().expect("path")).expect("database");
    db.execute(
        "UPDATE workers SET result_commit = NULL, leftover_commit = NULL WHERE id = ?1",
        rusqlite::params![unrecorded],
    )
    .expect("update");
    h.repo.git(&["branch", "-D", &h.row(unrecorded).branch]);
    let data = diff_of(unrecorded, "b.txt").await.expect("answered");
    assert_eq!(
        unavailable_reason(&data),
        DiffUnavailableReason::NoRecordedCommit
    );

    // The repository itself is gone.
    let git_dir = h.repo.path().join(".git");
    let hidden = h.repo.path().join(".git-away");
    std::fs::rename(&git_dir, &hidden).expect("hide");
    let data = diff_of(gc, "a.txt").await.expect("answered");
    assert_eq!(
        unavailable_reason(&data),
        DiffUnavailableReason::RepositoryMissing
    );
    std::fs::rename(&hidden, &git_dir).expect("restore");
    h.orch.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_branch_diff_compares_the_base_with_the_summarized_tip() {
    let mut h = Harness::new().await;
    let (id, w) = one_worker(&mut h, &writes(&[("a.txt", "a\n")], true)).await;
    let base = read::orchestration(&h.conn, id)
        .expect("query")
        .expect("row")
        .base_commit;
    h.repo.git(&["checkout", "-q", "-b", "side"]);
    h.repo.write("side.txt", b"s\n");
    h.repo.write("README.md", b"# side\n");
    let tip = h.repo.commit_all("side work");
    h.repo.git(&["checkout", "-q", "main"]);
    let summary = SummaryRow {
        id: SummaryId::new(),
        orchestration_id: id,
        round: 1,
        plan_version: 1,
        body: json!({ "recommendation": "merge" }),
        changed_files: vec![
            crate::log::BranchFile {
                path: "side.txt".into(),
                status: crate::log::ChangedFileStatus::Added,
                added: Some(1),
                removed: Some(0),
                old_path: None,
            },
            crate::log::BranchFile {
                path: "README.md".into(),
                status: crate::log::ChangedFileStatus::Modified,
                added: Some(1),
                removed: Some(1),
                old_path: None,
            },
        ],
        branch_commit: tip.clone(),
        state: SummaryState::Pending,
        feedback: None,
        created_at: 1,
        decided_at: None,
        last_event_id: 0,
    };
    let summary_id = summary.id;
    h.orch
        .inner
        .write_changes(
            id,
            vec![leader::entry(
                w,
                OrchestratorRecord::UndoStarted {
                    apply_id: crate::id::ApplyId::new(),
                },
            )],
            vec![RowChange::InsertSummary(summary)],
        )
        .await
        .expect("summary inserted");

    let source = ChangeSource::Branch(summary_id);
    let added = h
        .orch
        .get_change_diff(id, source, "side.txt", false)
        .await
        .expect("diff");
    assert_eq!(added.read_from, ReadFrom::Commit(tip.clone()));
    assert_eq!(added.diff.change, CodeChange::Added);
    let readme = h
        .orch
        .get_change_diff(id, source, "README.md", false)
        .await
        .expect("diff");
    assert!(has(
        &readme.diff,
        CodeLineKind::Removed,
        "# test repository"
    ));
    assert!(has(&readme.diff, CodeLineKind::Added, "# side"));
    let unlisted = h.orch.get_change_diff(id, source, "a.txt", false).await;
    assert!(matches!(unlisted, Err(DiffError::PathNotFound(_))));
    let unknown = h
        .orch
        .get_change_diff(
            id,
            ChangeSource::Branch(SummaryId::new()),
            "side.txt",
            false,
        )
        .await;
    assert!(matches!(
        unknown,
        Err(DiffError::Orchestrator(OrchestratorError::Leader(_)))
    ));

    // The tip is gone from the repository.
    h.repo.git(&["branch", "-D", "side"]);
    h.repo.git(&["reflog", "expire", "--expire=now", "--all"]);
    h.repo.git(&["gc", "--quiet", "--prune=now"]);
    let gone = h
        .orch
        .get_change_diff(id, source, "side.txt", false)
        .await
        .expect("answered");
    assert_eq!(
        unavailable_reason(&gone),
        DiffUnavailableReason::CommitMissing
    );
    let _ = base;
    h.orch.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worker_diff_falls_back_to_the_branch_tip_when_the_recorded_commit_is_gone() {
    let mut h = Harness::new().await;
    let (id, w) = one_worker(&mut h, &writes(&[("a.txt", "a\n")], true)).await;
    let row = h.row(w);
    h.repo
        .git(&["worktree", "remove", "--force", &row.worktree_path]);
    // The recorded commit is not in the repository; the branch still points at the result.
    let db = rusqlite::Connection::open(h.orch.db_path().expect("path")).expect("database");
    db.execute(
        "UPDATE workers SET result_commit = ?2, leftover_commit = NULL WHERE id = ?1",
        rusqlite::params![w, "1".repeat(40)],
    )
    .expect("update");
    let tip = h.repo.git(&["rev-parse", &row.branch]).trim().to_owned();
    let data = h
        .orch
        .get_change_diff(id, ChangeSource::Worker(w), "a.txt", false)
        .await
        .expect("diff");
    assert_eq!(data.read_from, ReadFrom::Commit(tip));
    assert!(has(&data.diff, CodeLineKind::Added, "a"));
    h.orch.shutdown().await;
}

// ---- first commit: the offer, the operations, the claim (spec 17.2, 17.6, 17.7) -------------

pub(in crate::orchestrator) mod first_commit_ops {
    use std::ffi::OsStr;

    use super::*;
    use crate::first_commit as engine;
    use crate::orchestrator::first_commit::{
        FirstCommitError, FirstCommitOffer, FirstCommitResult, MakeFirstCommit,
    };

    /// A temporary world for the first commit: a global git config, a home folder and the
    /// folders to commit in, all apart from the machine's configuration.
    pub(in crate::orchestrator) struct World {
        _root: TempDir,
        home: PathBuf,
        work: PathBuf,
        gitconfig: PathBuf,
    }

    impl World {
        pub(in crate::orchestrator) fn new() -> Self {
            let root = tempfile::tempdir().expect("temporary directory");
            let base = root.path().canonicalize().expect("canonical root");
            let world = Self {
                home: base.join("home"),
                work: base.join("work"),
                gitconfig: base.join("gitconfig"),
                _root: root,
            };
            std::fs::create_dir_all(&world.home).expect("home");
            std::fs::create_dir_all(&world.work).expect("work");
            std::fs::write(&world.gitconfig, "[init]\n\tdefaultBranch = main\n").expect("config");
            world
        }

        pub(in crate::orchestrator) fn folder(&self, name: &str) -> PathBuf {
            let path = self.work.join(name);
            std::fs::create_dir_all(&path).expect("folder");
            path
        }

        pub(in crate::orchestrator) fn config(&self, data: &Path) -> engine::Config {
            let git = crate::git::Git::default().with_env(&[
                ("GIT_CONFIG_NOSYSTEM", OsStr::new("1")),
                ("GIT_CONFIG_GLOBAL", self.gitconfig.as_os_str()),
                ("HOME", self.home.as_os_str()),
                ("XDG_CONFIG_HOME", self.home.join(".config").as_os_str()),
            ]);
            let mut config = engine::Config::new(
                git,
                data.to_path_buf(),
                Duration::from_secs(60),
                Duration::from_secs(120),
            );
            config.env = Arc::new(|_| None);
            config.home = Some(self.home.clone());
            config
        }

        /// Runs git in `dir`, isolated.
        pub(in crate::orchestrator) fn git(&self, dir: &Path, args: &[&str]) -> String {
            let global = self.gitconfig.to_string_lossy().into_owned();
            let home = self.home.to_string_lossy().into_owned();
            let envs = [
                ("GIT_CONFIG_GLOBAL", global.as_str()),
                ("HOME", home.as_str()),
            ];
            let out = crate::support::repo::git_env(dir, args, &envs, None);
            assert!(
                out.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8(out.stdout).expect("utf-8")
        }

        /// A commit by the user in `dir`.
        pub(in crate::orchestrator) fn commit(&self, dir: &Path, extra: &[&str]) {
            let mut args = vec![
                "-c",
                "user.name=Ana",
                "-c",
                "user.email=ana@example.com",
                "commit",
                "-q",
            ];
            args.extend_from_slice(extra);
            self.git(dir, &args);
        }
    }

    async fn harness(world: &World) -> Harness {
        let h = Harness::new().await;
        h.orch.use_first_commit_config(world.config(h.data.path()));
        h
    }

    pub(in crate::orchestrator) fn request(folder: &Path, token: &str) -> MakeFirstCommit {
        MakeFirstCommit {
            folder: folder.to_path_buf(),
            token: token.to_owned(),
            name: "Ana".to_owned(),
            email: "ana@example.com".to_owned(),
            files_checked: false,
        }
    }

    /// Previews and commits the folder; returns the commit id.
    async fn first_commit(h: &Harness, folder: &Path) -> String {
        let previewed = h.orch.preview_first_commit(folder).await.expect("preview");
        match h
            .orch
            .make_first_commit(request(folder, &previewed.preview.token))
            .await
            .expect("commit")
        {
            FirstCommitResult::Committed(made) => made.commit,
            other => panic!("expected a commit, got {other:?}"),
        }
    }

    fn orchestration_in(h: &Harness, folder: &Path) -> NewOrchestration {
        let mut input = h.input(hanging_tasks(1), 1);
        input.repo_path = folder.display().to_string();
        input
    }

    fn note_of(h: &Harness, id: OrchestrationId) -> Option<crate::store::rows::FirstCommitRow> {
        read::first_commit_of(&h.conn, id).expect("query")
    }

    fn attempts(data: &Path) -> usize {
        std::fs::read_dir(data.join("first-commit")).map_or(0, Iterator::count)
    }

    // ---- the offer (17.2) -------------------------------------------------------------------

    #[tokio::test(flavor = "multi_thread")]
    async fn the_two_refusals_carry_the_offer_of_each_row() {
        let world = World::new();
        let h = harness(&world).await;

        let plain = world.folder("plain").canonicalize().expect("canonical");
        match h.orch.preflight_repository(&plain).await {
            Err(OrchestratorError::RepoNotGit { offer, .. }) => assert_eq!(
                offer,
                Some(FirstCommitOffer::Offered {
                    folder: plain.clone(),
                    init: true
                })
            ),
            other => panic!("{other:?}"),
        }

        let unborn = world.folder("unborn");
        world.git(&unborn, &["init", "-q"]);
        let unborn = unborn.canonicalize().expect("canonical");
        match h.orch.preflight_repository(&unborn).await {
            Err(OrchestratorError::RepoNoCommits { offer, .. }) => assert_eq!(
                offer,
                Some(FirstCommitOffer::Offered {
                    folder: unborn.clone(),
                    init: false
                })
            ),
            other => panic!("{other:?}"),
        }

        let inside = unborn.join("sub");
        std::fs::create_dir(&inside).expect("sub");
        match h.orch.preflight_repository(&inside).await {
            Err(OrchestratorError::RepoNoCommits { offer, .. }) => assert_eq!(
                offer,
                Some(FirstCommitOffer::InsideRepository {
                    root: unborn.clone()
                })
            ),
            other => panic!("{other:?}"),
        }

        // The user's home folder: protected.
        let mut config = world.config(h.data.path());
        config.home = Some(plain.clone());
        h.orch.use_first_commit_config(config);
        match h.orch.preflight_repository(&plain).await {
            Err(OrchestratorError::RepoNotGit { offer, .. }) => assert_eq!(
                offer,
                Some(FirstCommitOffer::ProtectedFolder {
                    reason: engine::Protected::Home
                })
            ),
            other => panic!("{other:?}"),
        }

        // A bare repository and a missing folder keep their errors.
        let bare = world.folder("bare");
        world.git(&bare, &["init", "-q", "--bare"]);
        assert!(matches!(
            h.orch.preflight_repository(&bare).await,
            Err(OrchestratorError::RepoBare { .. })
        ));
        assert!(matches!(
            h.orch
                .preflight_repository(&world.work.join("missing"))
                .await,
            Err(OrchestratorError::RepoNotFound { .. })
        ));
        h.orch.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn creation_refuses_with_the_offer_and_writes_nothing() {
        let world = World::new();
        let h = harness(&world).await;
        let plain = world.folder("plain").canonicalize().expect("canonical");
        match h.orch.create(orchestration_in(&h, &plain)).await {
            Err(OrchestratorError::RepoNotGit { offer, .. }) => {
                assert!(matches!(
                    offer,
                    Some(FirstCommitOffer::Offered { init: true, .. })
                ));
            }
            other => panic!("{:?}", other.map(|_| ())),
        }
        assert_eq!(read::max_event_id(&h.conn).expect("cursor"), 0);
        h.orch.shutdown().await;
    }

    // ---- the operations (17.7) --------------------------------------------------------------

    #[tokio::test(flavor = "multi_thread")]
    async fn entries_come_from_the_cache_by_folder_and_recursively() {
        let world = World::new();
        let h = harness(&world).await;
        let folder = world.folder("project");
        std::fs::create_dir_all(folder.join("src/deep")).expect("dirs");
        std::fs::write(folder.join("README.md"), "hi\n").expect("file");
        std::fs::write(folder.join("src/main.rs"), "fn main() {}\n").expect("file");
        std::fs::write(folder.join("src/deep/x.txt"), "x\n").expect("file");

        let previewed = h.orch.preview_first_commit(&folder).await.expect("preview");
        let token = previewed.preview.token.clone();
        assert_eq!(previewed.preview.files, 3);
        let top = h
            .orch
            .first_commit_entries(&folder, &token, "", false)
            .await
            .expect("top");
        let names: Vec<_> = top.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["src", "README.md"]);
        let src = h
            .orch
            .first_commit_entries(&folder, &token, "src", false)
            .await
            .expect("src");
        assert_eq!(src.len(), 2);
        let all = h
            .orch
            .first_commit_entries(&folder, &token, "src", true)
            .await
            .expect("recursive");
        assert_eq!(all.len(), 2, "files only: main.rs and deep/x.txt");
        assert!(matches!(
            h.orch
                .first_commit_entries(&folder, &token, "nope", false)
                .await,
            Err(FirstCommitError::DirNotFound(_))
        ));
        assert!(matches!(
            h.orch
                .first_commit_entries(&folder, "another token", "", false)
                .await,
            Err(FirstCommitError::PreviewExpired)
        ));
        // Nothing was written in the folder, and no attempt folder is left.
        assert!(!folder.join(".git").exists());
        assert_eq!(attempts(h.data.path()), 0);
        h.orch.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_new_preview_replaces_the_cached_one_and_a_commit_removes_it() {
        let world = World::new();
        let h = harness(&world).await;
        let folder = world.folder("project");
        std::fs::write(folder.join("a.txt"), "a\n").expect("file");
        let first = h.orch.preview_first_commit(&folder).await.expect("preview");
        std::fs::write(folder.join("b.txt"), "b\n").expect("file");
        let second = h.orch.preview_first_commit(&folder).await.expect("preview");
        assert_ne!(first.preview.token, second.preview.token);
        assert!(matches!(
            h.orch
                .first_commit_entries(&folder, &first.preview.token, "", false)
                .await,
            Err(FirstCommitError::PreviewExpired)
        ));
        let made = h
            .orch
            .make_first_commit(request(&folder, &second.preview.token))
            .await
            .expect("commit");
        assert!(matches!(made, FirstCommitResult::Committed(_)));
        assert!(matches!(
            h.orch
                .first_commit_entries(&folder, &second.preview.token, "", false)
                .await,
            Err(FirstCommitError::PreviewExpired)
        ));
        h.orch.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_changed_folder_answers_changed_and_caches_the_new_preview() {
        let world = World::new();
        let h = harness(&world).await;
        let folder = world.folder("project");
        std::fs::write(folder.join("a.txt"), "a\n").expect("file");
        let previewed = h.orch.preview_first_commit(&folder).await.expect("preview");
        std::fs::write(folder.join("late.txt"), "late\n").expect("file");
        let result = h
            .orch
            .make_first_commit(request(&folder, &previewed.preview.token))
            .await
            .expect("answer");
        let FirstCommitResult::Changed(changed) = result else {
            panic!("expected changed");
        };
        assert_eq!(changed.preview.files, 2);
        assert!(!folder.join(".git").exists(), "not even git init");
        let top = h
            .orch
            .first_commit_entries(&folder, &changed.preview.token, "", false)
            .await
            .expect("entries of the new preview");
        assert_eq!(top.len(), 2);
        h.orch.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_commit_writes_one_note_without_the_identity() {
        let world = World::new();
        let h = harness(&world).await;
        let folder = world.folder("project").canonicalize().expect("canonical");
        std::fs::write(folder.join("a.txt"), "a\n").expect("file");
        let commit = first_commit(&h, &folder).await;
        let key = folder.to_string_lossy().into_owned();
        let notes = read::first_commit_candidates(&h.conn, &key).expect("notes");
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].commit_id, commit);
        assert_eq!(notes[0].branch, "main");
        assert_eq!(notes[0].files, 1);
        let db = std::fs::read(h.orch.db_path().expect("path")).expect("database");
        assert!(
            !String::from_utf8_lossy(&db).contains("ana@example.com"),
            "the identity is never stored"
        );
        h.orch.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_cancelled_preview_answers_cancelled_and_leaves_no_attempt() {
        let world = World::new();
        let h = harness(&world).await;
        let folder = world.folder("project");
        std::fs::write(folder.join("a.txt"), "a\n").expect("file");
        // Hold the folder's lock so the preview waits, then cancel it there.
        let canonical = folder.canonicalize().expect("canonical");
        let lock = h.orch.inner.registry().pinned_repo_lock(&canonical);
        let guard = lock.lock().await;
        let (result, cancelled) = tokio::join!(h.orch.preview_first_commit(&folder), async {
            for _ in 0..500 {
                if h.orch.cancel_first_commit_preview(&folder).await {
                    return true;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            false
        });
        drop(guard);
        assert!(cancelled, "a preview was in flight");
        assert!(matches!(
            result,
            Err(FirstCommitError::Engine(engine::Error::Cancelled))
        ));
        assert!(!h.orch.cancel_first_commit_preview(&folder).await);
        assert!(!folder.join(".git").exists());
        assert_eq!(attempts(h.data.path()), 0);
        h.orch.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_preview_waits_for_the_folders_lock() {
        let world = World::new();
        let h = harness(&world).await;
        let folder = world.folder("project");
        std::fs::write(folder.join("a.txt"), "a\n").expect("file");
        let canonical = folder.canonicalize().expect("canonical");
        let lock = h.orch.inner.registry().pinned_repo_lock(&canonical);
        let guard = lock.lock().await;
        {
            let mut preview = std::pin::pin!(h.orch.preview_first_commit(&folder));
            let waited = tokio::time::timeout(Duration::from_millis(300), &mut preview).await;
            assert!(waited.is_err(), "the preview waits for the folder's lock");
            drop(guard);
            preview
                .await
                .expect("the preview runs once the lock is free");
        }
        h.orch.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_commit_made_by_the_user_meanwhile_answers_already_has_commit() {
        let world = World::new();
        let h = harness(&world).await;
        let folder = world.folder("project").canonicalize().expect("canonical");
        std::fs::write(folder.join("a.txt"), "a\n").expect("file");
        let previewed = h.orch.preview_first_commit(&folder).await.expect("preview");
        world.git(&folder, &["init", "-q"]);
        world.git(&folder, &["add", "a.txt"]);
        world.commit(&folder, &["-m", "mine"]);
        let head = world.git(&folder, &["rev-parse", "HEAD"]).trim().to_owned();
        match h
            .orch
            .make_first_commit(request(&folder, &previewed.preview.token))
            .await
            .expect("answer")
        {
            FirstCommitResult::AlreadyHasCommit {
                head_ref,
                head_commit,
            } => {
                assert_eq!(head_ref.as_deref(), Some("main"));
                assert_eq!(head_commit, head);
            }
            other => panic!("{other:?}"),
        }
        let key = folder.to_string_lossy().into_owned();
        assert!(
            read::first_commit_candidates(&h.conn, &key)
                .expect("notes")
                .is_empty()
        );
        h.orch.shutdown().await;
    }

    // ---- the claim (17.6) -------------------------------------------------------------------

    #[tokio::test(flavor = "multi_thread")]
    async fn the_first_orchestration_claims_the_note_and_no_other_does() {
        let world = World::new();
        let h = harness(&world).await;
        let folder = world.folder("project").canonicalize().expect("canonical");
        std::fs::write(folder.join("a.txt"), "a\n").expect("file");
        let commit = first_commit(&h, &folder).await;

        let first = h
            .orch
            .create(orchestration_in(&h, &folder))
            .await
            .expect("created");
        let note = note_of(&h, first.orchestration.id).expect("the note is claimed");
        assert_eq!(note.commit_id, commit);
        assert!(note.claimed_at.is_some());
        assert_eq!(note.orchestration_id, Some(first.orchestration.id));

        let second = h
            .orch
            .create(orchestration_in(&h, &folder))
            .await
            .expect("created");
        assert!(note_of(&h, second.orchestration.id).is_none());
        h.orch.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_note_whose_commit_is_an_ancestor_of_the_base_is_claimed() {
        let world = World::new();
        let h = harness(&world).await;
        let folder = world.folder("project").canonicalize().expect("canonical");
        std::fs::write(folder.join("a.txt"), "a\n").expect("file");
        let commit = first_commit(&h, &folder).await;
        std::fs::write(folder.join("b.txt"), "b\n").expect("file");
        world.git(&folder, &["add", "b.txt"]);
        world.commit(&folder, &["-m", "second"]);
        let created = h
            .orch
            .create(orchestration_in(&h, &folder))
            .await
            .expect("created");
        assert_ne!(created.orchestration.base_commit, commit);
        let note = note_of(&h, created.orchestration.id).expect("claimed through history");
        assert_eq!(note.commit_id, commit);
        h.orch.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_amended_first_commit_is_not_shown() {
        let world = World::new();
        let h = harness(&world).await;
        let folder = world.folder("project").canonicalize().expect("canonical");
        std::fs::write(folder.join("a.txt"), "a\n").expect("file");
        first_commit(&h, &folder).await;
        world.commit(&folder, &["--amend", "-m", "Amended"]);
        let created = h
            .orch
            .create(orchestration_in(&h, &folder))
            .await
            .expect("created");
        assert!(note_of(&h, created.orchestration.id).is_none());
        let key = folder.to_string_lossy().into_owned();
        assert_eq!(
            read::first_commit_candidates(&h.conn, &key)
                .expect("notes")
                .len(),
            1,
            "the note stays unclaimed"
        );
        h.orch.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_newer_note_that_is_not_in_the_history_is_skipped() {
        let world = World::new();
        let h = harness(&world).await;
        let folder = world.folder("project").canonicalize().expect("canonical");
        std::fs::write(folder.join("a.txt"), "a\n").expect("file");
        let commit = first_commit(&h, &folder).await;
        let (ack, answer) = oneshot::channel();
        h.orch
            .inner
            .send(WriteMsg::InsertFirstCommit {
                row: crate::store::rows::FirstCommitRow {
                    id: crate::id::FirstCommitId::new(),
                    folder: folder.to_string_lossy().into_owned(),
                    commit_id: "1".repeat(40),
                    branch: "main".to_owned(),
                    files: 1,
                    made_at: u64::MAX / 2,
                    orchestration_id: None,
                    claimed_at: None,
                },
                ack,
            })
            .await
            .expect("send");
        answer.await.expect("ack").expect("written");
        let created = h
            .orch
            .create(orchestration_in(&h, &folder))
            .await
            .expect("created");
        let note = note_of(&h, created.orchestration.id).expect("claimed");
        assert_eq!(note.commit_id, commit);
        h.orch.shutdown().await;
    }

    // ---- recovery (17.5) --------------------------------------------------------------------

    #[tokio::test(flavor = "multi_thread")]
    async fn recovery_completes_a_crashed_commit_and_writes_its_note() {
        let world = World::new();
        let data = tempfile::tempdir().expect("data dir");
        let folder = world.folder("project").canonicalize().expect("canonical");
        std::fs::write(folder.join("a.txt"), "a\n").expect("file");
        // A commit that "crashes" right after git committed: its attempt folder is left.
        let crashing = engine::FirstCommitEngine::new(world.config(data.path()))
            .with_fault(engine::Fault::Commit);
        let cancel = CancellationToken::new();
        let preview = crashing.preview(&folder, &cancel).await.expect("preview");
        let _ = crashing
            .commit(&engine::CommitRequest {
                folder: folder.clone(),
                token: preview.token.clone(),
                name: "Ana".to_owned(),
                email: "ana@example.com".to_owned(),
                files_checked: false,
            })
            .await;
        let commit = world.git(&folder, &["rev-parse", "HEAD"]).trim().to_owned();
        assert_eq!(
            attempts(data.path()),
            1,
            "the crash left its attempt folder"
        );

        let orch = Orchestrator::open(config(data.path()), Handle::current())
            .await
            .expect("opens");
        assert_eq!(
            orch.recovery().completed_first_commits,
            std::slice::from_ref(&commit)
        );
        let conn = orch.reader().expect("reader");
        let key = folder.to_string_lossy().into_owned();
        let notes = read::first_commit_candidates(&conn, &key).expect("notes");
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].commit_id, commit);
        assert_eq!(attempts(data.path()), 0);
        orch.shutdown().await;
    }
}

// ---- the first commit preview cache (17.7) --------------------------------------------------

mod first_commit_cache {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use crate::first_commit::Entries;
    use crate::orchestrator::first_commit::{PREVIEW_FOLDERS, PREVIEW_IDLE, State};

    fn entries() -> Arc<Entries> {
        Arc::new(Entries::new(Vec::new()))
    }

    #[test]
    fn an_entry_needs_its_token_and_expires_after_thirty_minutes_unused() {
        let mut state = State::default();
        let folder = PathBuf::from("/work/a");
        let start = Instant::now();
        state.insert(start, folder.clone(), "t1".into(), entries());
        assert!(state.get(start, &folder, "other").is_none());
        let used = start + PREVIEW_IDLE - Duration::from_secs(1);
        assert!(state.get(used, &folder, "t1").is_some(), "a use keeps it");
        let late = used + PREVIEW_IDLE - Duration::from_secs(1);
        assert!(state.get(late, &folder, "t1").is_some());
        let expired = late + PREVIEW_IDLE + Duration::from_secs(1);
        assert!(state.get(expired, &folder, "t1").is_none());
        assert_eq!(state.cached_folders(), 0);
    }

    #[test]
    fn a_new_preview_replaces_the_folders_and_the_least_recently_used_folder_goes_first() {
        let mut state = State::default();
        let start = Instant::now();
        let folder = |n: usize| PathBuf::from(format!("/work/{n}"));
        state.insert(start, folder(0), "old".into(), entries());
        state.insert(start, folder(0), "new".into(), entries());
        assert!(state.get(start, &folder(0), "old").is_none());
        assert!(state.get(start, &folder(0), "new").is_some());
        for n in 1..=PREVIEW_FOLDERS {
            state.insert(
                start + Duration::from_secs(n as u64),
                folder(n),
                format!("t{n}"),
                entries(),
            );
        }
        assert_eq!(state.cached_folders(), PREVIEW_FOLDERS);
        let now = start + Duration::from_secs(60);
        assert!(
            state.get(now, &folder(0), "new").is_none(),
            "the oldest left"
        );
        assert!(
            state
                .get(
                    now,
                    &folder(PREVIEW_FOLDERS),
                    &format!("t{PREVIEW_FOLDERS}")
                )
                .is_some()
        );
    }

    #[test]
    fn a_new_preview_cancels_the_running_one_and_only_the_running_one_finishes() {
        let mut state = State::default();
        let folder = Path::new("/work/a");
        let (first, first_token) = state.begin(folder);
        let (second, second_token) = state.begin(folder);
        assert!(first_token.is_cancelled());
        assert!(!second_token.is_cancelled());
        state.finish(folder, first);
        assert!(state.cancel(folder), "the second is still in flight");
        assert!(second_token.is_cancelled());
        state.finish(folder, second);
        assert!(!state.cancel(folder));
    }
}

// ---- agent configuration: sources, defaults, what Mine leaves out -----------------------------

mod agent_configuration {
    use super::*;
    use crate::adapter::ConfigSource;
    use crate::store::rows::AgentDefaults;

    /// The arguments of every spawn of `worker`.
    fn spawn_args(entries: &[LogEntry], worker: WorkerId) -> Vec<Vec<String>> {
        records(entries, worker)
            .into_iter()
            .filter_map(|record| match record {
                RunnerRecord::Spawned { args, .. } => Some(args.clone()),
                _ => None,
            })
            .collect()
    }

    fn loads_user_configuration(args: &[String]) -> bool {
        args.iter()
            .any(|arg| arg == "--setting-sources=user,project,local")
    }

    /// A launch that cannot load the user's configuration.
    struct NoUserConfig;

    impl AgentAdapter for NoUserConfig {
        fn provider(&self) -> Provider {
            Provider::ClaudeCode
        }

        fn launch_spec(&self, _request: &LaunchRequest) -> Result<LaunchSpec, LaunchError> {
            unreachable!("never launched")
        }

        fn parser(&self) -> Box<dyn StreamParser> {
            unreachable!("never launched")
        }
    }

    fn git(dir: &Path, args: &[&str]) {
        let out = crate::support::repo::git_output(dir, args, None);
        assert!(out.status.success(), "git {args:?}: {out:?}");
    }

    fn mine() -> AgentDefaults {
        AgentDefaults {
            leader: ConfigSource::Mine,
            workers: ConfigSource::Mine,
        }
    }

    #[test]
    fn mine_is_refused_for_an_adapter_without_support_on_the_workers_field() {
        let mut input = valid_input();
        input.workers_config = ConfigSource::Mine;
        let errors = validate(&input, &Limits::default(), &NoUserConfig);
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].field, "workers_config");
        assert_eq!(
            errors[0].message,
            "Claude Code cannot load your configuration yet; this role runs isolated."
        );
        // Isolated is untouched, and a supporting adapter accepts Mine.
        input.workers_config = ConfigSource::Isolated;
        assert!(validate(&input, &Limits::default(), &NoUserConfig).is_empty());
        input.workers_config = ConfigSource::Mine;
        assert!(validate(&input, &Limits::default(), &ClaudeCodeAdapter::new()).is_empty());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn create_refuses_mine_before_touching_git_or_the_store() {
        let data = tempfile::tempdir().expect("data");
        let orch = Orchestrator::open_with_adapter(
            config(data.path()),
            Handle::current(),
            Arc::new(NoUserConfig),
        )
        .await
        .expect("opens");
        let conn = orch.reader().expect("reader");
        let h = Harness {
            data,
            repo: temp_repo(),
            rx: orch.subscribe().expect("subscribe"),
            orch,
            conn,
        };
        let mut input = h.input(hanging_tasks(1), 1);
        input.workers_config = ConfigSource::Mine;
        match h.orch.create(input).await {
            Err(OrchestratorError::InvalidInput(errors)) => {
                assert_eq!(errors[0].field, "workers_config");
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(read::max_event_id(&h.conn).expect("cursor"), 0);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn defaults_start_isolated_and_are_stored_and_returned() {
        let h = Harness::new().await;
        assert_eq!(
            h.orch.agent_defaults().await.expect("defaults"),
            AgentDefaults::default()
        );
        let stored = h.orch.set_agent_defaults(mine()).await.expect("stored");
        assert_eq!(stored, mine());
        assert_eq!(h.orch.agent_defaults().await.expect("defaults"), mine());
        let again = AgentDefaults {
            leader: ConfigSource::Isolated,
            workers: ConfigSource::Mine,
        };
        h.orch.set_agent_defaults(again).await.expect("stored");
        assert_eq!(h.orch.agent_defaults().await.expect("defaults"), again);
        assert_eq!(
            read::max_event_id(&h.conn).expect("cursor"),
            0,
            "a preference writes no log entry"
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_manual_worker_launches_with_the_stored_source_whatever_the_defaults_say_later() {
        let mut h = Harness::new().await;
        let mut input = h.input(vec![task("quick", &quick("mine_worker_init.jsonl"))], 1);
        input.workers_config = ConfigSource::Mine;
        let mine_run = h.orch.create(input).await.expect("created");
        // The defaults change after creation: the stored source stays.
        h.orch
            .set_agent_defaults(AgentDefaults::default())
            .await
            .expect("stored");
        h.wait_all_final(&mine_run).await;
        let log = h.log(mine_run.orchestration.id);
        let worker = mine_run.workers[0].id;
        let spawns = spawn_args(&log, worker);
        assert_eq!(spawns.len(), 1);
        assert!(loads_user_configuration(&spawns[0]), "{:?}", spawns[0]);
        assert_eq!(
            state_of(&h.conn, worker),
            WorkerState::Succeeded,
            "the fixture replays"
        );
        assert_eq!(
            h.orchestration(mine_run.orchestration.id).workers_config,
            ConfigSource::Mine
        );

        // And the other way round: Isolated stays Isolated under Mine defaults.
        h.orch.set_agent_defaults(mine()).await.expect("stored");
        let isolated_run = h
            .create(vec![task("quick", &quick("mine_worker_init.jsonl"))], 1)
            .await;
        h.wait_all_final(&isolated_run).await;
        let log = h.log(isolated_run.orchestration.id);
        let spawns = spawn_args(&log, isolated_run.workers[0].id);
        assert_eq!(
            state_of(&h.conn, isolated_run.workers[0].id),
            WorkerState::Succeeded,
            "the fixture replays"
        );
        assert!(!loads_user_configuration(&spawns[0]), "{:?}", spawns[0]);
    }

    // ---- what Mine leaves out ----------------------------------------------------------------

    fn env_for(home: Option<&Path>, data: &Path) -> PreflightEnv {
        PreflightEnv {
            home: home.map(Path::to_path_buf),
            data_dir: data.to_path_buf(),
            claude_config_dir: None,
        }
    }

    async fn notes(repo: &Path, env: &PreflightEnv) -> UserConfigNotes {
        preflight_repository(&Git::default(), repo, env)
            .await
            .expect("preflight")
            .user_config
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn left_out_lists_untracked_and_ignored_instruction_files() {
        let repo = temp_repo();
        let data = tempfile::tempdir().expect("data");
        let env = env_for(None, data.path());
        repo.write(".gitignore", b"CLAUDE.local.md\n");
        repo.write("CLAUDE.md", b"tracked\n");
        repo.write(".claude/skills/tracked/SKILL.md", b"s\n");
        repo.write(".claude/agents/kept.md", b"a\n");
        repo.commit_all("tracked");

        let none = notes(repo.path(), &env).await;
        assert!(none.left_out.is_empty(), "{none:?}");
        assert_eq!(none.left_out_more, 0);

        repo.write("CLAUDE.local.md", b"ignored\n");
        repo.write("pkg/CLAUDE.md", b"untracked in a subfolder\n");
        repo.write(".claude/CLAUDE.md", b"c\n");
        repo.write(".claude/rules/style.md", b"r\n");
        repo.write(
            ".claude/skills/mine/SKILL.md",
            b"untracked beside a tracked one\n",
        );
        repo.write(
            ".claude/agents/mine.md",
            b"untracked beside a tracked one\n",
        );
        // No tracked file in `.claude/commands/`: the worktree has no such folder, so the
        // main checkout's is read and nothing is left out.
        repo.write(".claude/commands/deploy.md", b"c\n");
        // The main checkout's local settings always load.
        repo.write(".claude/settings.local.json", b"{}\n");
        repo.write("docs/notes.md", b"not an instruction file\n");

        let mut listed = notes(repo.path(), &env).await.left_out;
        listed.sort();
        assert_eq!(
            listed,
            [
                ".claude/CLAUDE.md",
                ".claude/agents/mine.md",
                ".claude/rules/style.md",
                ".claude/skills/mine/SKILL.md",
                "CLAUDE.local.md",
                "pkg/CLAUDE.md",
            ]
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn ignored_instruction_files_count_only_at_the_root_and_under_claude() {
        let repo = temp_repo();
        let data = tempfile::tempdir().expect("data");
        let env = env_for(None, data.path());
        repo.write(
            ".gitignore",
            b"node_modules/\nvendor/\n.claude/rules/\nCLAUDE.local.md\n",
        );
        repo.write("f.txt", b"x\n");
        repo.commit_all("init");
        repo.write("node_modules/dep/CLAUDE.md", b"a dependency's\n");
        repo.write("vendor/lib/CLAUDE.local.md", b"vendored\n");
        repo.write("CLAUDE.local.md", b"ignored at the root\n");
        repo.write(".claude/rules/r.md", b"ignored under .claude\n");
        repo.write("pkg/CLAUDE.md", b"untracked, not ignored, deeper\n");

        let mut listed = notes(repo.path(), &env).await.left_out;
        listed.sort();

        assert_eq!(
            listed,
            [".claude/rules/r.md", "CLAUDE.local.md", "pkg/CLAUDE.md"]
        );
    }

    #[test]
    fn a_failure_computing_the_notes_is_logged_and_gives_empty_notes() {
        let notes = notes_or_empty(
            Err(OrchestratorError::Task("boom".into())),
            Path::new("/repo"),
        );

        assert!(notes.left_out.is_empty() && notes.isolated_agents.is_empty());
        assert_eq!((notes.left_out_more, notes.isolated_agents_more), (0, 0));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn settings_local_json_is_never_left_out_even_with_a_tracked_claude_folder() {
        let repo = temp_repo();
        let data = tempfile::tempdir().expect("data");
        repo.write(".claude/skills/tracked/SKILL.md", b"s\n");
        repo.write(".claude/settings.json", b"{}\n");
        repo.commit_all("a tracked .claude folder");
        repo.write(".claude/settings.local.json", b"{}\n");
        let notes = notes(repo.path(), &env_for(None, data.path())).await;
        assert!(notes.left_out.is_empty(), "{notes:?}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn left_out_is_capped_at_twenty_with_the_count_of_the_rest() {
        let repo = temp_repo();
        let data = tempfile::tempdir().expect("data");
        for i in 0..27 {
            repo.write(&format!(".claude/rules/rule-{i:02}.md"), b"r\n");
        }
        let notes = notes(repo.path(), &env_for(None, data.path())).await;
        assert_eq!(notes.left_out.len(), LEFT_OUT_MAX);
        assert_eq!(notes.left_out_more, 7);
        assert_eq!(notes.left_out[0], ".claude/rules/rule-00.md");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn instruction_files_above_the_repository_count_unless_they_are_above_the_worktrees_too()
    {
        // outer/            CLAUDE.md  (above the repository and the data directory)
        //   data/                      (worktrees go to outer/data/worktrees)
        //   inner/          CLAUDE.local.md (above the repository only)
        //     repo/
        let outer = tempfile::tempdir().expect("outer");
        let outer_path = outer.path().canonicalize().expect("canonical");
        let data = outer_path.join("data");
        let inner = outer_path.join("inner");
        let repo = inner.join("repo");
        std::fs::create_dir_all(&data).expect("data");
        std::fs::create_dir_all(&repo).expect("repo");
        git(&repo, &["init", "--quiet", "--initial-branch=main"]);
        std::fs::write(repo.join("README.md"), "x").expect("file");
        git(&repo, &["add", "."]);
        git(
            &repo,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@localhost",
                "commit",
                "--quiet",
                "-m",
                "first",
            ],
        );
        std::fs::write(outer_path.join("CLAUDE.md"), "above both").expect("file");
        std::fs::write(inner.join("CLAUDE.local.md"), "above the repository").expect("file");
        std::fs::create_dir_all(inner.join(".claude")).expect("dir");
        std::fs::write(inner.join(".claude/CLAUDE.md"), "above the repository").expect("file");

        let notes = notes(&repo, &env_for(None, &data)).await;
        let mut listed = notes.left_out.clone();
        listed.sort();
        let mut expected = vec![
            inner
                .join(".claude/CLAUDE.md")
                .to_string_lossy()
                .into_owned(),
            inner.join("CLAUDE.local.md").to_string_lossy().into_owned(),
        ];
        expected.sort();
        assert_eq!(listed, expected);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn local_settings_do_not_load_for_a_repository_at_the_home_folder() {
        let repo = temp_repo();
        let data = tempfile::tempdir().expect("data");
        let at_home = notes(repo.path(), &env_for(Some(repo.path()), data.path())).await;
        assert!(!at_home.local_settings_load);
        let elsewhere = tempfile::tempdir().expect("home");
        let away = notes(repo.path(), &env_for(Some(elsewhere.path()), data.path())).await;
        assert!(away.local_settings_load);
        let unknown = notes(repo.path(), &env_for(None, data.path())).await;
        assert!(unknown.local_settings_load);
    }

    #[test]
    fn the_owner_comparison_decides_local_settings_for_a_foreign_root() {
        let root = Path::new("/work/repo");
        let home = Path::new("/home/user");
        assert!(local_settings_load(root, Some(home), Some(true)));
        assert!(!local_settings_load(root, Some(home), Some(false)));
        assert!(local_settings_load(root, Some(home), None));
        assert!(!local_settings_load(home, Some(home), Some(true)));
        assert!(same_owner(1000, 1000));
        assert!(!same_owner(0, 1000));
    }
    #[tokio::test(flavor = "multi_thread")]
    async fn preflight_lists_the_user_and_project_agents_that_ask_for_a_worktree() {
        let repo = temp_repo();
        let data = tempfile::tempdir().expect("data");
        let config = data.path().join("claude-config");
        let agent = |name: &str, isolation: bool| {
            let line = if isolation {
                "isolation: worktree\n"
            } else {
                ""
            };
            format!("---\nname: {name}\n{line}---\nbody\n").into_bytes()
        };
        repo.write(".claude/agents/p.md", &agent("project-one", true));
        repo.write(".claude/agents/calm.md", &agent("calm", false));
        repo.commit_all("agents");
        std::fs::create_dir_all(config.join("agents")).expect("user agents");
        std::fs::write(config.join("agents/u.md"), agent("user-one", true)).expect("write");
        let mut env = env_for(None, data.path());
        env.claude_config_dir = Some(config);

        let listed = notes(repo.path(), &env).await;
        assert_eq!(listed.isolated_agents, ["project-one", "user-one"]);
        assert_eq!(listed.isolated_agents_more, 0);

        env.claude_config_dir = None;
        let project_only = notes(repo.path(), &env).await;
        assert_eq!(project_only.isolated_agents, ["project-one"]);
    }

    /// A tracked project agent that asks for its own worktree, committed so the worker's
    /// worktree has it.
    fn commit_isolated_agent(repo: &TempRepo, name: &str) {
        repo.write(
            &format!(".claude/agents/{name}.md"),
            format!("---\nname: {name}\nisolation: worktree\n---\nbody\n").as_bytes(),
        );
        repo.commit_all("an agent with its own worktree");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_mine_workers_agent_step_for_an_isolated_definition_is_denied_and_the_worker_goes_on()
    {
        let mut h = Harness::new().await;
        commit_isolated_agent(&h.repo, "wt");
        let scenario = json!({ "steps": [
            { "agent": { "subagent_type": "wt", "description": "d", "prompt": "p" } },
            { "agent": { "subagent_type": "Explore", "description": "d", "prompt": "p" } },
            { "agent": { "subagent_type": "ghost", "description": "d", "prompt": "p" } },
            { "agent": { "subagent_type": "Plan", "isolation": "worktree" } },
            { "say": { "text": "carried on" } },
            { "end_turn": {} },
        ]});
        let mut input = h.input(vec![task("agents", &scenario)], 1);
        input.workers_config = ConfigSource::Mine;
        let created = h.orch.create(input).await.expect("created");
        h.wait_all_final(&created).await;

        let worker = created.workers[0].id;
        assert_eq!(state_of(&h.conn, worker), WorkerState::Succeeded);
        let refused: Vec<(String, crate::log::SubagentRefusal)> =
            orch_records(&h.log(created.orchestration.id), worker)
                .into_iter()
                .filter_map(|record| match record {
                    OrchestratorRecord::SubagentRefused { agent, reason, .. } => {
                        Some((agent, reason))
                    }
                    _ => None,
                })
                .collect();
        use crate::log::SubagentRefusal::{UnknownDefinition, Worktree};
        assert_eq!(
            refused,
            [
                ("wt".to_owned(), Worktree),
                ("ghost".to_owned(), UnknownDefinition),
                ("Plan".to_owned(), Worktree),
            ]
        );
    }
}
