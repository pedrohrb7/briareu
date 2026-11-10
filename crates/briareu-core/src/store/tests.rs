//! Store tests against real temp-dir databases. The store is crate-private, so they live here
//! instead of in `tests/`.

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use rusqlite::{Connection, params};
use rusqlite_migration::{M, Migrations};
use tempfile::TempDir;
use tokio::sync::broadcast::Receiver;
use tokio::sync::{broadcast, oneshot};

use super::rows::{
    CheckPatch, CheckRow, CheckState, InboxPatch, InboxRow, LeaderSetup, OrchestrationInsert,
    OrchestrationMode, OrchestrationPatch, OrchestrationPhase, Party, PermissionMode, PlanStatus,
    PlanVersionPatch, PlanVersionRow, QuestionPatch, QuestionRow, QuestionState, SummaryPatch,
    SummaryRow, SummaryState, TaskPatch, TaskRow, WorkerFailure, WorkerInsert, WorkerPatch,
};
use super::writer::apply::{ChangeSet, NewEntry, RowChange};
use super::writer::{Ack, LineOutcome, WriteError, WriteMsg};
use super::{CommittedBatch, MIGRATIONS, OpenError, Store, StoreConfig, read};
use crate::event::{AgentEvent, TokenUsage};
use crate::id::{CheckId, InboxId, OrchestrationId, QuestionId, SummaryId, TaskId, WorkerId};
use crate::log::{
    BranchFile, ChangedFile, ChangedFileStatus, EntryBody, LastStep, OrchestratorRecord,
    RunnerRecord, WorkerHint,
};
use crate::state::{
    CancelledBy, InterruptReason, InvalidTransition, StateReason, WorkerFailureReason, WorkerRole,
    WorkerState,
};

fn config(window_ms: u64, cap: usize) -> StoreConfig {
    StoreConfig {
        batch_window: Duration::from_millis(window_ms),
        batch_cap: cap,
        ..StoreConfig::default()
    }
}

fn open(dir: &Path) -> Store {
    Store::open(dir, config(2, 4000)).expect("store opens")
}

/// Sends a message that carries an ack and waits for the answer.
fn call<T>(store: &Store, build: impl FnOnce(Ack<T>) -> WriteMsg) -> Result<T, WriteError> {
    let (ack, answer) = oneshot::channel();
    store
        .sender()
        .blocking_send(build(ack))
        .expect("writer is running");
    answer.blocking_recv().expect("writer answers")
}

fn send(store: &Store, msg: WriteMsg) {
    store
        .sender()
        .blocking_send(msg)
        .expect("writer is running");
}

fn flush(store: &Store) {
    call(store, |ack| WriteMsg::Flush { ack }).expect("flush");
}

struct Created {
    orchestration: OrchestrationId,
    workers: Vec<WorkerId>,
}

fn create(store: &Store, worker_count: usize) -> Created {
    let orchestration = OrchestrationId::new();
    let short_id = orchestration.short();
    let insert = OrchestrationInsert {
        id: orchestration,
        short_id: short_id.clone(),
        goal: "ship it".into(),
        repo_path: "/repo".into(),
        base_commit: "a".repeat(40),
        base_ref: Some("main".into()),
        dirty_at_start: false,
        provider: "claude_code".into(),
        model: None,
        concurrency: 2,
        permission_mode: PermissionMode::AcceptEdits,
        allowed_commands: vec!["cargo".into()],
        created_at: 1_000,
        leader: None,
    };
    let mut tasks = Vec::new();
    let mut workers = Vec::new();
    for position in 0..worker_count {
        let task_id = TaskId::new();
        tasks.push(TaskRow::manual(
            task_id,
            &insert,
            u32::try_from(position).unwrap(),
            format!("task {position}"),
            format!("task-{position}"),
            "do it".into(),
        ));
        workers.push(WorkerInsert {
            id: WorkerId::new(),
            orchestration_id: orchestration,
            task_id: Some(task_id),
            role: WorkerRole::Worker,
            provider: "claude_code".into(),
            model: Some("haiku".into()),
            branch: format!("briareu/{short_id}/task-{position}"),
            worktree_path: format!("/data/worktrees/{short_id}/task-{position}"),
            created_at: 1_000,
            attempt: 1,
            base_commit: Some("a".repeat(40)),
        });
    }
    let ids = workers.iter().map(|w| w.id).collect();
    call(store, |ack| WriteMsg::CreateOrchestration {
        orchestration: insert,
        tasks,
        workers,
        ack,
    })
    .expect("create");
    Created {
        orchestration,
        workers: ids,
    }
}

fn transition(store: &Store, worker_id: WorkerId, to: WorkerState) -> Result<u64, WriteError> {
    call(store, |ack| WriteMsg::Transition {
        worker_id,
        to,
        reason: None,
        message: None,
        patch: WorkerPatch::default(),
        ack: Some(ack),
    })
}

fn advance(store: &Store, worker_id: WorkerId, path: &[WorkerState]) {
    for state in path {
        transition(store, worker_id, *state).expect("allowed transition");
    }
}

fn stderr(worker_id: WorkerId, text: &str) -> WriteMsg {
    WriteMsg::Record {
        worker_id,
        record: RunnerRecord::Stderr { text: text.into() },
        patch: WorkerPatch::default(),
        ack: None,
    }
}

fn message_line(worker_id: WorkerId, text: &str) -> WriteMsg {
    WriteMsg::Line {
        worker_id,
        received_at: 5,
        bytes: format!("{{\"text\":\"{text}\"}}").into_bytes(),
        truncated: false,
        outcome: LineOutcome::Events(vec![AgentEvent::Message { text: text.into() }]),
        patch: WorkerPatch::default(),
    }
}

fn drain(rx: &mut Receiver<Arc<CommittedBatch>>) -> Vec<Arc<CommittedBatch>> {
    let mut batches = Vec::new();
    loop {
        match rx.try_recv() {
            Ok(batch) => batches.push(batch),
            Err(broadcast::error::TryRecvError::Lagged(_)) => {}
            Err(_) => return batches,
        }
    }
}

fn all_entries(store: &Store) -> Vec<crate::log::LogEntry> {
    read::entries_after(&store.reader().unwrap(), 0, None, 100_000).unwrap()
}

// --- open: migrations, version, backup, lock -------------------------------------------------

#[test]
fn migrations_are_valid() {
    Migrations::from_slice(MIGRATIONS)
        .validate()
        .expect("migrations validate");
}

#[test]
fn fresh_open_creates_the_schema_at_the_latest_version() {
    let dir = TempDir::new().unwrap();
    let store = open(dir.path());

    let conn = store.reader().unwrap();
    let version: u32 = conn
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    let tables: u32 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' \
             AND name IN ('orchestrations', 'tasks', 'workers', 'raw_lines', 'events')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let mode: String = conn
        .pragma_query_value(None, "journal_mode", |r| r.get(0))
        .unwrap();
    assert_eq!(version, 3);
    assert_eq!(tables, 5);
    assert_eq!(mode, "wal");
    assert!(!dir.path().join("briareu.sqlite3.bak-v0").exists());
}

#[cfg(unix)]
#[test]
fn the_data_dir_is_created_private() {
    use std::os::unix::fs::PermissionsExt;

    let parent = TempDir::new().unwrap();
    let data = parent.path().join("nested").join("data");
    let _store = open(&data);

    let mode = std::fs::metadata(&data).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o700);
}

#[test]
fn a_newer_schema_is_refused_and_the_file_is_left_alone() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("briareu.sqlite3");
    {
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch("CREATE TABLE from_the_future (x); PRAGMA user_version = 99;")
            .unwrap();
    }
    let before = std::fs::read(&db).unwrap();

    let error = Store::open(dir.path(), StoreConfig::default()).unwrap_err();

    assert!(
        matches!(
            error,
            OpenError::SchemaTooNew {
                found: 99,
                supported: 3
            }
        ),
        "{error:?}"
    );
    assert_eq!(std::fs::read(&db).unwrap(), before);
    assert!(!dir.path().join("briareu.sqlite3.bak-v99").exists());
    // The lock was released with the failed open.
    drop(error);
    assert!(matches!(
        Store::open(dir.path(), StoreConfig::default()),
        Err(OpenError::SchemaTooNew { .. })
    ));
}

#[test]
fn a_non_empty_database_is_backed_up_before_pending_migrations() {
    // The migration list is a parameter of `open_with`, so the test applies one more, test-only
    // migration on top of the real ones to simulate "database at v3, binary at v4".
    let v3 = [
        MIGRATIONS[0].clone(),
        MIGRATIONS[1].clone(),
        MIGRATIONS[2].clone(),
        M::up("CREATE TABLE added_in_v3 (x INTEGER);"),
    ];
    let dir = TempDir::new().unwrap();
    let backup = dir.path().join("briareu.sqlite3.bak-v3");
    {
        let store = open(dir.path());
        create(&store, 1);
    }
    assert!(
        !backup.exists(),
        "a fresh or current database needs no backup"
    );

    let store = Store::open_with(dir.path(), config(2, 10), &v3).expect("migrates");

    let live = store.reader().unwrap();
    let live_version: u32 = live
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert_eq!(live_version, 4);
    assert!(backup.exists());
    let old = Connection::open(&backup).unwrap();
    let old_version: u32 = old
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    let has_new_table: bool = old
        .query_row(
            "SELECT COUNT(*) > 0 FROM sqlite_master WHERE name = 'added_in_v3'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let orchestrations: u32 = old
        .query_row("SELECT COUNT(*) FROM orchestrations", [], |r| r.get(0))
        .unwrap();
    assert_eq!(old_version, 3);
    assert!(!has_new_table, "the backup holds the pre-migration schema");
    assert_eq!(orchestrations, 1, "and its data");
    assert!(!dir.path().join("briareu.sqlite3.bak-v3.partial").exists());
}

#[test]
fn a_second_open_of_the_same_data_dir_fails_until_the_first_store_is_gone() {
    let dir = TempDir::new().unwrap();
    let first = open(dir.path());

    let error = Store::open(dir.path(), StoreConfig::default()).unwrap_err();
    assert!(
        matches!(&error, OpenError::AlreadyRunning { lock_path } if lock_path.ends_with("briareu.lock")),
        "{error:?}"
    );

    first.shutdown();
    let second = open(dir.path());
    drop(second);
    open(dir.path());
}

#[test]
fn readers_cannot_write() {
    let dir = TempDir::new().unwrap();
    let store = open(dir.path());
    let conn = store.reader().unwrap();

    let result = conn.execute("DELETE FROM events", []);

    assert!(result.is_err());
}

// --- writer ----------------------------------------------------------------------------------

#[test]
fn create_orchestration_writes_rows_and_one_queued_entry_per_worker() {
    let dir = TempDir::new().unwrap();
    let store = open(dir.path());
    let mut sub = store.subscribe();

    let created = create(&store, 3);

    let conn = store.reader().unwrap();
    let orchestration = read::orchestration(&conn, created.orchestration)
        .unwrap()
        .unwrap();
    let tasks = read::tasks(&conn, created.orchestration).unwrap();
    let workers = read::workers_of(&conn, created.orchestration).unwrap();
    let entries = all_entries(&store);
    assert_eq!(orchestration.allowed_commands, ["cargo"]);
    assert_eq!(orchestration.finished_at, None);
    assert_eq!(tasks.len(), 3);
    assert_eq!(workers.len(), 3);
    assert_eq!(entries.len(), 3);
    for (worker, entry) in workers.iter().zip(&entries) {
        assert_eq!(worker.state, WorkerState::Queued);
        assert_eq!(entry.worker_id, worker.id);
        assert_eq!(entry.seq, 1);
        assert_eq!(
            entry.body,
            EntryBody::Runner {
                record: RunnerRecord::StateChanged {
                    state: WorkerState::Queued,
                    reason: None,
                    message: None
                }
            }
        );
        assert_eq!(worker.last_event_id, entry.id);
    }
    assert_eq!(orchestration.last_event_id, entries[2].id);

    let batches = drain(&mut sub);
    assert_eq!(batches.len(), 1);
    assert_eq!(batches[0].entries, entries);
    assert_eq!(batches[0].workers, workers);
    assert_eq!(batches[0].orchestrations, [orchestration]);
    assert_eq!(batches[0].cursor, entries[2].id);
}

#[test]
fn a_raw_line_and_its_events_commit_together_raw_line_first() {
    let dir = TempDir::new().unwrap();
    let store = open(dir.path());
    let created = create(&store, 1);
    let worker = created.workers[0];
    advance(
        &store,
        worker,
        &[WorkerState::Starting, WorkerState::Running],
    );
    let mut sub = store.subscribe();

    send(
        &store,
        WriteMsg::Line {
            worker_id: worker,
            received_at: 77,
            bytes: b"{\"two\":\"events\"}".to_vec(),
            truncated: false,
            outcome: LineOutcome::Events(vec![
                AgentEvent::Message { text: "a".into() },
                AgentEvent::Message { text: "b".into() },
            ]),
            patch: WorkerPatch::default(),
        },
    );
    flush(&store);

    let batches = drain(&mut sub);
    let line_batch = batches
        .iter()
        .find(|b| !b.entries.is_empty())
        .expect("batch with the line");
    assert_eq!(
        line_batch.entries.len(),
        2,
        "raw line and events share one commit"
    );
    let conn = store.reader().unwrap();
    let raw = read::raw_lines_page(&conn, worker, 0, 10).unwrap();
    assert_eq!(raw.len(), 1);
    assert_eq!(raw[0].line_seq, 1);
    assert_eq!(raw[0].received_at, 77);
    assert_eq!(raw[0].bytes, b"{\"two\":\"events\"}");
    for entry in &line_batch.entries {
        assert_eq!(entry.raw_line_seq, Some(1));
        assert_eq!(entry.ts, 77);
    }
    // The foreign key (worker_id, raw_line_seq) is enforced (see the next test), so the events
    // above could only commit because the raw line was inserted first in the transaction.
    let violations = conn
        .prepare("PRAGMA foreign_key_check")
        .unwrap()
        .query_map([], |_| Ok(()))
        .unwrap()
        .count();
    assert_eq!(violations, 0);
}

#[test]
fn events_cannot_reference_a_missing_raw_line() {
    let dir = TempDir::new().unwrap();
    let store = open(dir.path());
    let created = create(&store, 1);
    let worker = created.workers[0];
    let raw_conn = Connection::open(store.db_path()).unwrap();
    raw_conn.pragma_update(None, "foreign_keys", "ON").unwrap();

    let result = raw_conn.execute(
        "INSERT INTO events (orchestration_id, worker_id, seq, ts, raw_line_seq, source, kind, payload) \
         VALUES (?1, ?2, 99, 1, 5, 'agent', 'message', '{}')",
        rusqlite::params![created.orchestration, worker],
    );

    assert!(result.is_err(), "foreign keys are enforced by the schema");
}

#[test]
fn a_parse_error_line_records_the_error_with_its_raw_line() {
    let dir = TempDir::new().unwrap();
    let store = open(dir.path());
    let worker = create(&store, 1).workers[0];

    send(
        &store,
        WriteMsg::Line {
            worker_id: worker,
            received_at: 9,
            bytes: b"not json".to_vec(),
            truncated: false,
            outcome: LineOutcome::ParseError("expected value".into()),
            patch: WorkerPatch::default(),
        },
    );
    flush(&store);

    let entries = read::worker_log_page(&store.reader().unwrap(), worker, 1, 10).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].raw_line_seq, Some(1));
    assert_eq!(
        entries[0].body,
        EntryBody::Runner {
            record: RunnerRecord::ParseError {
                message: "expected value".into()
            }
        }
    );
}

#[test]
fn an_invalid_utf8_line_is_stored_byte_exact() {
    let dir = TempDir::new().unwrap();
    let store = open(dir.path());
    let worker = create(&store, 1).workers[0];
    let bytes = vec![0xff, 0xfe, b'{', 0x00, 0xc3, 0x28, b'\r', 0x80];

    send(
        &store,
        WriteMsg::Line {
            worker_id: worker,
            received_at: 1,
            bytes: bytes.clone(),
            truncated: true,
            outcome: LineOutcome::ParseError("stdout line is not valid UTF-8".into()),
            patch: WorkerPatch::default(),
        },
    );
    send(&store, message_line(worker, "next"));
    flush(&store);

    let raw = read::raw_lines_page(&store.reader().unwrap(), worker, 0, 10).unwrap();
    assert_eq!(raw.len(), 2);
    assert_eq!(raw[0].bytes, bytes);
    assert!(raw[0].truncated);
    assert!(!raw[1].truncated);
    assert_eq!(raw[1].line_seq, 2);
}

#[test]
fn a_line_without_events_never_changes_the_worker_row() {
    // A row change without a log entry would be invisible to a client catching up from a
    // cursor, so the patch of a line that produced no event is dropped; the raw line stays.
    let dir = TempDir::new().unwrap();
    let store = open(dir.path());
    let worker = create(&store, 1).workers[0];
    let conn = store.reader().unwrap();
    let before = read::worker(&conn, worker).unwrap().unwrap();
    let mut rx = store.subscribe();

    send(
        &store,
        WriteMsg::Line {
            worker_id: worker,
            received_at: 1_000,
            bytes: br#"{"type":"rate_limit_event"}"#.to_vec(),
            truncated: false,
            outcome: LineOutcome::Events(Vec::new()),
            patch: WorkerPatch {
                session_id: Some("s1".into()),
                ..WorkerPatch::default()
            },
        },
    );
    flush(&store);

    let after = read::worker(&conn, worker).unwrap().unwrap();
    assert_eq!(after.session_id, None);
    assert_eq!(after.last_event_id, before.last_event_id);
    assert_eq!(read::raw_lines_page(&conn, worker, 0, 10).unwrap().len(), 1);
    assert!(
        drain(&mut rx)
            .iter()
            .all(|batch| batch.entries.is_empty() && batch.workers.is_empty()),
        "nothing to publish"
    );
}

#[test]
fn seq_is_gapless_and_ordered_across_interleaved_producers() {
    const PRODUCERS: usize = 4;
    const PER_PRODUCER: usize = 60;
    let dir = TempDir::new().unwrap();
    let store = Store::open(dir.path(), config(5, 50)).unwrap();
    let created = create(&store, 2);

    let mut handles = Vec::new();
    for producer in 0..PRODUCERS {
        let tx = store.sender();
        let worker = created.workers[producer % 2];
        handles.push(thread::spawn(move || {
            for n in 0..PER_PRODUCER {
                let msg = if n % 2 == 0 {
                    message_line(worker, &format!("p{producer}-{n}"))
                } else {
                    stderr(worker, &format!("p{producer}-{n}"))
                };
                tx.blocking_send(msg).unwrap();
            }
        }));
    }
    // The orchestrator side writes through the same thread at the same time.
    for worker in &created.workers {
        advance(
            &store,
            *worker,
            &[WorkerState::Starting, WorkerState::Running],
        );
    }
    for handle in handles {
        handle.join().unwrap();
    }
    flush(&store);

    let conn = store.reader().unwrap();
    for (index, worker) in created.workers.iter().enumerate() {
        let entries = read::worker_log_page(&conn, *worker, 0, 100_000).unwrap();
        let seqs: Vec<u64> = entries.iter().map(|e| e.seq).collect();
        let expected: Vec<u64> = (1..=u64::try_from(entries.len()).unwrap()).collect();
        assert_eq!(seqs, expected, "gapless from 1");
        assert!(
            entries.windows(2).all(|w| w[0].id < w[1].id),
            "ids follow seq"
        );
        // 1 queued + 2 transitions + 2 producers x PER_PRODUCER entries.
        assert_eq!(entries.len(), 3 + 2 * PER_PRODUCER);
        for producer in (0..PRODUCERS).filter(|p| p % 2 == index) {
            let order: Vec<usize> = entries
                .iter()
                .filter_map(|e| {
                    let text = match &e.body {
                        EntryBody::Agent {
                            event: AgentEvent::Message { text },
                        } => text,
                        EntryBody::Runner {
                            record: RunnerRecord::Stderr { text },
                        } => text,
                        _ => return None,
                    };
                    text.strip_prefix(&format!("p{producer}-"))?.parse().ok()
                })
                .collect();
            assert_eq!(
                order,
                (0..PER_PRODUCER).collect::<Vec<_>>(),
                "producer {producer} order"
            );
        }
        let raw = read::raw_lines_page(&conn, *worker, 0, 100_000).unwrap();
        let line_seqs: Vec<u64> = raw.iter().map(|l| l.line_seq).collect();
        assert_eq!(
            line_seqs,
            (1..=u64::try_from(raw.len()).unwrap()).collect::<Vec<_>>()
        );
    }
}

#[test]
fn global_ids_strictly_increase_and_never_repeat() {
    let dir = TempDir::new().unwrap();
    let store = open(dir.path());
    let a = create(&store, 2);
    let b = create(&store, 2);
    for worker in a.workers.iter().chain(&b.workers) {
        advance(&store, *worker, &[WorkerState::Starting]);
        send(&store, stderr(*worker, "x"));
    }
    flush(&store);

    let entries = all_entries(&store);

    assert!(entries.len() >= 12);
    assert!(entries.windows(2).all(|w| w[0].id < w[1].id));
    let ids: HashSet<u64> = entries.iter().map(|e| e.id).collect();
    assert_eq!(ids.len(), entries.len());
    let conn = store.reader().unwrap();
    assert_eq!(
        read::max_event_id(&conn).unwrap(),
        entries.last().unwrap().id
    );
    let only_b = read::entries_after(&conn, 0, Some(b.orchestration), 1000).unwrap();
    assert!(only_b.iter().all(|e| e.orchestration_id == b.orchestration));
    let after = entries[3].id;
    assert_eq!(
        read::entries_after(&conn, after, None, 1000).unwrap().len(),
        entries.len() - 4
    );
    assert_eq!(read::entries_after(&conn, 0, None, 5).unwrap().len(), 5);
}

#[test]
fn seq_continues_after_a_restart() {
    let dir = TempDir::new().unwrap();
    let worker;
    {
        let store = open(dir.path());
        worker = create(&store, 1).workers[0];
        send(&store, stderr(worker, "before"));
        send(&store, message_line(worker, "before"));
    }
    let store = open(dir.path());

    send(&store, stderr(worker, "after"));
    send(&store, message_line(worker, "after"));
    flush(&store);

    let entries = read::worker_log_page(&store.reader().unwrap(), worker, 0, 100).unwrap();
    assert_eq!(
        entries.iter().map(|e| e.seq).collect::<Vec<_>>(),
        [1, 2, 3, 4, 5]
    );
    let raw = read::raw_lines_page(&store.reader().unwrap(), worker, 0, 100).unwrap();
    assert_eq!(raw.iter().map(|l| l.line_seq).collect::<Vec<_>>(), [1, 2]);
}

#[test]
fn batches_are_cut_by_the_window() {
    let dir = TempDir::new().unwrap();
    let store = Store::open(dir.path(), config(30, 4000)).unwrap();
    let worker = create(&store, 1).workers[0];
    let mut sub = store.subscribe();

    send(&store, stderr(worker, "first"));
    thread::sleep(Duration::from_millis(250));
    send(&store, stderr(worker, "second"));
    thread::sleep(Duration::from_millis(250));

    let batches = drain(&mut sub);
    assert_eq!(
        batches.len(),
        2,
        "messages further apart than the window do not share a batch"
    );
    assert_eq!(batches[0].entries.len(), 1);
    assert_eq!(batches[1].entries.len(), 1);
}

#[test]
fn messages_inside_one_window_share_a_batch() {
    let dir = TempDir::new().unwrap();
    let store = Store::open(dir.path(), config(10_000, 4000)).unwrap();
    let worker = create(&store, 1).workers[0];
    let mut sub = store.subscribe();

    for n in 0..20 {
        send(&store, stderr(worker, &n.to_string()));
    }
    flush(&store);

    let batches = drain(&mut sub);
    assert_eq!(batches.len(), 1);
    assert_eq!(batches[0].entries.len(), 20);
}

#[test]
fn batches_are_cut_by_the_cap() {
    let dir = TempDir::new().unwrap();
    let store = Store::open(dir.path(), config(10_000, 3)).unwrap();
    let worker = create(&store, 1).workers[0];
    let mut sub = store.subscribe();

    let started = Instant::now();
    for n in 0..6 {
        send(&store, stderr(worker, &n.to_string()));
    }
    let deadline = started + Duration::from_secs(5);
    let mut sizes = Vec::new();
    while sizes.len() < 2 && Instant::now() < deadline {
        sizes.extend(drain(&mut sub).iter().map(|b| b.entries.len()));
        thread::sleep(Duration::from_millis(5));
    }

    assert_eq!(sizes, [3, 3]);
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "the cap, not the window, cut them"
    );
}

#[test]
fn a_message_with_an_ack_ends_the_window() {
    let dir = TempDir::new().unwrap();
    let store = Store::open(dir.path(), config(10_000, 4000)).unwrap();
    let worker = create(&store, 1).workers[0];
    let mut sub = store.subscribe();

    send(&store, stderr(worker, "one"));
    send(&store, stderr(worker, "two"));
    let started = Instant::now();
    let (ack, answer) = oneshot::channel();
    send(
        &store,
        WriteMsg::Record {
            worker_id: worker,
            record: RunnerRecord::CancelRequested,
            patch: WorkerPatch {
                cancel_requested_at: Some(42),
                ..WorkerPatch::default()
            },
            ack: Some(ack),
        },
    );
    let id = answer.blocking_recv().unwrap().unwrap();
    send(&store, stderr(worker, "three"));
    flush(&store);

    assert!(
        started.elapsed() < Duration::from_secs(5),
        "did not wait for the window"
    );
    let batches = drain(&mut sub);
    assert_eq!(batches.len(), 2);
    assert_eq!(batches[0].entries.len(), 3);
    assert_eq!(batches[0].entries[2].id, id);
    assert_eq!(batches[1].entries.len(), 1);
}

#[test]
fn an_invalid_transition_is_rejected_and_changes_nothing() {
    let dir = TempDir::new().unwrap();
    let store = Store::open(dir.path(), config(10_000, 4000)).unwrap();
    let worker = create(&store, 1).workers[0];
    let before_row = read::worker(&store.reader().unwrap(), worker)
        .unwrap()
        .unwrap();
    let mut sub = store.subscribe();

    // Neighbours in the same batch must be unaffected by the rejected message.
    send(&store, stderr(worker, "before"));
    let rejected = call(&store, |ack| WriteMsg::Transition {
        worker_id: worker,
        to: WorkerState::Running,
        reason: None,
        message: None,
        patch: WorkerPatch {
            pid: Some(99),
            ..WorkerPatch::default()
        },
        ack: Some(ack),
    });
    send(&store, stderr(worker, "after"));
    flush(&store);

    let Err(WriteError::InvalidTransition(error)) = rejected else {
        panic!("expected a rejected transition, got {rejected:?}");
    };
    assert_eq!(
        (error.from, error.to),
        (WorkerState::Queued, WorkerState::Running)
    );
    let conn = store.reader().unwrap();
    let row = read::worker(&conn, worker).unwrap().unwrap();
    assert_eq!(row.state, WorkerState::Queued);
    assert_eq!(
        row.pid, None,
        "the patch of the rejected message was not applied"
    );
    let entries = read::worker_log_page(&conn, worker, 0, 100).unwrap();
    assert_eq!(entries.iter().map(|e| e.seq).collect::<Vec<_>>(), [1, 2, 3]);
    assert!(entries.iter().all(|e| !matches!(
        &e.body,
        EntryBody::Runner {
            record: RunnerRecord::StateChanged {
                state: WorkerState::Running,
                ..
            }
        }
    )));
    assert_eq!(
        row.last_event_id, before_row.last_event_id,
        "no row change, no new last_event_id"
    );
    assert_eq!(row.last_event_id, entries[0].id);
    let published: usize = drain(&mut sub).iter().map(|b| b.entries.len()).sum();
    assert_eq!(published, 2);
}

#[test]
fn a_final_worker_cannot_move_again_and_unknown_workers_are_reported() {
    let dir = TempDir::new().unwrap();
    let store = open(dir.path());
    let worker = create(&store, 1).workers[0];
    transition(&store, worker, WorkerState::Cancelled).unwrap();

    let again = transition(&store, worker, WorkerState::Starting);
    let missing = WorkerId::new();
    let unknown = call(&store, |ack| WriteMsg::Record {
        worker_id: missing,
        record: RunnerRecord::CancelRequested,
        patch: WorkerPatch::default(),
        ack: Some(ack),
    });

    assert!(matches!(again, Err(WriteError::InvalidTransition(_))));
    assert_eq!(unknown, Err(WriteError::UnknownWorker(missing)));
    assert_eq!(all_entries(&store).len(), 2);
}

#[test]
fn every_row_change_sets_last_event_id_to_the_entry_it_came_with() {
    let dir = TempDir::new().unwrap();
    let store = open(dir.path());
    let created = create(&store, 2);
    let (w1, w2) = (created.workers[0], created.workers[1]);
    let conn = store.reader().unwrap();

    // Transition with a patch and a failure reason.
    let starting = transition(&store, w1, WorkerState::Starting).unwrap();
    assert_eq!(
        read::worker(&conn, w1).unwrap().unwrap().last_event_id,
        starting
    );

    // Record with a patch.
    let (ack, answer) = oneshot::channel();
    send(
        &store,
        WriteMsg::Record {
            worker_id: w1,
            record: RunnerRecord::Spawned {
                pid: 4242,
                program: "claude".into(),
                args: vec!["-p".into()],
            },
            patch: WorkerPatch {
                pid: Some(4242),
                started_at: Some(2_000),
                ..WorkerPatch::default()
            },
            ack: Some(ack),
        },
    );
    let spawned = answer.blocking_recv().unwrap().unwrap();
    let row = read::worker(&conn, w1).unwrap().unwrap();
    assert_eq!(
        (row.pid, row.started_at, row.last_event_id),
        (Some(4242), Some(2_000), spawned)
    );

    // Line with two events: the row gets the id of the last one.
    transition(&store, w1, WorkerState::Running).unwrap();
    let patch = WorkerPatch {
        model: Some("claude-haiku".into()),
        session_id: Some("s1".into()),
        usage: Some(TokenUsage {
            input: 1,
            output: 2,
            cache_read: 3,
            cache_write: 4,
        }),
        cost_usd: Some(0.5),
        last_step: Some(LastStep::Command {
            command: "ls".into(),
        }),
        denials: Some(vec![]),
        hints: Some(vec![WorkerHint::LogIn]),
        ..WorkerPatch::default()
    };
    send(
        &store,
        WriteMsg::Line {
            worker_id: w1,
            received_at: 3,
            bytes: b"x".to_vec(),
            truncated: false,
            outcome: LineOutcome::Events(vec![
                AgentEvent::Message { text: "a".into() },
                AgentEvent::Command {
                    call_id: "c".into(),
                    command: "ls".into(),
                },
            ]),
            patch,
        },
    );
    flush(&store);
    let entries = read::worker_log_page(&conn, w1, 0, 100).unwrap();
    let row = read::worker(&conn, w1).unwrap().unwrap();
    assert_eq!(row.last_event_id, entries.last().unwrap().id);
    assert_eq!(row.model.as_deref(), Some("claude-haiku"));
    assert_eq!(row.session_id.as_deref(), Some("s1"));
    assert_eq!(
        row.usage,
        TokenUsage {
            input: 1,
            output: 2,
            cache_read: 3,
            cache_write: 4
        }
    );
    assert_eq!(row.cost_usd, Some(0.5));
    assert_eq!(
        row.last_step,
        Some(LastStep::Command {
            command: "ls".into()
        })
    );
    assert_eq!(row.hints, [WorkerHint::LogIn]);
    assert_eq!((row.usage_final, row.cost_final), (false, false));

    // The untouched worker keeps the id of its own queued entry.
    let untouched = read::worker(&conn, w2).unwrap().unwrap();
    assert_eq!(
        untouched.last_event_id,
        read::worker_log_page(&conn, w2, 0, 1).unwrap()[0].id
    );

    // Final transition: failure, exit info and the orchestration's finished_at.
    let patch = WorkerPatch {
        ended_at: Some(9_000),
        exit_code: Some(2),
        usage_final: Some(true),
        cost_final: Some(true),
        changed_files: Some(vec![ChangedFile {
            path: "a.rs".into(),
            status: ChangedFileStatus::Added,
        }]),
        ..WorkerPatch::default()
    };
    let failed = call(&store, |ack| WriteMsg::Transition {
        worker_id: w1,
        to: WorkerState::Failed,
        reason: Some(StateReason::Failure(WorkerFailureReason::ExitNonzero)),
        message: Some("exit 2".into()),
        patch,
        ack: Some(ack),
    })
    .unwrap();
    let row = read::worker(&conn, w1).unwrap().unwrap();
    assert_eq!(row.state, WorkerState::Failed);
    assert_eq!(row.last_event_id, failed);
    assert_eq!(
        row.failure,
        Some(WorkerFailure {
            reason: WorkerFailureReason::ExitNonzero,
            message: Some("exit 2".into())
        })
    );
    assert_eq!((row.ended_at, row.exit_code), (Some(9_000), Some(2)));
    assert!(row.usage_final && row.cost_final);
    assert_eq!(row.changed_files.unwrap()[0].path, "a.rs");
    let orchestration = read::orchestration(&conn, created.orchestration)
        .unwrap()
        .unwrap();
    assert_eq!(orchestration.finished_at, None, "w2 is still queued");

    let cancelled = transition(&store, w2, WorkerState::Cancelled).unwrap();
    let orchestration = read::orchestration(&conn, created.orchestration)
        .unwrap()
        .unwrap();
    assert!(orchestration.finished_at.is_some());
    assert_eq!(orchestration.last_event_id, cancelled);
    assert_eq!(
        read::worker(&conn, w2).unwrap().unwrap().last_event_id,
        cancelled
    );
}

#[test]
fn the_broadcast_batch_carries_the_committed_entries_and_the_reread_rows() {
    let dir = TempDir::new().unwrap();
    let store = open(dir.path());
    let created = create(&store, 2);
    let (w1, w2) = (created.workers[0], created.workers[1]);
    let before = all_entries(&store).len();
    let mut sub = store.subscribe();

    transition(&store, w1, WorkerState::Starting).unwrap();
    send(&store, message_line(w1, "hello"));
    flush(&store);
    transition(&store, w2, WorkerState::Cancelled).unwrap();
    transition(&store, w1, WorkerState::Cancelled).unwrap();

    let batches = drain(&mut sub);
    let conn = store.reader().unwrap();
    let published: Vec<_> = batches.iter().flat_map(|b| b.entries.clone()).collect();
    assert_eq!(published.len(), 4);
    assert_eq!(published, all_entries(&store)[before..].to_vec());
    for batch in &batches {
        assert_eq!(batch.cursor, batch.entries.last().unwrap().id);
    }
    let cursors: Vec<u64> = batches.iter().map(|b| b.cursor).collect();
    assert!(cursors.windows(2).all(|w| w[0] < w[1]));
    // Rows are re-read after the commit: the batch of the last transition holds w1 as it is
    // stored now, and the orchestration with its new finished_at.
    let last = batches.last().unwrap();
    assert_eq!(last.workers, [read::worker(&conn, w1).unwrap().unwrap()]);
    assert_eq!(
        last.orchestrations,
        [read::orchestration(&conn, created.orchestration)
            .unwrap()
            .unwrap()]
    );
    assert!(last.orchestrations[0].finished_at.is_some());
    // The batch of the raw line changed no row (empty patch), only the entries.
    let line_batch = batches
        .iter()
        .find(|b| b.entries.iter().any(|e| e.raw_line_seq.is_some()))
        .unwrap();
    assert!(line_batch.workers.is_empty() || line_batch.workers.iter().all(|w| w.id == w1));
}

#[test]
fn recover_interrupts_active_workers_and_leaves_the_rest_untouched() {
    let dir = TempDir::new().unwrap();
    let store = open(dir.path());
    let a = create(&store, 4);
    let (queued, starting, running, done) =
        (a.workers[0], a.workers[1], a.workers[2], a.workers[3]);
    advance(&store, starting, &[WorkerState::Starting]);
    advance(
        &store,
        running,
        &[WorkerState::Starting, WorkerState::Running],
    );
    advance(
        &store,
        done,
        &[
            WorkerState::Starting,
            WorkerState::Running,
            WorkerState::Succeeded,
        ],
    );
    send(&store, message_line(running, "work in progress"));
    // A second orchestration that is already finished.
    let b = create(&store, 1);
    advance(&store, b.workers[0], &[WorkerState::Cancelled]);
    flush(&store);
    let conn = store.reader().unwrap();
    let entries_before = all_entries(&store);
    let done_before = read::worker(&conn, done).unwrap().unwrap();
    let b_before = read::orchestration(&conn, b.orchestration)
        .unwrap()
        .unwrap();
    assert!(b_before.finished_at.is_some());
    let mut sub = store.subscribe();

    let recovered = call(&store, |ack| WriteMsg::Recover { ack }).unwrap();

    assert_eq!(recovered, [queued, starting, running]);
    for id in [queued, starting, running] {
        let row = read::worker(&conn, id).unwrap().unwrap();
        assert_eq!(row.state, WorkerState::Interrupted);
        assert!(row.ended_at.is_some());
        let last = read::worker_log_page(&conn, id, 0, 1000)
            .unwrap()
            .pop()
            .unwrap();
        assert_eq!(row.last_event_id, last.id);
        assert_eq!(
            last.body,
            EntryBody::Runner {
                record: RunnerRecord::StateChanged {
                    state: WorkerState::Interrupted,
                    reason: Some(StateReason::Interrupt(InterruptReason::AppClosed)),
                    message: None,
                }
            }
        );
    }
    assert_eq!(read::worker(&conn, done).unwrap().unwrap(), done_before);
    assert_eq!(
        read::orchestration(&conn, b.orchestration)
            .unwrap()
            .unwrap(),
        b_before
    );
    let a_row = read::orchestration(&conn, a.orchestration)
        .unwrap()
        .unwrap();
    assert!(a_row.finished_at.is_some());
    let entries_after = all_entries(&store);
    assert_eq!(
        &entries_after[..entries_before.len()],
        &entries_before[..],
        "history is untouched"
    );
    assert_eq!(entries_after.len(), entries_before.len() + 3);
    let batches = drain(&mut sub);
    assert_eq!(batches.len(), 1);
    assert_eq!(batches[0].entries.len(), 3);
    assert_eq!(batches[0].workers.len(), 3);
    assert_eq!(batches[0].orchestrations.len(), 1);

    // Idempotent: nothing is left to recover.
    assert!(
        call(&store, |ack| WriteMsg::Recover { ack })
            .unwrap()
            .is_empty()
    );
}

#[test]
fn shutdown_writes_everything_that_was_queued() {
    let dir = TempDir::new().unwrap();
    let store = Store::open(dir.path(), config(10_000, 4000)).unwrap();
    let worker = create(&store, 1).workers[0];
    let tx = store.sender();
    for n in 0..50 {
        send(&store, stderr(worker, &n.to_string()));
    }

    store.shutdown();

    assert!(
        tx.blocking_send(stderr(worker, "late")).is_err(),
        "the writer stopped"
    );
    let store = open(dir.path());
    let entries = read::worker_log_page(&store.reader().unwrap(), worker, 0, 1000).unwrap();
    assert_eq!(entries.len(), 51);
}

// --- phase 2a: migration 0002 ----------------------------------------------------------------

/// Builds a phase 1 database with `0001` only and real rows, the way the phase 1 app wrote them.
fn phase_1_database(dir: &Path) -> (OrchestrationId, [WorkerId; 2], [TaskId; 2]) {
    let mut conn = Connection::open(dir.join("briareu.sqlite3")).unwrap();
    Migrations::from_slice(&MIGRATIONS[..1])
        .to_latest(&mut conn)
        .unwrap();
    conn.pragma_update(None, "foreign_keys", "ON").unwrap();
    let orchestration = OrchestrationId::new();
    let tasks = [TaskId::new(), TaskId::new()];
    let workers = [WorkerId::new(), WorkerId::new()];
    conn.execute(
        "INSERT INTO orchestrations (id, short_id, goal, repo_path, base_commit, base_ref, \
           dirty_at_start, provider, model, concurrency, permission_mode, allowed_commands, \
           created_at, finished_at, last_event_id) \
         VALUES (?1, ?2, 'ship it', '/repo', ?3, 'main', 1, 'claude_code', 'haiku', 2, \
           'accept_edits', '[\"cargo\"]', 1000, 5000, 6)",
        params![orchestration, orchestration.short(), "b".repeat(40)],
    )
    .unwrap();
    for (position, task) in tasks.iter().enumerate() {
        conn.execute(
            "INSERT INTO tasks (id, orchestration_id, position, title, slug, brief) \
             VALUES (?1, ?2, ?3, ?4, ?5, 'do it')",
            params![
                task,
                orchestration,
                position,
                format!("Task {position}"),
                format!("task-{position}")
            ],
        )
        .unwrap();
    }
    for (index, (worker, task)) in workers.iter().zip(&tasks).enumerate() {
        let (state, reason) = if index == 0 {
            ("succeeded", None)
        } else {
            ("failed", Some("exit_nonzero"))
        };
        conn.execute(
            "INSERT INTO workers (id, orchestration_id, task_id, provider, model, state, \
               failure_reason, failure_message, branch, worktree_path, pid, session_id, exit_code, \
               started_at, ended_at, usage_input, usage_output, usage_final, cost_usd, cost_final, \
               last_step, denials, changed_files, hints, created_at, last_event_id) \
             VALUES (?1, ?2, ?3, 'claude_code', 'haiku', ?4, ?5, ?6, ?7, ?8, 4242, 'sess', ?9, 1100, \
               2000, 120, 30, 1, 0.25, 1, '{\"kind\":\"message\",\"text\":\"hi\"}', '[]', \
               '[{\"path\":\"a.rs\",\"status\":\"added\"}]', '[]', 1000, ?10)",
            params![
                worker,
                orchestration,
                task,
                state,
                reason,
                reason.map(|_| "boom"),
                format!("briareu/{}/task-{index}", orchestration.short()),
                format!("/data/worktrees/task-{index}"),
                i32::from(index == 1),
                index + 5,
            ],
        )
        .unwrap();
    }
    conn.execute(
        "INSERT INTO raw_lines (worker_id, line_seq, received_at, bytes) \
         VALUES (?1, 1, 1200, X'7b7d')",
        [workers[0]],
    )
    .unwrap();
    let payloads = [
        (
            workers[0],
            1,
            None,
            "runner",
            "state_changed",
            r#"{"kind":"state_changed","state":"queued","reason":null,"message":null}"#,
        ),
        (
            workers[0],
            2,
            Some(1),
            "agent",
            "message",
            r#"{"kind":"message","text":"hi"}"#,
        ),
        (
            workers[1],
            1,
            None,
            "runner",
            "state_changed",
            r#"{"kind":"state_changed","state":"queued","reason":null,"message":null}"#,
        ),
        (
            workers[1],
            2,
            None,
            "runner",
            "stderr",
            r#"{"kind":"stderr","text":"tail row, deleted below"}"#,
        ),
    ];
    for (worker, seq, raw, source, kind, payload) in payloads {
        conn.execute(
            "INSERT INTO events (orchestration_id, worker_id, seq, ts, raw_line_seq, source, kind, \
               payload) VALUES (?1, ?2, ?3, 1300, ?4, ?5, ?6, ?7)",
            params![orchestration, worker, seq, raw, source, kind, payload],
        )
        .unwrap();
    }
    // The newest row is gone but the AUTOINCREMENT counter (4) remembers it: ids are never reused.
    conn.execute("DELETE FROM events WHERE id = 4", []).unwrap();
    (orchestration, workers, tasks)
}

#[test]
fn migrating_a_phase_1_database_keeps_data_and_ids_and_links() {
    let dir = TempDir::new().unwrap();
    let (orchestration, workers, tasks) = phase_1_database(dir.path());

    let store = open(dir.path());

    let conn = store.reader().unwrap();
    let version: u32 = conn
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert_eq!(version, 3);
    // Backup of the phase 1 file, written before migrating.
    let backup = Connection::open(dir.path().join("briareu.sqlite3.bak-v1")).unwrap();
    let old_version: u32 = backup
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    let old_events: u32 = backup
        .query_row("SELECT COUNT(*) FROM events", [], |r| r.get(0))
        .unwrap();
    let old_has_role: bool = backup
        .query_row(
            "SELECT COUNT(*) > 0 FROM pragma_table_info('workers') WHERE name = 'role'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!((old_version, old_events), (1, 3));
    assert!(!old_has_role);

    // The orchestration is a manual one, untouched otherwise.
    let row = read::orchestration(&conn, orchestration).unwrap().unwrap();
    assert_eq!(row.mode, OrchestrationMode::Manual);
    assert_eq!(row.phase, None);
    assert_eq!(row.finished_at, Some(5000));
    assert_eq!(row.last_event_id, 6);
    assert_eq!(row.allowed_commands, ["cargo"]);
    assert!(row.dirty_at_start);
    assert_eq!(row.orchestration_branch, None);
    assert_eq!(row.current_plan_version, None);

    // Tasks: same ids, same order, provider and model taken from the orchestration.
    let task_rows = read::tasks(&conn, orchestration).unwrap();
    assert_eq!(task_rows.iter().map(|t| t.id).collect::<Vec<_>>(), tasks);
    assert_eq!(task_rows[1].title, "Task 1");
    assert_eq!(task_rows[1].slug, "task-1");
    assert_eq!(task_rows[1].brief, "do it");
    assert_eq!(task_rows[1].position, 1);
    assert_eq!(task_rows[0].reference, None);
    assert_eq!(task_rows[0].provider, "claude_code");
    assert_eq!(task_rows[0].model.as_deref(), Some("haiku"));
    assert!(task_rows[0].depends_on.is_empty());
    assert_eq!(task_rows[0].removed_in_version, None);

    // Workers: every phase 1 column, plus the backfilled role, attempt and base commit.
    let worker_rows = read::workers_of(&conn, orchestration).unwrap();
    assert_eq!(
        worker_rows.iter().map(|w| w.id).collect::<Vec<_>>(),
        workers
    );
    let (ok, bad) = (&worker_rows[0], &worker_rows[1]);
    assert_eq!((ok.task_id, bad.task_id), (Some(tasks[0]), Some(tasks[1])));
    assert_eq!(
        (ok.state, bad.state),
        (WorkerState::Succeeded, WorkerState::Failed)
    );
    assert_eq!(
        bad.failure,
        Some(WorkerFailure {
            reason: WorkerFailureReason::ExitNonzero,
            message: Some("boom".into())
        })
    );
    assert_eq!(
        (ok.pid, ok.session_id.as_deref()),
        (Some(4242), Some("sess"))
    );
    assert_eq!((ok.usage.input, ok.usage.output), (120, 30));
    assert_eq!(
        (ok.cost_usd, ok.cost_final, ok.usage_final),
        (Some(0.25), true, true)
    );
    assert_eq!(ok.last_step, Some(LastStep::Message { text: "hi".into() }));
    assert_eq!(
        ok.changed_files,
        Some(vec![ChangedFile {
            path: "a.rs".into(),
            status: ChangedFileStatus::Added
        }])
    );
    assert_eq!((ok.started_at, ok.ended_at), (Some(1100), Some(2000)));
    assert_eq!((ok.last_event_id, bad.last_event_id), (5, 6));
    for worker in &worker_rows {
        assert_eq!(worker.role, WorkerRole::Worker);
        assert_eq!(worker.attempt, 1);
        assert_eq!(worker.base_commit.as_deref(), Some("b".repeat(40).as_str()));
        assert_eq!(worker.cancel_by, None);
        assert_eq!(worker.waiting_question_id, None);
        assert_eq!(worker.leftover_commit, None);
    }

    // The log and the raw line keep their ids and links.
    let entries = all_entries(&store);
    assert_eq!(entries.iter().map(|e| e.id).collect::<Vec<_>>(), [1, 2, 3]);
    assert_eq!(entries[1].raw_line_seq, Some(1));
    assert_eq!(
        entries[1].body,
        EntryBody::Agent {
            event: AgentEvent::Message { text: "hi".into() }
        }
    );
    let raw = read::raw_line(&conn, workers[0], 1).unwrap().unwrap();
    assert_eq!(raw.bytes, b"{}");

    // Nothing dangles: the migration's own check and a fresh one are clean.
    let broken: u32 = conn
        .query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(broken, 0);
    let integrity: String = conn
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .unwrap();
    assert_eq!(integrity, "ok");

    // The next event id is above the old maximum, even though the newest old row was deleted.
    let id = call(&store, |ack| WriteMsg::Record {
        worker_id: workers[0],
        record: RunnerRecord::Stderr {
            text: "after".into(),
        },
        patch: WorkerPatch::default(),
        ack: Some(ack),
    })
    .unwrap();
    assert_eq!(id, 5);
    // And per-worker seq continues from the old rows.
    let last = read::worker_log_page(&conn, workers[0], 0, 100).unwrap();
    assert_eq!(last.last().map(|e| e.seq), Some(3));
}

#[test]
fn a_migrated_database_accepts_leader_rows_and_keeps_manual_behavior() {
    let dir = TempDir::new().unwrap();
    let (_, workers, _) = phase_1_database(dir.path());
    let store = open(dir.path());

    // A phase 1 worker still follows the phase 1 transitions.
    assert!(transition(&store, workers[0], WorkerState::Running).is_err());
    // And a new manual orchestration is created as before.
    let created = create(&store, 2);
    advance(&store, created.workers[0], &[WorkerState::Cancelled]);
    advance(&store, created.workers[1], &[WorkerState::Cancelled]);
    flush(&store);
    let conn = store.reader().unwrap();
    let row = read::orchestration(&conn, created.orchestration)
        .unwrap()
        .unwrap();
    assert!(row.finished_at.is_some());
    // A leader orchestration can be created next to it.
    let leader = create_leader(&store);
    let row = read::orchestration(&conn, leader.orchestration)
        .unwrap()
        .unwrap();
    assert_eq!(row.mode, OrchestrationMode::Leader);
}

#[test]
fn the_new_checks_and_indexes_reject_what_they_should() {
    let mut conn = Connection::open_in_memory().unwrap();
    Migrations::from_slice(MIGRATIONS)
        .to_latest(&mut conn)
        .unwrap();
    conn.pragma_update(None, "foreign_keys", "ON").unwrap();
    let orchestration = OrchestrationId::new();
    let other = OrchestrationId::new();
    for id in [orchestration, other] {
        conn.execute(
            "INSERT INTO orchestrations (id, short_id, goal, repo_path, base_commit, dirty_at_start, \
               provider, concurrency, permission_mode, allowed_commands, created_at) \
             VALUES (?1, ?2, 'g', '/r', 'c', 0, 'claude_code', 1, 'accept_edits', '[]', 1)",
            params![id, id.short()],
        )
        .unwrap();
    }
    let leader = WorkerId::new();
    let insert_worker = |orchestration: OrchestrationId,
                         task: Option<TaskId>,
                         role: &str,
                         state: &str,
                         attempt: u32| {
        conn.execute(
            "INSERT INTO workers (id, orchestration_id, task_id, provider, state, branch, \
               worktree_path, created_at, role, attempt) \
             VALUES (?1, ?2, ?3, 'claude_code', ?4, 'b', 'w', 1, ?5, ?6)",
            params![WorkerId::new(), orchestration, task, state, role, attempt],
        )
    };
    conn.execute(
        "INSERT INTO workers (id, orchestration_id, provider, state, branch, worktree_path, \
           created_at, role) VALUES (?1, ?2, 'claude_code', 'dormant', 'b', 'w', 1, 'leader')",
        params![leader, orchestration],
    )
    .expect("a leader without task");
    // Role and task must agree.
    assert!(insert_worker(other, None, "worker", "queued", 1).is_err());
    let task = TaskId::new();
    conn.execute(
        "INSERT INTO tasks (id, orchestration_id, ref, position, title, slug, brief) \
         VALUES (?1, ?2, 's1', 0, 't', 't', 'b')",
        params![task, orchestration],
    )
    .unwrap();
    assert!(insert_worker(orchestration, Some(task), "leader", "queued", 1).is_err());
    // New states are allowed; unknown ones are not.
    for (attempt, state) in (1..).zip(["waiting", "idle", "dormant"]) {
        insert_worker(orchestration, Some(task), "worker", state, attempt)
            .unwrap_or_else(|e| panic!("{state}: {e}"));
    }
    assert!(insert_worker(orchestration, Some(task), "worker", "paused", 9).is_err());
    // One attempt number per task.
    assert!(insert_worker(orchestration, Some(task), "worker", "queued", 1).is_err());
    // One leader per orchestration.
    assert!(insert_worker(orchestration, None, "leader", "starting", 2).is_err());
    // Refs are unique per orchestration but may repeat across orchestrations.
    let duplicate_ref = |orchestration: OrchestrationId, slug: &str| {
        conn.execute(
            "INSERT INTO tasks (id, orchestration_id, ref, position, title, slug, brief) \
             VALUES (?1, ?2, 's1', 0, 't', ?3, 'b')",
            params![TaskId::new(), orchestration, slug],
        )
    };
    assert!(duplicate_ref(orchestration, "other").is_err());
    duplicate_ref(other, "t").expect("same ref in another orchestration");
    // The title and position uniqueness of phase 1 is gone: plans reorder and retitle.
    conn.execute(
        "INSERT INTO tasks (id, orchestration_id, ref, position, title, slug, brief) \
         VALUES (?1, ?2, 's2', 0, 't', 't2', 'b')",
        params![TaskId::new(), orchestration],
    )
    .expect("same title and position");

    // Events accept the orchestrator source and nothing unknown.
    let event = |source: &str, seq: u32| {
        conn.execute(
            "INSERT INTO events (orchestration_id, worker_id, seq, ts, source, kind, payload) \
             VALUES (?1, ?2, ?3, 1, ?4, 'k', '{}')",
            params![orchestration, leader, seq, source],
        )
    };
    event("orchestrator", 1).expect("orchestrator source");
    assert!(event("elsewhere", 2).is_err());

    let refused = |sql: &str| conn.execute(sql, []).is_err();
    let accepted = |sql: &str| conn.execute(sql, []).is_ok();
    let id = |n: u8| format!("'00000000-0000-4000-8000-00000000000{n}'");
    let o = format!("'{orchestration}'");
    let w = format!("'{leader}'");
    assert!(refused(&format!(
        "UPDATE orchestrations SET mode = 'robot' WHERE id = {o}"
    )));
    assert!(refused(&format!(
        "UPDATE orchestrations SET phase = 'sleeping' WHERE id = {o}"
    )));
    assert!(accepted(&format!(
        "UPDATE orchestrations SET mode = 'leader', phase = 'awaiting_review' WHERE id = {o}"
    )));
    let plan = |status: &str, version: u8, author: &str| {
        format!(
            "INSERT INTO plan_versions (orchestration_id, version, author, rationale, plan, status, created_at) \
             VALUES ({o}, {version}, '{author}', '', '{{}}', '{status}', 1)"
        )
    };
    assert!(refused(&plan("unknown", 1, "leader")));
    assert!(refused(&plan("pending", 1, "robot")));
    assert!(accepted(&plan("superseded", 1, "user")));
    assert!(
        refused(&plan("pending", 1, "leader")),
        "primary key (orchestration, version)"
    );
    let question = |n: u8, state: &str, to: &str| {
        format!(
            "INSERT INTO questions (id, orchestration_id, ref, asked_by_worker_id, addressed_to, question, state, created_at) \
             VALUES ({}, {o}, 'q{n}', {w}, '{to}', '?', '{state}', 1)",
            id(n)
        )
    };
    assert!(refused(&question(1, "waiting", "user")));
    assert!(refused(&question(1, "open", "nobody")));
    assert!(accepted(&question(1, "open", "user")));
    assert!(
        refused(&question(2, "open", "user").replace("'q2'", "'q1'")),
        "refs are unique"
    );
    let check = |n: u8, state: &str| {
        format!(
            "INSERT INTO checks (id, orchestration_id, ref, commands, state, requested_at) \
             VALUES ({}, {o}, 'c{n}', '[]', '{state}', 1)",
            id(n)
        )
    };
    assert!(refused(&check(1, "paused")));
    assert!(accepted(&check(1, "interrupted")));
    let summary = |n: u8, state: &str| {
        format!(
            "INSERT INTO review_summaries (id, orchestration_id, round, plan_version, body, changed_files, \
               branch_commit, state, created_at) VALUES ({}, {o}, {n}, 1, '{{}}', '[]', 'c', '{state}', 1)",
            id(n)
        )
    };
    assert!(refused(&summary(1, "maybe")));
    assert!(accepted(&summary(1, "changes_requested")));
    assert!(refused(&summary(1, "pending")), "one summary per round");
    assert!(
        refused(&format!(
            "INSERT INTO leader_inbox (id, orchestration_id, seq, kind, body, created_at) VALUES ({}, {o}, 1, 'k', '{{}}', 1), ({}, {o}, 1, 'k', '{{}}', 1)",
            id(1),
            id(2)
        )),
        "seq is unique per orchestration"
    );
    assert!(refused(&format!(
        "UPDATE workers SET cancel_by = 'nobody' WHERE id = {w}"
    )));
    assert!(accepted(&format!(
        "UPDATE workers SET cancel_by = 'replan' WHERE id = {w}"
    )));
}

// --- phase 2a: change sets ------------------------------------------------------------------

struct Leader {
    orchestration: OrchestrationId,
    leader: WorkerId,
}

fn leader_orchestration(id: OrchestrationId) -> OrchestrationInsert {
    OrchestrationInsert {
        id,
        short_id: id.short(),
        goal: "ship it".into(),
        repo_path: "/repo".into(),
        base_commit: "a".repeat(40),
        base_ref: Some("main".into()),
        dirty_at_start: false,
        provider: "claude_code".into(),
        model: None,
        concurrency: 2,
        permission_mode: PermissionMode::AcceptEdits,
        allowed_commands: vec!["cargo test".into()],
        created_at: 1_000,
        leader: Some(LeaderSetup {
            leader_provider: "claude_code".into(),
            leader_model: Some("opus".into()),
            orchestration_branch: format!("briareu/{}", id.short()),
            orchestration_worktree: format!("/data/worktrees/{}/_orchestration", id.short()),
            orchestration_tip: "a".repeat(40),
        }),
    }
}

fn stage(worker_id: WorkerId, phase: &str) -> NewEntry {
    NewEntry {
        worker_id,
        body: EntryBody::Orchestrator {
            record: OrchestratorRecord::StageChanged {
                phase: phase.into(),
            },
        },
    }
}

fn apply(
    store: &Store,
    orchestration_id: OrchestrationId,
    entries: Vec<NewEntry>,
    changes: Vec<RowChange>,
) -> Result<u64, WriteError> {
    call(store, |ack| {
        WriteMsg::Apply(ChangeSet {
            orchestration_id,
            entries,
            changes,
            ack: Some(ack),
        })
    })
}

fn create_leader(store: &Store) -> Leader {
    let orchestration = OrchestrationId::new();
    let insert = leader_orchestration(orchestration);
    let leader = WorkerId::new();
    let worker = WorkerInsert {
        id: leader,
        orchestration_id: orchestration,
        task_id: None,
        role: WorkerRole::Leader,
        provider: "claude_code".into(),
        model: Some("opus".into()),
        branch: format!("briareu/{}", orchestration.short()),
        worktree_path: format!("/data/worktrees/{}/_orchestration", orchestration.short()),
        created_at: 1_000,
        attempt: 1,
        base_commit: Some("a".repeat(40)),
    };
    apply(
        store,
        orchestration,
        vec![stage(leader, "planning")],
        vec![
            RowChange::InsertOrchestration(insert),
            RowChange::InsertWorker(worker),
        ],
    )
    .expect("leader orchestration created");
    Leader {
        orchestration,
        leader,
    }
}

fn leader_task(orchestration: OrchestrationId, reference: &str, position: u32) -> TaskRow {
    TaskRow {
        reference: Some(reference.into()),
        added_in_version: Some(1),
        ..TaskRow::manual(
            TaskId::new(),
            &leader_orchestration(orchestration),
            position,
            format!("Subtask {reference}"),
            format!("subtask-{reference}"),
            "do it".into(),
        )
    }
}

fn task_worker(orchestration: OrchestrationId, task: &TaskRow, attempt: u32) -> WorkerInsert {
    WorkerInsert {
        id: WorkerId::new(),
        orchestration_id: orchestration,
        task_id: Some(task.id),
        role: WorkerRole::Worker,
        provider: "claude_code".into(),
        model: None,
        branch: format!("briareu/x/{}", task.slug),
        worktree_path: format!("/data/worktrees/x/{}", task.slug),
        created_at: 1_001,
        attempt,
        base_commit: Some("a".repeat(40)),
    }
}

fn plan_row(orchestration: OrchestrationId, version: u32) -> PlanVersionRow {
    PlanVersionRow {
        orchestration_id: orchestration,
        version,
        author: Party::Leader,
        based_on: None,
        edits_version: None,
        rationale: "because".into(),
        plan: serde_json::json!({ "subtasks": [{ "ref": "s1" }] }),
        status: PlanStatus::Pending,
        feedback: None,
        created_at: 1_002,
        decided_at: None,
        last_event_id: 0,
    }
}

fn question_row(orchestration: OrchestrationId, asker: WorkerId, reference: &str) -> QuestionRow {
    QuestionRow {
        id: QuestionId::new(),
        orchestration_id: orchestration,
        reference: reference.into(),
        asked_by_worker_id: asker,
        addressed_to: Party::Leader,
        forwards_question_id: None,
        question: "which db?".into(),
        context: Some("the brief does not say".into()),
        suggestion: None,
        tool_use_id: Some("toolu_1".into()),
        state: QuestionState::Open,
        answer: None,
        answered_by: None,
        close_reason: None,
        created_at: 1_003,
        answered_at: None,
        last_event_id: 0,
    }
}

fn inbox_row(orchestration: OrchestrationId) -> InboxRow {
    InboxRow {
        id: InboxId::new(),
        orchestration_id: orchestration,
        seq: 1,
        kind: "plan_approved".into(),
        body: serde_json::json!({ "kind": "plan_approved", "version": 1 }),
        created_at: 1_004,
        delivered_at: None,
        delivered_run: None,
        settled_at: None,
        last_event_id: 0,
    }
}

fn check_row(orchestration: OrchestrationId, reference: &str) -> CheckRow {
    CheckRow {
        id: CheckId::new(),
        orchestration_id: orchestration,
        reference: reference.into(),
        commands: vec!["cargo test".into()],
        state: CheckState::Running,
        results: serde_json::json!([]),
        requested_at: 1_005,
        ended_at: None,
        last_event_id: 0,
    }
}

fn summary_row(orchestration: OrchestrationId) -> SummaryRow {
    SummaryRow {
        id: SummaryId::new(),
        orchestration_id: orchestration,
        round: 1,
        plan_version: 1,
        body: serde_json::json!({ "recommendation": "merge" }),
        changed_files: vec![BranchFile {
            path: "src/lib.rs".into(),
            status: ChangedFileStatus::Modified,
            added: Some(3),
            removed: Some(1),
        }],
        branch_commit: "c".repeat(40),
        state: SummaryState::Pending,
        feedback: None,
        created_at: 1_006,
        decided_at: None,
        last_event_id: 0,
    }
}

fn record(worker_id: WorkerId, record: OrchestratorRecord) -> NewEntry {
    NewEntry {
        worker_id,
        body: EntryBody::Orchestrator { record },
    }
}

fn leader_to(store: &Store, leader: WorkerId, path: &[WorkerState]) {
    advance(store, leader, path);
}

#[test]
fn a_leader_orchestration_is_created_with_a_leader_row_and_its_first_entries() {
    let dir = TempDir::new().unwrap();
    let store = open(dir.path());

    let made = create_leader(&store);

    let conn = store.reader().unwrap();
    let orchestration = read::orchestration(&conn, made.orchestration)
        .unwrap()
        .unwrap();
    assert_eq!(orchestration.mode, OrchestrationMode::Leader);
    assert_eq!(orchestration.phase, Some(OrchestrationPhase::Planning));
    assert_eq!(
        orchestration.leader_provider.as_deref(),
        Some("claude_code")
    );
    assert_eq!(orchestration.leader_model.as_deref(), Some("opus"));
    assert_eq!(
        orchestration.orchestration_branch.as_deref(),
        Some(format!("briareu/{}", made.orchestration.short()).as_str())
    );
    assert_eq!(
        orchestration.orchestration_tip.as_deref(),
        Some("a".repeat(40).as_str())
    );
    assert_eq!(orchestration.finished_at, None);
    let leader = read::worker(&conn, made.leader).unwrap().unwrap();
    assert_eq!(leader.role, WorkerRole::Leader);
    assert_eq!(leader.state, WorkerState::Starting);
    assert_eq!(leader.task_id, None);
    let entries = all_entries(&store);
    assert_eq!(
        entries.len(),
        2,
        "state_changed(starting) and stage_changed"
    );
    assert_eq!(
        entries[0].body,
        EntryBody::Runner {
            record: RunnerRecord::StateChanged {
                state: WorkerState::Starting,
                reason: None,
                message: None
            }
        }
    );
    assert_eq!(
        entries[1].body,
        EntryBody::Orchestrator {
            record: OrchestratorRecord::StageChanged {
                phase: "planning".into()
            }
        }
    );
    // Both rows carry the set's last entry.
    assert_eq!(leader.last_event_id, entries[1].id);
    assert_eq!(orchestration.last_event_id, entries[1].id);
}

#[test]
fn orchestrator_entries_round_trip_through_the_log() {
    let dir = TempDir::new().unwrap();
    let store = open(dir.path());
    let made = create_leader(&store);
    let sent = vec![
        OrchestratorRecord::PlanProposed {
            version: 1,
            replan: false,
        },
        OrchestratorRecord::PlanRefused {
            errors: vec![crate::orchestrator::FieldError {
                field: "subtasks[0].depends_on[0]".into(),
                message: "unknown".into(),
            }],
        },
        OrchestratorRecord::CheckCommandFinished {
            check_id: CheckId::new(),
            index: 0,
            command: "cargo test".into(),
            exit_code: Some(0),
            signal: None,
            duration_ms: 12,
            timed_out: false,
            output: "ok".into(),
            output_truncated: false,
        },
        OrchestratorRecord::CleanupFinished {
            report: serde_json::json!({ "removed": 2 }),
        },
    ];
    let entries = sent
        .iter()
        .cloned()
        .map(|r| record(made.leader, r))
        .collect();

    apply(&store, made.orchestration, entries, Vec::new()).unwrap();

    let stored: Vec<_> = all_entries(&store)
        .into_iter()
        .filter_map(|e| match e.body {
            EntryBody::Orchestrator { record } => Some(record),
            _ => None,
        })
        .skip(1) // the stage_changed of creation
        .collect();
    assert_eq!(stored, sent);
    let conn = store.reader().unwrap();
    let kinds: Vec<String> = conn
        .prepare("SELECT kind FROM events WHERE source = 'orchestrator' ORDER BY id")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        kinds,
        [
            "stage_changed",
            "plan_proposed",
            "plan_refused",
            "check_command_finished",
            "cleanup_finished"
        ]
    );
}

#[test]
fn a_change_set_without_entries_is_refused_and_changes_nothing() {
    let dir = TempDir::new().unwrap();
    let store = open(dir.path());
    let made = create_leader(&store);
    let before = all_entries(&store).len();

    let result = apply(
        &store,
        made.orchestration,
        Vec::new(),
        vec![RowChange::PatchOrchestration(OrchestrationPatch {
            phase: Some(OrchestrationPhase::Running),
            ..OrchestrationPatch::default()
        })],
    );

    assert_eq!(result, Err(WriteError::NoEntry));
    let conn = store.reader().unwrap();
    let row = read::orchestration(&conn, made.orchestration)
        .unwrap()
        .unwrap();
    assert_eq!(row.phase, Some(OrchestrationPhase::Planning));
    assert_eq!(all_entries(&store).len(), before);
}

#[test]
fn a_refused_transition_rolls_back_the_whole_set_but_not_the_rest_of_the_batch() {
    let dir = TempDir::new().unwrap();
    let store = Store::open(dir.path(), config(50, 4000)).unwrap();
    let made = create_leader(&store);
    let task = leader_task(made.orchestration, "s1", 0);
    let before = all_entries(&store).len();
    let mut sub = store.subscribe();

    // Same batch: a log record first, then a set whose last change is refused.
    send(&store, stderr(made.leader, "unrelated"));
    let result = apply(
        &store,
        made.orchestration,
        vec![stage(made.leader, "running")],
        vec![
            RowChange::InsertTask(task.clone()),
            RowChange::InsertPlanVersion(plan_row(made.orchestration, 1)),
            RowChange::PatchOrchestration(OrchestrationPatch {
                phase: Some(OrchestrationPhase::Running),
                current_plan_version: Some(1),
                ..OrchestrationPatch::default()
            }),
            // starting -> idle is not in the leader table.
            RowChange::TransitionWorker {
                id: made.leader,
                to: WorkerState::Idle,
                reason: None,
                message: None,
                patch: WorkerPatch::default(),
            },
        ],
    );

    assert_eq!(
        result,
        Err(WriteError::InvalidTransition(InvalidTransition {
            role: WorkerRole::Leader,
            from: WorkerState::Starting,
            to: WorkerState::Idle
        }))
    );
    flush(&store);
    let conn = store.reader().unwrap();
    assert!(read::tasks(&conn, made.orchestration).unwrap().is_empty());
    assert!(
        read::plan_versions(&conn, made.orchestration)
            .unwrap()
            .is_empty()
    );
    let row = read::orchestration(&conn, made.orchestration)
        .unwrap()
        .unwrap();
    assert_eq!(row.phase, Some(OrchestrationPhase::Planning));
    assert_eq!(row.current_plan_version, None);
    let leader = read::worker(&conn, made.leader).unwrap().unwrap();
    assert_eq!(leader.state, WorkerState::Starting);
    // Only the stderr record of the same batch committed, and the broadcast says so.
    let entries = all_entries(&store);
    assert_eq!(entries.len(), before + 1);
    let batches = drain(&mut sub);
    assert!(
        batches
            .iter()
            .all(|b| b.tasks.is_empty() && b.plans.is_empty() && b.orchestrations.is_empty()),
        "{batches:?}"
    );
    assert_eq!(batches.iter().map(|b| b.entries.len()).sum::<usize>(), 1);
}

#[test]
fn constraint_errors_unknown_rows_and_foreign_entries_undo_the_set() {
    let dir = TempDir::new().unwrap();
    let store = open(dir.path());
    let made = create_leader(&store);
    let other = create_leader(&store);
    let task = leader_task(made.orchestration, "s1", 0);
    let before = all_entries(&store).len();

    // A duplicate ref is a constraint error.
    let duplicate = apply(
        &store,
        made.orchestration,
        vec![stage(made.leader, "x")],
        vec![
            RowChange::InsertTask(task.clone()),
            RowChange::InsertTask(TaskRow {
                id: TaskId::new(),
                slug: "another".into(),
                ..task.clone()
            }),
        ],
    );
    assert!(
        matches!(duplicate, Err(WriteError::Database(_))),
        "{duplicate:?}"
    );

    // Patching a row that does not exist.
    let unknown = apply(
        &store,
        made.orchestration,
        vec![stage(made.leader, "x")],
        vec![
            RowChange::InsertTask(task.clone()),
            RowChange::PatchQuestion(QuestionId::new(), QuestionPatch::default()),
        ],
    );
    assert!(
        matches!(
            unknown,
            Err(WriteError::UnknownRow {
                kind: "question",
                ..
            })
        ),
        "{unknown:?}"
    );

    // An entry for a worker of another orchestration, and a row of another orchestration.
    let foreign_entry = apply(
        &store,
        made.orchestration,
        vec![stage(other.leader, "x")],
        Vec::new(),
    );
    assert_eq!(
        foreign_entry,
        Err(WriteError::WrongOrchestration {
            expected: made.orchestration,
            found: other.orchestration
        })
    );
    let foreign_row = apply(
        &store,
        made.orchestration,
        vec![stage(made.leader, "x")],
        vec![RowChange::InsertTask(leader_task(
            other.orchestration,
            "s1",
            0,
        ))],
    );
    assert!(matches!(
        foreign_row,
        Err(WriteError::WrongOrchestration { .. })
    ));
    let foreign_worker = apply(
        &store,
        made.orchestration,
        vec![stage(made.leader, "x")],
        vec![RowChange::PatchWorker(other.leader, WorkerPatch::default())],
    );
    assert!(matches!(
        foreign_worker,
        Err(WriteError::WrongOrchestration { .. })
    ));
    let missing_worker = apply(
        &store,
        made.orchestration,
        vec![stage(WorkerId::new(), "x")],
        Vec::new(),
    );
    assert!(matches!(missing_worker, Err(WriteError::UnknownWorker(_))));

    let conn = store.reader().unwrap();
    assert!(read::tasks(&conn, made.orchestration).unwrap().is_empty());
    assert_eq!(all_entries(&store).len(), before);
}

#[test]
fn every_changed_row_of_every_kind_gets_the_last_entry_and_is_published() {
    let dir = TempDir::new().unwrap();
    let store = open(dir.path());
    let made = create_leader(&store);
    let task = leader_task(made.orchestration, "s1", 0);
    let worker = task_worker(made.orchestration, &task, 1);
    let worker_id = worker.id;
    let plan = plan_row(made.orchestration, 1);
    let question = QuestionRow {
        suggestion: Some("sqlite".into()),
        ..question_row(made.orchestration, made.leader, "q1")
    };
    let inbox = inbox_row(made.orchestration);
    let check = check_row(made.orchestration, "c1");
    let summary = summary_row(made.orchestration);
    let (question_id, inbox_id, check_id, summary_id) =
        (question.id, inbox.id, check.id, summary.id);
    let mut sub = store.subscribe();

    let last = apply(
        &store,
        made.orchestration,
        vec![
            stage(made.leader, "running"),
            record(
                made.leader,
                OrchestratorRecord::PlanProposed {
                    version: 1,
                    replan: false,
                },
            ),
        ],
        vec![
            RowChange::InsertTask(task.clone()),
            RowChange::InsertWorker(worker),
            RowChange::InsertPlanVersion(plan),
            RowChange::InsertQuestion(question),
            RowChange::InsertInbox(inbox),
            RowChange::InsertCheck(check),
            RowChange::InsertSummary(summary),
            RowChange::PatchOrchestration(OrchestrationPatch {
                phase: Some(OrchestrationPhase::Running),
                current_plan_version: Some(1),
                pending_plan_version: Some(Some(2)),
                orchestration_tip: Some("d".repeat(40)),
                ..OrchestrationPatch::default()
            }),
            RowChange::TransitionWorker {
                id: made.leader,
                to: WorkerState::Running,
                reason: None,
                message: None,
                patch: WorkerPatch {
                    session_id: Some("session".into()),
                    ..WorkerPatch::default()
                },
            },
        ],
    )
    .unwrap();

    let conn = store.reader().unwrap();
    let entries = all_entries(&store);
    assert_eq!(entries.last().map(|e| e.id), Some(last));
    // Creation (2) + the new worker's queued entry + the leader's transition + the 2 of the set.
    assert_eq!(entries.len(), 2 + 1 + 1 + 2);
    let orchestration = read::orchestration(&conn, made.orchestration)
        .unwrap()
        .unwrap();
    assert_eq!(orchestration.phase, Some(OrchestrationPhase::Running));
    assert_eq!(orchestration.current_plan_version, Some(1));
    assert_eq!(orchestration.pending_plan_version, Some(2));
    assert_eq!(orchestration.last_event_id, last);
    let tasks = read::tasks(&conn, made.orchestration).unwrap();
    assert_eq!(
        tasks,
        [TaskRow {
            last_event_id: last,
            ..task.clone()
        }]
    );
    let leader = read::worker(&conn, made.leader).unwrap().unwrap();
    let new_worker = read::worker(&conn, worker_id).unwrap().unwrap();
    assert_eq!(leader.state, WorkerState::Running);
    assert_eq!(leader.session_id.as_deref(), Some("session"));
    assert_eq!(
        (new_worker.state, new_worker.task_id),
        (WorkerState::Queued, Some(task.id))
    );
    assert_eq!(
        (new_worker.role, new_worker.attempt),
        (WorkerRole::Worker, 1)
    );
    assert_eq!(
        new_worker.base_commit.as_deref(),
        Some("a".repeat(40).as_str())
    );
    assert_eq!(
        (leader.last_event_id, new_worker.last_event_id),
        (last, last)
    );
    let plans = read::plan_versions(&conn, made.orchestration).unwrap();
    assert_eq!(plans.len(), 1);
    assert_eq!(plans[0].last_event_id, last);
    assert_eq!(
        plans[0].plan,
        serde_json::json!({ "subtasks": [{ "ref": "s1" }] })
    );
    let questions = read::questions(&conn, made.orchestration).unwrap();
    assert_eq!((questions.len(), questions[0].last_event_id), (1, last));
    assert_eq!(questions[0].reference, "q1");
    assert_eq!(questions[0].suggestion.as_deref(), Some("sqlite"));
    let inbox = read::inbox(&conn, made.orchestration).unwrap();
    assert_eq!((inbox.len(), inbox[0].last_event_id), (1, last));
    let checks = read::checks(&conn, made.orchestration).unwrap();
    assert_eq!((checks.len(), checks[0].last_event_id), (1, last));
    assert_eq!(checks[0].commands, ["cargo test"]);
    let summaries = read::summaries(&conn, made.orchestration).unwrap();
    assert_eq!((summaries.len(), summaries[0].last_event_id), (1, last));
    assert_eq!(summaries[0].changed_files[0].path, "src/lib.rs");
    assert_eq!(
        (
            summaries[0].changed_files[0].added,
            summaries[0].changed_files[0].removed
        ),
        (Some(3), Some(1))
    );
    // Single-row reads agree with the lists.
    assert_eq!(read::task(&conn, task.id).unwrap(), Some(tasks[0].clone()));
    assert_eq!(
        read::plan_version(&conn, made.orchestration, 1)
            .unwrap()
            .as_ref(),
        Some(&plans[0])
    );
    assert_eq!(
        read::question(&conn, question_id).unwrap().as_ref(),
        Some(&questions[0])
    );
    assert_eq!(
        read::inbox_row(&conn, inbox_id).unwrap().as_ref(),
        Some(&inbox[0])
    );
    assert_eq!(
        read::check(&conn, check_id).unwrap().as_ref(),
        Some(&checks[0])
    );
    assert_eq!(
        read::summary(&conn, summary_id).unwrap().as_ref(),
        Some(&summaries[0])
    );

    // One committed batch carries the new entries and the re-read rows of each kind.
    let batches = drain(&mut sub);
    assert_eq!(batches.len(), 1);
    let batch = &batches[0];
    assert_eq!(batch.cursor, last);
    assert_eq!(batch.entries.len(), 4);
    assert_eq!(batch.tasks, tasks);
    assert_eq!(batch.plans, plans);
    assert_eq!(batch.questions, questions);
    assert_eq!(batch.inbox, inbox);
    assert_eq!(batch.checks, checks);
    assert_eq!(batch.summaries, summaries);
    assert_eq!(batch.orchestrations, [orchestration]);
    assert_eq!(batch.workers.len(), 2);

    // Catching up from before the set finds the same rows in every table.
    let after = last - 4;
    assert_eq!(read::tasks_changed_after(&conn, after).unwrap(), tasks);
    assert_eq!(
        read::plan_versions_changed_after(&conn, after).unwrap(),
        plans
    );
    assert_eq!(
        read::questions_changed_after(&conn, after).unwrap(),
        questions
    );
    assert_eq!(read::inbox_changed_after(&conn, after).unwrap(), inbox);
    assert_eq!(read::checks_changed_after(&conn, after).unwrap(), checks);
    assert_eq!(
        read::summaries_changed_after(&conn, after).unwrap(),
        summaries
    );

    // A second set that only patches rows moves each patched row to its entry.
    let mut sub = store.subscribe();
    let second = apply(
        &store,
        made.orchestration,
        vec![record(
            made.leader,
            OrchestratorRecord::PlanApproved {
                version: 1,
                feedback: None,
            },
        )],
        vec![
            RowChange::PatchTask(
                task.id,
                TaskPatch {
                    position: Some(3),
                    title: Some("Renamed".into()),
                    depends_on: Some(vec![]),
                    changed_in_version: Some(2),
                    accepted_worker_id: Some(worker_id),
                    accepted_at: Some(2_000),
                    accept_commit: Some("e".repeat(40)),
                    conflict: Some(Some(serde_json::json!({ "files": ["a"] }))),
                    ..TaskPatch::default()
                },
            ),
            RowChange::PatchPlanVersion(
                made.orchestration,
                1,
                PlanVersionPatch {
                    status: Some(PlanStatus::Approved),
                    feedback: Some("ok".into()),
                    decided_at: Some(2_000),
                },
            ),
            RowChange::PatchQuestion(
                question_id,
                QuestionPatch {
                    state: Some(QuestionState::Answered),
                    answer: Some("postgres".into()),
                    answered_by: Some(Party::Leader),
                    answered_at: Some(2_000),
                    close_reason: None,
                },
            ),
            RowChange::PatchInbox(
                inbox_id,
                InboxPatch {
                    delivered_at: Some(2_000),
                    delivered_run: Some(1),
                    settled_at: None,
                },
            ),
            RowChange::PatchCheck(
                check_id,
                CheckPatch {
                    state: Some(CheckState::Finished),
                    results: Some(serde_json::json!([{ "exit_code": 0 }])),
                    ended_at: Some(2_000),
                },
            ),
            RowChange::PatchSummary(
                summary_id,
                SummaryPatch {
                    state: Some(SummaryState::Approved),
                    feedback: None,
                    decided_at: Some(2_000),
                },
            ),
        ],
    )
    .unwrap();

    let task_now = read::task(&conn, task.id).unwrap().unwrap();
    assert_eq!((task_now.position, task_now.title.as_str()), (3, "Renamed"));
    assert_eq!(task_now.changed_in_version, Some(2));
    assert_eq!(task_now.accepted_worker_id, Some(worker_id));
    assert_eq!(
        task_now.conflict,
        Some(serde_json::json!({ "files": ["a"] }))
    );
    assert_eq!(task_now.slug, task.slug, "the slug is fixed at creation");
    assert_eq!(task_now.last_event_id, second);
    let plan_now = read::plan_version(&conn, made.orchestration, 1)
        .unwrap()
        .unwrap();
    assert_eq!(
        (
            plan_now.status,
            plan_now.feedback.as_deref(),
            plan_now.last_event_id
        ),
        (PlanStatus::Approved, Some("ok"), second)
    );
    let question_now = read::question(&conn, question_id).unwrap().unwrap();
    assert_eq!(
        (
            question_now.state,
            question_now.answer.as_deref(),
            question_now.last_event_id
        ),
        (QuestionState::Answered, Some("postgres"), second)
    );
    let inbox_now = read::inbox_row(&conn, inbox_id).unwrap().unwrap();
    assert_eq!(
        (inbox_now.delivered_run, inbox_now.last_event_id),
        (Some(1), second)
    );
    let check_now = read::check(&conn, check_id).unwrap().unwrap();
    assert_eq!(
        (check_now.state, check_now.last_event_id),
        (CheckState::Finished, second)
    );
    assert_eq!(check_now.results, serde_json::json!([{ "exit_code": 0 }]));
    let summary_now = read::summary(&conn, summary_id).unwrap().unwrap();
    assert_eq!(
        (summary_now.state, summary_now.last_event_id),
        (SummaryState::Approved, second)
    );
    // Rows the set did not touch keep their old marker.
    assert_eq!(
        read::worker(&conn, made.leader)
            .unwrap()
            .unwrap()
            .last_event_id,
        last
    );
    assert_eq!(
        read::orchestration(&conn, made.orchestration)
            .unwrap()
            .unwrap()
            .last_event_id,
        last
    );
    let batch = &drain(&mut sub)[0];
    assert_eq!(
        (
            batch.tasks.len(),
            batch.plans.len(),
            batch.questions.len(),
            batch.inbox.len(),
            batch.checks.len(),
            batch.summaries.len()
        ),
        (1, 1, 1, 1, 1, 1)
    );
    assert!(batch.workers.is_empty() && batch.orchestrations.is_empty());
    assert_eq!(read::tasks_changed_after(&conn, last).unwrap().len(), 1);
    assert_eq!(read::summaries_changed_after(&conn, last).unwrap().len(), 1);
    assert!(read::tasks_changed_after(&conn, second).unwrap().is_empty());
}

#[test]
fn clearable_columns_can_be_set_and_cleared() {
    let dir = TempDir::new().unwrap();
    let store = open(dir.path());
    let made = create_leader(&store);
    let task = leader_task(made.orchestration, "s1", 0);
    apply(
        &store,
        made.orchestration,
        vec![stage(made.leader, "x")],
        vec![
            RowChange::InsertTask(TaskRow {
                model: Some("haiku".into()),
                ..task.clone()
            }),
            RowChange::PatchOrchestration(OrchestrationPatch {
                pending_plan_version: Some(Some(3)),
                cleanup: Some(serde_json::json!({ "ok": true })),
                ..OrchestrationPatch::default()
            }),
        ],
    )
    .unwrap();
    let conn = store.reader().unwrap();
    assert_eq!(
        read::task(&conn, task.id)
            .unwrap()
            .unwrap()
            .model
            .as_deref(),
        Some("haiku")
    );
    assert_eq!(
        read::orchestration(&conn, made.orchestration)
            .unwrap()
            .unwrap()
            .pending_plan_version,
        Some(3)
    );

    apply(
        &store,
        made.orchestration,
        vec![stage(made.leader, "y")],
        vec![
            RowChange::PatchTask(
                task.id,
                TaskPatch {
                    model: Some(None),
                    removed_in_version: Some(Some(2)),
                    conflict: Some(Some(serde_json::json!({}))),
                    ..TaskPatch::default()
                },
            ),
            RowChange::PatchOrchestration(OrchestrationPatch {
                pending_plan_version: Some(None),
                ..OrchestrationPatch::default()
            }),
        ],
    )
    .unwrap();
    let row = read::task(&conn, task.id).unwrap().unwrap();
    assert_eq!((row.model, row.removed_in_version), (None, Some(2)));
    let orchestration = read::orchestration(&conn, made.orchestration)
        .unwrap()
        .unwrap();
    assert_eq!(orchestration.pending_plan_version, None);
    assert_eq!(
        orchestration.cleanup,
        Some(serde_json::json!({ "ok": true })),
        "untouched columns stay"
    );

    apply(
        &store,
        made.orchestration,
        vec![stage(made.leader, "z")],
        vec![RowChange::PatchTask(
            task.id,
            TaskPatch {
                removed_in_version: Some(None),
                conflict: Some(None),
                ..TaskPatch::default()
            },
        )],
    )
    .unwrap();
    let row = read::task(&conn, task.id).unwrap().unwrap();
    assert_eq!((row.removed_in_version, row.conflict), (None, None));
}

#[test]
fn a_leader_orchestration_finishes_only_through_its_phase() {
    let dir = TempDir::new().unwrap();
    let store = open(dir.path());
    let made = create_leader(&store);
    let task = leader_task(made.orchestration, "s1", 0);
    let worker = task_worker(made.orchestration, &task, 1);
    let worker_id = worker.id;
    apply(
        &store,
        made.orchestration,
        vec![stage(made.leader, "running")],
        vec![RowChange::InsertTask(task), RowChange::InsertWorker(worker)],
    )
    .unwrap();
    let conn = store.reader().unwrap();
    let finished = |conn: &Connection| {
        read::orchestration(conn, made.orchestration)
            .unwrap()
            .unwrap()
            .finished_at
    };

    // Every worker of the orchestration ending does not finish it.
    advance(&store, worker_id, &[WorkerState::Cancelled]);
    leader_to(
        &store,
        made.leader,
        &[WorkerState::Running, WorkerState::Idle, WorkerState::Failed],
    );
    flush(&store);
    assert_eq!(finished(&conn), None);

    // A phase that is not final does not either.
    apply(
        &store,
        made.orchestration,
        vec![stage(made.leader, "reviewing")],
        vec![RowChange::PatchOrchestration(OrchestrationPatch {
            phase: Some(OrchestrationPhase::AwaitingReview),
            ..OrchestrationPatch::default()
        })],
    )
    .unwrap();
    assert_eq!(finished(&conn), None);

    // `completed` does, once.
    let last = apply(
        &store,
        made.orchestration,
        vec![stage(made.leader, "completed")],
        vec![RowChange::PatchOrchestration(OrchestrationPatch {
            phase: Some(OrchestrationPhase::Completed),
            ..OrchestrationPatch::default()
        })],
    )
    .unwrap();
    let first = finished(&conn).expect("finished");
    assert_eq!(
        read::orchestration(&conn, made.orchestration)
            .unwrap()
            .unwrap()
            .last_event_id,
        last
    );
    apply(
        &store,
        made.orchestration,
        vec![stage(made.leader, "again")],
        vec![RowChange::PatchOrchestration(OrchestrationPatch {
            phase: Some(OrchestrationPhase::Cancelled),
            ..OrchestrationPatch::default()
        })],
    )
    .unwrap();
    assert_eq!(finished(&conn), Some(first), "finished_at is set once");
}

#[test]
fn a_phase_cannot_be_set_on_a_manual_orchestration() {
    let dir = TempDir::new().unwrap();
    let store = open(dir.path());
    let manual = create(&store, 1);

    let result = apply(
        &store,
        manual.orchestration,
        vec![NewEntry {
            worker_id: manual.workers[0],
            body: EntryBody::Orchestrator {
                record: OrchestratorRecord::StageChanged {
                    phase: "planning".into(),
                },
            },
        }],
        vec![RowChange::PatchOrchestration(OrchestrationPatch {
            phase: Some(OrchestrationPhase::Planning),
            ..OrchestrationPatch::default()
        })],
    );

    assert_eq!(
        result,
        Err(WriteError::NotLeaderOrchestration(manual.orchestration))
    );
}

#[test]
fn transitions_in_a_change_set_follow_the_role_aware_table() {
    let dir = TempDir::new().unwrap();
    let store = open(dir.path());
    let made = create_leader(&store);
    let task = leader_task(made.orchestration, "s1", 0);
    let worker = task_worker(made.orchestration, &task, 1);
    let worker_id = worker.id;
    apply(
        &store,
        made.orchestration,
        vec![stage(made.leader, "running")],
        vec![RowChange::InsertTask(task), RowChange::InsertWorker(worker)],
    )
    .unwrap();
    let transition_in_set = |id: WorkerId, to: WorkerState| {
        apply(
            &store,
            made.orchestration,
            vec![stage(made.leader, "t")],
            vec![RowChange::TransitionWorker {
                id,
                to,
                reason: None,
                message: None,
                patch: WorkerPatch::default(),
            }],
        )
    };

    // Leader: starting -> running -> idle -> running -> idle -> dormant -> starting.
    for to in [
        WorkerState::Running,
        WorkerState::Idle,
        WorkerState::Running,
        WorkerState::Idle,
        WorkerState::Dormant,
        WorkerState::Starting,
    ] {
        transition_in_set(made.leader, to).unwrap_or_else(|e| panic!("leader -> {to:?}: {e}"));
    }
    // A leader never waits, a worker never idles.
    assert!(transition_in_set(made.leader, WorkerState::Waiting).is_err());
    advance(
        &store,
        worker_id,
        &[WorkerState::Starting, WorkerState::Running],
    );
    assert!(transition_in_set(worker_id, WorkerState::Idle).is_err());
    assert!(transition_in_set(worker_id, WorkerState::Dormant).is_err());
    // Worker: running <-> waiting.
    transition_in_set(worker_id, WorkerState::Waiting).unwrap();
    transition_in_set(worker_id, WorkerState::Running).unwrap();
    transition_in_set(worker_id, WorkerState::Waiting).unwrap();
    // The runner's end wins over a late conductor "back to running": waiting -> interrupted works,
    // then the late waiting -> running is refused.
    advance(&store, worker_id, &[WorkerState::Interrupted]);
    assert!(transition_in_set(worker_id, WorkerState::Running).is_err());

    // The standalone message uses the same table (a leader can go idle there too).
    let other = create_leader(&store);
    leader_to(
        &store,
        other.leader,
        &[WorkerState::Running, WorkerState::Idle],
    );
    assert!(transition(&store, other.leader, WorkerState::Queued).is_err());
}

#[test]
fn leaving_waiting_clears_the_question_and_cancel_reasons_are_stored() {
    let dir = TempDir::new().unwrap();
    let store = open(dir.path());
    let made = create_leader(&store);
    let task = leader_task(made.orchestration, "s1", 0);
    let worker = task_worker(made.orchestration, &task, 2);
    let worker_id = worker.id;
    let question = question_row(made.orchestration, worker_id, "q1");
    let question_id = question.id;
    apply(
        &store,
        made.orchestration,
        vec![stage(made.leader, "running")],
        vec![RowChange::InsertTask(task), RowChange::InsertWorker(worker)],
    )
    .unwrap();
    advance(
        &store,
        worker_id,
        &[WorkerState::Starting, WorkerState::Running],
    );

    apply(
        &store,
        made.orchestration,
        vec![record(
            worker_id,
            OrchestratorRecord::QuestionAsked {
                question_id,
                reference: "q1".into(),
                addressed_to: "leader".into(),
                forwards: None,
            },
        )],
        vec![
            RowChange::InsertQuestion(question),
            RowChange::TransitionWorker {
                id: worker_id,
                to: WorkerState::Waiting,
                reason: None,
                message: None,
                patch: WorkerPatch {
                    waiting_question_id: Some(Some(question_id)),
                    waiting_since: Some(Some(3_000)),
                    ..WorkerPatch::default()
                },
            },
        ],
    )
    .unwrap();
    let conn = store.reader().unwrap();
    let waiting = read::worker(&conn, worker_id).unwrap().unwrap();
    assert_eq!(waiting.state, WorkerState::Waiting);
    assert_eq!(waiting.waiting_question_id, Some(question_id));
    assert_eq!(waiting.waiting_since, Some(3_000));
    assert_eq!(waiting.attempt, 2);

    apply(
        &store,
        made.orchestration,
        vec![stage(made.leader, "cancel")],
        vec![RowChange::TransitionWorker {
            id: worker_id,
            to: WorkerState::Cancelled,
            reason: Some(StateReason::Cancel(CancelledBy::Leader)),
            message: Some("the approach changed".into()),
            patch: WorkerPatch {
                leftover_commit: Some("f".repeat(40)),
                ..WorkerPatch::default()
            },
        }],
    )
    .unwrap();

    let cancelled = read::worker(&conn, worker_id).unwrap().unwrap();
    assert_eq!(cancelled.state, WorkerState::Cancelled);
    assert_eq!(cancelled.cancel_by, Some(CancelledBy::Leader));
    assert_eq!(
        cancelled.cancel_message.as_deref(),
        Some("the approach changed")
    );
    assert_eq!(
        (cancelled.waiting_question_id, cancelled.waiting_since),
        (None, None)
    );
    assert_eq!(
        cancelled.leftover_commit.as_deref(),
        Some("f".repeat(40).as_str())
    );
    let log = read::worker_log_page(&conn, worker_id, 0, 100).unwrap();
    assert_eq!(
        log.last().map(|e| &e.body),
        Some(&EntryBody::Runner {
            record: RunnerRecord::StateChanged {
                state: WorkerState::Cancelled,
                reason: Some(StateReason::Cancel(CancelledBy::Leader)),
                message: Some("the approach changed".into()),
            }
        })
    );
}

#[test]
fn a_worker_can_be_rerun_as_a_second_attempt_and_the_pair_is_unique() {
    let dir = TempDir::new().unwrap();
    let store = open(dir.path());
    let made = create_leader(&store);
    let task = leader_task(made.orchestration, "s1", 0);
    let first = task_worker(made.orchestration, &task, 1);
    let second = task_worker(made.orchestration, &task, 2);
    let duplicate = task_worker(made.orchestration, &task, 2);
    apply(
        &store,
        made.orchestration,
        vec![stage(made.leader, "running")],
        vec![
            RowChange::InsertTask(task),
            RowChange::InsertWorker(first),
            RowChange::InsertWorker(second),
        ],
    )
    .unwrap();

    let again = apply(
        &store,
        made.orchestration,
        vec![stage(made.leader, "rerun")],
        vec![RowChange::InsertWorker(duplicate)],
    );

    assert!(matches!(again, Err(WriteError::Database(_))), "{again:?}");
    let conn = store.reader().unwrap();
    let workers = read::workers_of(&conn, made.orchestration).unwrap();
    assert_eq!(workers.len(), 3, "the leader and two attempts");
    assert_eq!(
        workers.iter().map(|w| w.attempt).collect::<Vec<_>>(),
        [1, 1, 2]
    );
}

// --- phase 2a: recovery ---------------------------------------------------------------------

struct Scenario {
    made: Leader,
    worker: Option<WorkerId>,
    check: Option<CheckId>,
    worker_question: Option<QuestionId>,
    user_question: QuestionId,
}

/// A leader orchestration with the leader walked through `leader_path`, optionally a running
/// worker (with an open question to the leader) and a running check, plus a question the leader
/// asked the user.
fn scenario(store: &Store, leader_path: &[WorkerState], worker: bool, check: bool) -> Scenario {
    let made = create_leader(store);
    advance(store, made.leader, leader_path);
    let user_question = question_row(made.orchestration, made.leader, "q1");
    let user_question_id = user_question.id;
    let mut changes = vec![RowChange::InsertQuestion(QuestionRow {
        addressed_to: Party::User,
        suggestion: Some("sqlite".into()),
        ..user_question
    })];
    let mut worker_id = None;
    let mut worker_question = None;
    if worker {
        let task = leader_task(made.orchestration, "s1", 0);
        let insert = task_worker(made.orchestration, &task, 1);
        worker_id = Some(insert.id);
        let question = question_row(made.orchestration, insert.id, "q2");
        worker_question = Some(question.id);
        changes.push(RowChange::InsertTask(task));
        changes.push(RowChange::InsertWorker(insert));
        changes.push(RowChange::InsertQuestion(question));
    }
    let mut check_id = None;
    if check {
        let row = check_row(made.orchestration, "c1");
        check_id = Some(row.id);
        changes.push(RowChange::InsertCheck(row));
    }
    apply(
        store,
        made.orchestration,
        vec![stage(made.leader, "running")],
        changes,
    )
    .unwrap();
    if let Some(id) = worker_id {
        advance(
            store,
            id,
            &[
                WorkerState::Starting,
                WorkerState::Running,
                WorkerState::Waiting,
            ],
        );
    }
    Scenario {
        made,
        worker: worker_id,
        check: check_id,
        worker_question,
        user_question: user_question_id,
    }
}

#[test]
fn recovery_applies_the_leader_rules_of_the_stop_table() {
    let dir = TempDir::new().unwrap();
    let store = open(dir.path());
    use WorkerState::{Failed, Idle, Running};
    // 1. Idle leader, nothing else active (a plan waits for approval): dormant.
    let idle_alone = scenario(&store, &[Running, Idle], false, false);
    // 2. A turn is running with a blocked worker and a running check: everything interrupted.
    let busy = scenario(&store, &[Running], true, true);
    // 3. Idle leader but a worker is active: interrupted.
    let idle_with_worker = scenario(&store, &[Running, Idle], true, false);
    // 4. Idle leader but a check is running: interrupted.
    let idle_with_check = scenario(&store, &[Running, Idle], false, true);
    // 5. The leader crashed earlier and its workers kept running: the leader stays failed.
    let crashed = scenario(&store, &[Running, Failed], true, false);
    // 6. The leader never got past starting: interrupted.
    let starting = scenario(&store, &[], false, false);
    flush(&store);
    let conn = store.reader().unwrap();
    let mut sub = store.subscribe();

    let recovered = call(&store, |ack| WriteMsg::Recover { ack }).unwrap();

    let state = |id: WorkerId| read::worker(&conn, id).unwrap().unwrap().state;
    assert_eq!(state(idle_alone.made.leader), WorkerState::Dormant);
    assert_eq!(state(busy.made.leader), WorkerState::Interrupted);
    assert_eq!(state(busy.worker.unwrap()), WorkerState::Interrupted);
    assert_eq!(
        state(idle_with_worker.made.leader),
        WorkerState::Interrupted
    );
    assert_eq!(
        state(idle_with_worker.worker.unwrap()),
        WorkerState::Interrupted
    );
    assert_eq!(state(idle_with_check.made.leader), WorkerState::Interrupted);
    assert_eq!(state(crashed.made.leader), WorkerState::Failed);
    assert_eq!(state(crashed.worker.unwrap()), WorkerState::Interrupted);
    assert_eq!(state(starting.made.leader), WorkerState::Interrupted);
    // Every recovered row, leader or worker, is reported for the orphan sweep; the failed leader
    // was not active.
    assert!(recovered.contains(&idle_alone.made.leader));
    assert!(recovered.contains(&busy.made.leader));
    assert!(!recovered.contains(&crashed.made.leader));
    assert_eq!(recovered.len(), 8);

    // A dormant leader's entry has no reason; interrupted ones say the app closed.
    let last_of = |id: WorkerId| {
        read::worker_log_page(&conn, id, 0, 1000)
            .unwrap()
            .into_iter()
            .rfind(|entry| matches!(entry.body, EntryBody::Runner { .. }))
            .unwrap()
    };
    assert_eq!(
        last_of(idle_alone.made.leader).body,
        EntryBody::Runner {
            record: RunnerRecord::StateChanged {
                state: WorkerState::Dormant,
                reason: None,
                message: None
            }
        }
    );
    let interrupted = last_of(busy.made.leader);
    assert_eq!(
        interrupted.body,
        EntryBody::Runner {
            record: RunnerRecord::StateChanged {
                state: WorkerState::Interrupted,
                reason: Some(StateReason::Interrupt(InterruptReason::AppClosed)),
                message: None
            }
        }
    );
    assert_eq!(
        read::worker(&conn, busy.made.leader)
            .unwrap()
            .unwrap()
            .last_event_id,
        interrupted.id
    );

    // Checks that were running are interrupted, with an entry in the leader's log.
    for scenario in [&busy, &idle_with_check] {
        let check = read::check(&conn, scenario.check.unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(check.state, CheckState::Interrupted);
        assert!(check.ended_at.is_some());
        let logged = read::worker_log_page(&conn, scenario.made.leader, 0, 1000).unwrap();
        assert!(logged.iter().any(|e| e.id == check.last_event_id
            && matches!(&e.body, EntryBody::Orchestrator { record: OrchestratorRecord::CheckInterrupted { check_id } } if *check_id == check.id)));
    }

    // The question an interrupted worker was blocked on is closed; the user's stays open.
    let closed = read::question(&conn, busy.worker_question.unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(closed.state, QuestionState::Closed);
    assert_eq!(closed.close_reason.as_deref(), Some("worker_ended"));
    let worker_row = read::worker(&conn, busy.worker.unwrap()).unwrap().unwrap();
    assert_eq!(
        (worker_row.waiting_question_id, worker_row.waiting_since),
        (None, None)
    );
    for scenario in [&idle_alone, &busy, &crashed] {
        let open = read::question(&conn, scenario.user_question)
            .unwrap()
            .unwrap();
        assert_eq!(open.state, QuestionState::Open);
    }

    // Leader orchestrations are not finished by recovery, and the changes are broadcast.
    for scenario in [&idle_alone, &busy, &crashed, &starting] {
        let row = read::orchestration(&conn, scenario.made.orchestration)
            .unwrap()
            .unwrap();
        assert_eq!(row.finished_at, None);
    }
    let batch = &drain(&mut sub)[0];
    assert_eq!(batch.checks.len(), 2);
    assert_eq!(
        batch.questions.len(),
        3,
        "the three blocked workers' questions"
    );
    assert_eq!(batch.workers.len(), 8);
}

#[test]
fn recovery_leaves_a_settled_leader_orchestration_alone() {
    let dir = TempDir::new().unwrap();
    let store = open(dir.path());
    let done = scenario(
        &store,
        &[WorkerState::Running, WorkerState::Succeeded],
        false,
        false,
    );
    flush(&store);
    let before = all_entries(&store).len();

    let recovered = call(&store, |ack| WriteMsg::Recover { ack }).unwrap();

    assert!(recovered.is_empty());
    assert_eq!(all_entries(&store).len(), before);
    let conn = store.reader().unwrap();
    assert_eq!(
        read::worker(&conn, done.made.leader)
            .unwrap()
            .unwrap()
            .state,
        WorkerState::Succeeded
    );
}

#[test]
fn a_summary_stored_before_line_counts_and_verdicts_still_reads() {
    let files: Vec<BranchFile> =
        serde_json::from_str(r#"[{"path": "a.txt", "status": "added"}]"#).unwrap();
    assert_eq!(
        files,
        [BranchFile {
            path: "a.txt".into(),
            status: ChangedFileStatus::Added,
            added: None,
            removed: None,
        }]
    );
    let body: crate::orchestrator::SummaryBody = serde_json::from_value(serde_json::json!({
        "subtasks": [], "checks": [], "known_issues": "", "recommendation": "merge",
    }))
    .unwrap();
    assert_eq!(body.verdict, None);
}
