//! Store tests against real temp-dir databases. The store is crate-private, so they live here
//! instead of in `tests/`.

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use rusqlite::Connection;
use rusqlite_migration::{M, Migrations};
use tempfile::TempDir;
use tokio::sync::broadcast::Receiver;
use tokio::sync::{broadcast, oneshot};

use super::rows::{
    OrchestrationInsert, PermissionMode, TaskRow, WorkerFailure, WorkerInsert, WorkerPatch,
};
use super::writer::{Ack, LineOutcome, WriteError, WriteMsg};
use super::{CommittedBatch, MIGRATIONS, OpenError, Store, StoreConfig, read};
use crate::event::{AgentEvent, TokenUsage};
use crate::id::{OrchestrationId, TaskId, WorkerId};
use crate::log::{ChangedFile, ChangedFileStatus, EntryBody, LastStep, RunnerRecord, WorkerHint};
use crate::state::{InterruptReason, StateReason, WorkerFailureReason, WorkerState};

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
    };
    let mut tasks = Vec::new();
    let mut workers = Vec::new();
    for position in 0..worker_count {
        let task_id = TaskId::new();
        tasks.push(TaskRow {
            id: task_id,
            orchestration_id: orchestration,
            position: u32::try_from(position).unwrap(),
            title: format!("task {position}"),
            slug: format!("task-{position}"),
            brief: "do it".into(),
        });
        workers.push(WorkerInsert {
            id: WorkerId::new(),
            orchestration_id: orchestration,
            task_id,
            provider: "claude_code".into(),
            model: Some("haiku".into()),
            branch: format!("orquestra/{short_id}/task-{position}"),
            worktree_path: format!("/data/worktrees/{short_id}/task-{position}"),
            created_at: 1_000,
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
fn fresh_open_creates_the_schema_at_version_one() {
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
    assert_eq!(version, 1);
    assert_eq!(tables, 5);
    assert_eq!(mode, "wal");
    assert!(!dir.path().join("orquestra.sqlite3.bak-v0").exists());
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
    let db = dir.path().join("orquestra.sqlite3");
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
                supported: 1
            }
        ),
        "{error:?}"
    );
    assert_eq!(std::fs::read(&db).unwrap(), before);
    assert!(!dir.path().join("orquestra.sqlite3.bak-v99").exists());
    // The lock was released with the failed open.
    drop(error);
    assert!(matches!(
        Store::open(dir.path(), StoreConfig::default()),
        Err(OpenError::SchemaTooNew { .. })
    ));
}

#[test]
fn a_non_empty_database_is_backed_up_before_pending_migrations() {
    // The migration list is a parameter of `open_with`, so the test applies a second, test-only
    // migration on top of the real first one to simulate "database at v1, binary at v2".
    let v2 = [
        MIGRATIONS[0].clone(),
        M::up("CREATE TABLE added_in_v2 (x INTEGER);"),
    ];
    let dir = TempDir::new().unwrap();
    let backup = dir.path().join("orquestra.sqlite3.bak-v1");
    {
        let store = open(dir.path());
        create(&store, 1);
    }
    assert!(
        !backup.exists(),
        "a fresh or current database needs no backup"
    );

    let store = Store::open_with(dir.path(), config(2, 10), &v2).expect("migrates");

    let live = store.reader().unwrap();
    let live_version: u32 = live
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert_eq!(live_version, 2);
    assert!(backup.exists());
    let old = Connection::open(&backup).unwrap();
    let old_version: u32 = old
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    let has_new_table: bool = old
        .query_row(
            "SELECT COUNT(*) > 0 FROM sqlite_master WHERE name = 'added_in_v2'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let orchestrations: u32 = old
        .query_row("SELECT COUNT(*) FROM orchestrations", [], |r| r.get(0))
        .unwrap();
    assert_eq!(old_version, 1);
    assert!(!has_new_table, "the backup holds the pre-migration schema");
    assert_eq!(orchestrations, 1, "and its data");
    assert!(!dir.path().join("orquestra.sqlite3.bak-v1.partial").exists());
}

#[test]
fn a_second_open_of_the_same_data_dir_fails_until_the_first_store_is_gone() {
    let dir = TempDir::new().unwrap();
    let first = open(dir.path());

    let error = Store::open(dir.path(), StoreConfig::default()).unwrap_err();
    assert!(
        matches!(&error, OpenError::AlreadyRunning { lock_path } if lock_path.ends_with("orquestra.lock")),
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
