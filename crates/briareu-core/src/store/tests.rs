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
    AGENT_DEFAULTS_KEY, AgentDefaults, ApplyMode, ApplyPatch, ApplyRow, ApplySource, ApplyState,
    CheckPatch, CheckRow, CheckState, FirstCommitRow, InboxPatch, InboxRow, LeaderSetup,
    NoticeKind, NoticePatch, NoticeRow, OrchestrationInsert, OrchestrationMode, OrchestrationPatch,
    OrchestrationPhase, Party, PermissionMode, PlanStatus, PlanVersionPatch, PlanVersionRow,
    QuestionPatch, QuestionRow, QuestionState, SummaryPatch, SummaryRow, SummaryState, TaskPatch,
    TaskRow, WorkerFailure, WorkerInsert, WorkerPatch,
};
use super::writer::apply::{ChangeSet, NewEntry, RowChange};
use super::writer::{Ack, LineOutcome, WriteError, WriteMsg};
use super::{CommittedBatch, MIGRATIONS, OpenError, Store, StoreConfig, read};
use crate::adapter::ConfigSource;
use crate::event::{
    AgentEvent, LoadedConfig, LoadedMcpServer, LoadedPlugin, McpOrigin, McpState, TokenUsage,
};
use crate::id::{
    ApplyId, CheckId, FirstCommitId, InboxId, NoticeId, OrchestrationId, QuestionId, SummaryId,
    TaskId, WorkerId,
};
use crate::log::{
    AppliedFile, AppliedSubtask, ApplyChange, BranchFile, ChangedFile, ChangedFileStatus,
    EntryBody, FileOutcome, GitReach, HeadChange, LastStep, NoticeBody, OrchestratorRecord,
    PlannedFile, RefChange, RefChangeKind, RollbackReason, RollbackReport, RunnerRecord, UndoLeft,
    UndoLeftReason, UndoReport, WorkerHint,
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
        allow_git_remotes: false,
        workers_config: ConfigSource::Isolated,
        leader_config: None,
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
        outcome: LineOutcome::Events(vec![AgentEvent::Message {
            parent_call_id: None,
            text: text.into(),
        }]),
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
    assert_eq!(version, 8);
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
                supported: 8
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
    // migration on top of the real ones to simulate "database at v8, binary at v9".
    let mut v8 = MIGRATIONS.to_vec();
    v8.push(M::up("CREATE TABLE added_in_v8 (x INTEGER);"));
    let dir = TempDir::new().unwrap();
    let backup = dir.path().join("briareu.sqlite3.bak-v8");
    {
        let store = open(dir.path());
        create(&store, 1);
    }
    assert!(
        !backup.exists(),
        "a fresh or current database needs no backup"
    );

    let store = Store::open_with(dir.path(), config(2, 10), &v8).expect("migrates");

    let live = store.reader().unwrap();
    let live_version: u32 = live
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert_eq!(live_version, 9);
    assert!(backup.exists());
    let old = Connection::open(&backup).unwrap();
    let old_version: u32 = old
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    let has_new_table: bool = old
        .query_row(
            "SELECT COUNT(*) > 0 FROM sqlite_master WHERE name = 'added_in_v8'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let orchestrations: u32 = old
        .query_row("SELECT COUNT(*) FROM orchestrations", [], |r| r.get(0))
        .unwrap();
    assert_eq!(old_version, 8);
    assert!(!has_new_table, "the backup holds the pre-migration schema");
    assert_eq!(orchestrations, 1, "and its data");
    assert!(!dir.path().join("briareu.sqlite3.bak-v8.partial").exists());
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
                AgentEvent::Message {
                    parent_call_id: None,
                    text: "a".into(),
                },
                AgentEvent::Message {
                    parent_call_id: None,
                    text: "b".into(),
                },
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
                            event: AgentEvent::Message { text, .. },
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
                AgentEvent::Message {
                    parent_call_id: None,
                    text: "a".into(),
                },
                AgentEvent::Command {
                    parent_call_id: None,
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
            old_path: None,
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
    assert_eq!(version, 8);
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
            status: ChangedFileStatus::Added,
            old_path: None,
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
            event: AgentEvent::Message {
                parent_call_id: None,
                text: "hi".into()
            }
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
        allow_git_remotes: false,
        workers_config: ConfigSource::Isolated,
        leader_config: Some(ConfigSource::Isolated),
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

/// Writes an orchestration row with the columns every schema from v3 on has. The writer's own
/// insert names the columns later migrations add, so a store opened at an older schema needs
/// its rows written by hand.
fn insert_orchestration_by_hand(dir: &Path, insert: &OrchestrationInsert) {
    let setup = insert.leader.as_ref();
    Connection::open(dir.join("briareu.sqlite3"))
        .unwrap()
        .execute(
            "INSERT INTO orchestrations (id, short_id, goal, repo_path, base_commit, base_ref, \
               dirty_at_start, provider, model, concurrency, permission_mode, allowed_commands, \
               created_at, mode, phase, leader_provider, leader_model, orchestration_branch, \
               orchestration_worktree, orchestration_tip) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, \
               ?18, ?19, ?20)",
            rusqlite::params![
                insert.id,
                insert.short_id,
                insert.goal,
                insert.repo_path,
                insert.base_commit,
                insert.base_ref,
                insert.dirty_at_start,
                insert.provider,
                insert.model,
                insert.concurrency,
                insert.permission_mode,
                serde_json::to_string(&insert.allowed_commands).unwrap(),
                insert.created_at,
                if setup.is_some() { "leader" } else { "manual" },
                setup.map(|_| "planning"),
                setup.map(|s| s.leader_provider.clone()),
                setup.and_then(|s| s.leader_model.clone()),
                setup.map(|s| s.orchestration_branch.clone()),
                setup.map(|s| s.orchestration_worktree.clone()),
                setup.map(|s| s.orchestration_tip.clone()),
            ],
        )
        .unwrap();
}

/// `create_leader` for a store at an older schema (v3 to v7), see
/// [`insert_orchestration_by_hand`].
fn create_leader_v3(store: &Store, dir: &Path) -> Leader {
    let orchestration = OrchestrationId::new();
    insert_orchestration_by_hand(dir, &leader_orchestration(orchestration));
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
        vec![RowChange::InsertWorker(worker)],
    )
    .expect("leader orchestration created");
    Leader {
        orchestration,
        leader,
    }
}

/// `create` for a store at an older schema (v3 to v7): the orchestration row by hand, then the
/// tasks and workers through the writer.
fn create_by_hand(store: &Store, dir: &Path, worker_count: usize) -> Created {
    let orchestration = OrchestrationId::new();
    let short_id = orchestration.short();
    let insert = OrchestrationInsert {
        leader: None,
        leader_config: None,
        ..leader_orchestration(orchestration)
    };
    insert_orchestration_by_hand(dir, &insert);
    let mut workers = Vec::new();
    for position in 0..worker_count {
        let task_id = TaskId::new();
        let task = TaskRow::manual(
            task_id,
            &insert,
            u32::try_from(position).unwrap(),
            format!("task {position}"),
            format!("task-{position}"),
            "do it".into(),
        );
        let worker = WorkerInsert {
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
        };
        workers.push(worker.id);
        apply(
            store,
            orchestration,
            vec![stage(worker.id, "queued")],
            vec![RowChange::InsertTask(task), RowChange::InsertWorker(worker)],
        )
        .expect("task and worker created");
    }
    Created {
        orchestration,
        workers,
    }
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
            old_path: None,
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
            old_path: None,
        }]
    );
    let body: crate::orchestrator::SummaryBody = serde_json::from_value(serde_json::json!({
        "subtasks": [], "checks": [], "known_issues": "", "recommendation": "merge",
    }))
    .unwrap();
    assert_eq!(body.verdict, None);
}

// --- apply to my folder: migration 0004, applies, notices -----------------------------------

fn applied_file(path: &str, outcome: FileOutcome) -> AppliedFile {
    AppliedFile {
        path: path.into(),
        old_path: None,
        change: ApplyChange::Modified,
        outcome,
        agent_version: None,
    }
}

fn apply_row(orchestration: OrchestrationId, seq: u32, state: ApplyState) -> ApplyRow {
    ApplyRow {
        id: ApplyId::new(),
        orchestration_id: orchestration,
        seq,
        source: ApplySource::Orchestration,
        worker_id: None,
        folder: "/repo".into(),
        folder_head: Some("a".repeat(40)),
        folder_branch: Some("main".into()),
        from_commit: "a".repeat(40),
        to_commit: Some("c".repeat(40)),
        included_uncommitted: false,
        mode: ApplyMode::Clean,
        state,
        subtasks: vec![AppliedSubtask {
            task_id: TaskId::new(),
            reference: Some("s1".into()),
            title: "Add the parser".into(),
            accept_commit: Some("c".repeat(40)),
        }],
        files: vec![applied_file("src/lib.rs", FileOutcome::Written)],
        rollback: None,
        undo_report: None,
        snapshot_dir: format!("/data/applies/{seq}"),
        snapshot_pruned: false,
        created_at: 2_000,
        applied_at: None,
        undone_at: None,
        last_event_id: 0,
    }
}

fn notice_row(
    orchestration: OrchestrationId,
    worker: WorkerId,
    apply: Option<ApplyId>,
) -> NoticeRow {
    NoticeRow {
        id: NoticeId::new(),
        orchestration_id: orchestration,
        worker_id: worker,
        kind: NoticeKind::ConflictMarkers,
        apply_id: apply,
        body: NoticeBody {
            files: vec!["src/lib.rs".into()],
            ..NoticeBody::default()
        },
        created_at: 2_001,
        dismissed_at: None,
        last_event_id: 0,
    }
}

fn prepared(row: &ApplyRow) -> OrchestratorRecord {
    OrchestratorRecord::ApplyPrepared {
        apply_id: row.id,
        seq: row.seq,
        source: row.source,
        mode: row.mode,
        files: vec![PlannedFile {
            path: "src/lib.rs".into(),
            old_path: None,
            change: ApplyChange::Modified,
            combined: false,
        }],
        conflicts_confirmed_at: None,
    }
}

fn user_version(conn: &Connection) -> u32 {
    conn.pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap()
}

#[test]
fn migrating_a_v3_database_with_real_rows_backs_it_up_and_keeps_every_row() {
    let dir = TempDir::new().unwrap();
    let backup = dir.path().join("briareu.sqlite3.bak-v3");
    let (made, worker, plan, entries_before) = {
        let store = Store::open_with(dir.path(), config(2, 10), &MIGRATIONS[..3]).unwrap();
        let made = create_leader_v3(&store, dir.path());
        let task = leader_task(made.orchestration, "s1", 0);
        let worker = task_worker(made.orchestration, &task, 1);
        let worker_id = worker.id;
        let plan = plan_row(made.orchestration, 1);
        apply(
            &store,
            made.orchestration,
            vec![stage(made.leader, "running")],
            vec![
                RowChange::InsertTask(task),
                RowChange::InsertWorker(worker),
                RowChange::InsertPlanVersion(plan.clone()),
                RowChange::InsertQuestion(question_row(made.orchestration, made.leader, "q1")),
                RowChange::InsertSummary(summary_row(made.orchestration)),
            ],
        )
        .unwrap();
        let entries = all_entries(&store);
        assert_eq!(user_version(&store.reader().unwrap()), 3);
        (made, worker_id, plan, entries)
    };
    assert!(!backup.exists(), "a current database needs no backup");

    let store = open(dir.path());

    // The pre-migration copy is a complete v3 database.
    let old = Connection::open(&backup).unwrap();
    assert_eq!(user_version(&old), 3);
    let old_applies: u32 = old
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE name IN ('applies', 'notices')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let old_workers: u32 = old
        .query_row("SELECT COUNT(*) FROM workers", [], |r| r.get(0))
        .unwrap();
    assert_eq!(old_applies, 0);
    assert_eq!(old_workers, 2);
    assert!(!dir.path().join("briareu.sqlite3.bak-v3.partial").exists());

    // The live one is at v8 with the rows and the log untouched.
    let conn = store.reader().unwrap();
    assert_eq!(user_version(&conn), 8);
    assert_eq!(all_entries(&store), entries_before);
    assert_eq!(
        read::task(&conn, read::tasks(&conn, made.orchestration).unwrap()[0].id)
            .unwrap()
            .unwrap()
            .reference
            .as_deref(),
        Some("s1")
    );
    assert_eq!(
        read::plan_version(&conn, made.orchestration, 1)
            .unwrap()
            .unwrap(),
        read::plan_versions(&conn, made.orchestration).unwrap()[0]
    );
    assert_eq!(plan.version, 1);
    assert!(read::worker(&conn, worker).unwrap().is_some());
    let leftover: (bool, u32, u32) = conn
        .query_row(
            "SELECT allow_git_remotes, (SELECT COUNT(*) FROM applies), \
               (SELECT COUNT(*) FROM notices) FROM orchestrations WHERE id = ?1",
            [made.orchestration],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        leftover,
        (false, 0, 0),
        "no backfill: no applies, remotes off"
    );
    let foreign_key_problems: u32 = conn
        .prepare("PRAGMA foreign_key_check")
        .unwrap()
        .query_map([], |_| Ok(()))
        .unwrap()
        .count()
        .try_into()
        .unwrap();
    assert_eq!(foreign_key_problems, 0);

    // And it takes the new rows.
    let row = apply_row(made.orchestration, 1, ApplyState::Applying);
    apply(
        &store,
        made.orchestration,
        vec![record(made.leader, prepared(&row))],
        vec![RowChange::InsertApply(row.clone())],
    )
    .unwrap();
    assert_eq!(
        read::apply(&conn, row.id).unwrap().unwrap().state,
        ApplyState::Applying
    );
}

#[test]
fn the_new_columns_checks_and_indexes_exist_in_a_fresh_database() {
    let dir = TempDir::new().unwrap();
    let store = open(dir.path());
    let made = create_leader(&store);
    let conn = store.reader().unwrap();
    let names: HashSet<String> = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'index'")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    for index in [
        "applies_by_last_event",
        "one_apply_in_flight",
        "notices_by_last_event",
        "notices_open",
    ] {
        assert!(names.contains(index), "{index}");
    }
    let remotes: bool = conn
        .query_row(
            "SELECT allow_git_remotes FROM orchestrations WHERE id = ?1",
            [made.orchestration],
            |r| r.get(0),
        )
        .unwrap();
    assert!(!remotes, "off by default");
}

#[test]
fn applies_and_notices_are_inserted_and_patched_with_their_entries() {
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
    let mut sub = store.subscribe();
    let row = apply_row(made.orchestration, 1, ApplyState::Applying);
    let apply_id = row.id;

    // Insert in `applying`, with its `apply_prepared` entry in the leader's log.
    let inserted = apply(
        &store,
        made.orchestration,
        vec![record(made.leader, prepared(&row))],
        vec![RowChange::InsertApply(row.clone())],
    )
    .unwrap();

    let conn = store.reader().unwrap();
    let stored = read::apply(&conn, apply_id).unwrap().unwrap();
    assert_eq!(
        stored,
        ApplyRow {
            last_event_id: inserted,
            ..row.clone()
        }
    );
    let entry = all_entries(&store).pop().unwrap();
    assert_eq!(entry.id, inserted);
    assert_eq!(entry.worker_id, made.leader);
    assert_eq!(entry.body.kind(), "apply_prepared");

    // Patch to `applied`: the files get their outcomes, a notice for the markers is inserted.
    let notice = notice_row(made.orchestration, worker_id, Some(apply_id));
    let notice_id = notice.id;
    let files = vec![
        applied_file("src/lib.rs", FileOutcome::ConflictMarkers),
        applied_file("README.md", FileOutcome::KeptYours),
    ];
    let applied = apply(
        &store,
        made.orchestration,
        vec![
            record(
                made.leader,
                OrchestratorRecord::Applied {
                    apply_id,
                    seq: 1,
                    folder_branch: Some("main".into()),
                    to_commit: Some("c".repeat(40)),
                    changed: 2,
                    combined: 0,
                    with_markers: 1,
                    kept_yours: 1,
                    subtask_refs: vec!["s1".into()],
                },
            ),
            record(
                worker_id,
                OrchestratorRecord::LeaderNotified {
                    notice_kind: "conflict_markers".into(),
                    inbox_id: InboxId::new(),
                },
            ),
        ],
        vec![
            RowChange::PatchApply(
                apply_id,
                ApplyPatch {
                    state: Some(ApplyState::Applied),
                    files: Some(files.clone()),
                    applied_at: Some(2_500),
                    ..ApplyPatch::default()
                },
            ),
            RowChange::InsertNotice(notice.clone()),
        ],
    )
    .unwrap();
    let stored = read::apply(&conn, apply_id).unwrap().unwrap();
    assert_eq!(stored.state, ApplyState::Applied);
    assert_eq!(stored.files, files);
    assert_eq!(stored.applied_at, Some(2_500));
    assert_eq!(stored.last_event_id, applied);
    assert_eq!(stored.subtasks, row.subtasks, "untouched columns stay");
    let stored_notice = read::notice(&conn, notice_id).unwrap().unwrap();
    assert_eq!(
        stored_notice,
        NoticeRow {
            last_event_id: applied,
            ..notice
        }
    );
    assert_eq!(
        read::open_notices(&conn, made.orchestration).unwrap().len(),
        1
    );

    // Undo: `undoing`, then `undone` with the report, and the notice is dismissed.
    apply(
        &store,
        made.orchestration,
        vec![record(
            made.leader,
            OrchestratorRecord::UndoStarted { apply_id },
        )],
        vec![RowChange::PatchApply(
            apply_id,
            ApplyPatch {
                state: Some(ApplyState::Undoing),
                ..ApplyPatch::default()
            },
        )],
    )
    .unwrap();
    let report = UndoReport {
        restored: vec!["README.md".into()],
        left: vec![UndoLeft {
            path: "src/lib.rs".into(),
            reason: UndoLeftReason::ChangedAfter,
        }],
    };
    let undone = apply(
        &store,
        made.orchestration,
        vec![
            record(
                made.leader,
                OrchestratorRecord::Undone {
                    apply_id,
                    restored: report.restored.clone(),
                    left: report.left.clone(),
                },
            ),
            record(worker_id, OrchestratorRecord::NoticeDismissed { notice_id }),
        ],
        vec![
            RowChange::PatchApply(
                apply_id,
                ApplyPatch {
                    state: Some(ApplyState::Undone),
                    undo_report: Some(report.clone()),
                    snapshot_pruned: Some(true),
                    undone_at: Some(3_000),
                    ..ApplyPatch::default()
                },
            ),
            RowChange::PatchNotice(
                notice_id,
                NoticePatch {
                    dismissed_at: Some(3_000),
                },
            ),
        ],
    )
    .unwrap();
    let stored = read::apply(&conn, apply_id).unwrap().unwrap();
    assert_eq!(stored.state, ApplyState::Undone);
    assert_eq!(stored.undo_report, Some(report));
    assert!(stored.snapshot_pruned);
    assert_eq!(stored.undone_at, Some(3_000));
    assert_eq!(stored.last_event_id, undone);
    assert_eq!(stored.files, files, "the files an earlier patch set stay");
    let stored_notice = read::notice(&conn, notice_id).unwrap().unwrap();
    assert_eq!(stored_notice.dismissed_at, Some(3_000));
    assert_eq!(stored_notice.last_event_id, undone);
    assert!(
        read::open_notices(&conn, made.orchestration)
            .unwrap()
            .is_empty()
    );
    assert_eq!(read::notices(&conn, made.orchestration).unwrap().len(), 1);

    // The subscribers got every changed row with its batch.
    let published: Vec<_> = drain(&mut sub);
    let applies: Vec<_> = published.iter().flat_map(|b| b.applies.iter()).collect();
    let notices: Vec<_> = published.iter().flat_map(|b| b.notices.iter()).collect();
    assert_eq!(applies.len(), 4, "insert, applied, undoing, undone");
    assert_eq!(notices.len(), 2, "insert, dismiss");
    assert_eq!(applies.last().unwrap().state, ApplyState::Undone);
    assert_eq!(notices.last().unwrap().dismissed_at, Some(3_000));
    assert!(published.iter().all(|b| !b.is_empty()));
}

#[test]
fn rows_changed_after_a_cursor_are_found_and_move_the_orchestration_summary() {
    let dir = TempDir::new().unwrap();
    let store = open(dir.path());
    let made = create_leader(&store);
    let other = create_leader(&store);
    let first = apply_row(made.orchestration, 1, ApplyState::Applying);
    let cursor = apply(
        &store,
        made.orchestration,
        vec![record(made.leader, prepared(&first))],
        vec![RowChange::InsertApply(first.clone())],
    )
    .unwrap();
    let conn = store.reader().unwrap();

    let changed = read::applies_changed_after(&conn, cursor - 1).unwrap();
    assert_eq!(changed.iter().map(|a| a.id).collect::<Vec<_>>(), [first.id]);
    assert!(
        read::applies_changed_after(&conn, cursor)
            .unwrap()
            .is_empty()
    );
    let summaries: Vec<_> = read::orchestrations_changed_after(&conn, cursor - 1)
        .unwrap()
        .into_iter()
        .map(|o| o.id)
        .collect();
    assert_eq!(
        summaries,
        [made.orchestration],
        "an apply moves its orchestration only"
    );

    let notice = notice_row(made.orchestration, made.leader, Some(first.id));
    let cursor = apply(
        &store,
        made.orchestration,
        vec![stage(made.leader, "running")],
        vec![RowChange::InsertNotice(notice.clone())],
    )
    .unwrap();
    assert_eq!(
        read::notices_changed_after(&conn, cursor - 1).unwrap()[0].id,
        notice.id
    );
    assert!(
        read::orchestrations_changed_after(&conn, cursor - 1)
            .unwrap()
            .iter()
            .any(|o| o.id == made.orchestration)
    );
    assert!(
        read::orchestrations_changed_after(&conn, cursor)
            .unwrap()
            .iter()
            .all(|o| o.id != other.orchestration)
    );
}

#[test]
fn one_apply_is_in_flight_per_orchestration() {
    let dir = TempDir::new().unwrap();
    let store = open(dir.path());
    let made = create_leader(&store);
    let other = create_leader(&store);
    let conn = store.reader().unwrap();
    let insert = |orchestration: OrchestrationId, leader: WorkerId, seq: u32, state: ApplyState| {
        let row = apply_row(orchestration, seq, state);
        let result = apply(
            &store,
            orchestration,
            vec![record(leader, prepared(&row))],
            vec![RowChange::InsertApply(row.clone())],
        );
        (row, result)
    };
    let patch = |orchestration: OrchestrationId, leader: WorkerId, id: ApplyId, state| {
        apply(
            &store,
            orchestration,
            vec![stage(leader, "running")],
            vec![RowChange::PatchApply(
                id,
                ApplyPatch {
                    state: Some(state),
                    ..ApplyPatch::default()
                },
            )],
        )
    };

    let (first, result) = insert(made.orchestration, made.leader, 1, ApplyState::Applying);
    result.unwrap();
    let entries = all_entries(&store).len();

    // A second one is refused whole: no row, no entry, and the first is untouched.
    let (second, result) = insert(made.orchestration, made.leader, 2, ApplyState::Applying);
    assert!(matches!(result, Err(WriteError::Database(_))), "{result:?}");
    assert!(read::apply(&conn, second.id).unwrap().is_none());
    assert_eq!(all_entries(&store).len(), entries);
    // An `applied` row is not in flight, but the one that is still blocks a new `undoing`.
    let (_, result) = insert(made.orchestration, made.leader, 3, ApplyState::Undoing);
    assert!(result.is_err());
    assert_eq!(
        read::apply_in_flight(&conn, made.orchestration)
            .unwrap()
            .unwrap()
            .id,
        first.id
    );

    // Another orchestration is not affected.
    let (_, result) = insert(other.orchestration, other.leader, 1, ApplyState::Applying);
    result.unwrap();

    // Once the first is settled the next one goes in, and so does one that undoes.
    patch(
        made.orchestration,
        made.leader,
        first.id,
        ApplyState::Applied,
    )
    .unwrap();
    assert!(
        read::apply_in_flight(&conn, made.orchestration)
            .unwrap()
            .is_none()
    );
    let (second, result) = insert(made.orchestration, made.leader, 2, ApplyState::Applying);
    result.unwrap();
    patch(
        made.orchestration,
        made.leader,
        second.id,
        ApplyState::RolledBack,
    )
    .unwrap();
    let (third, result) = insert(made.orchestration, made.leader, 3, ApplyState::Applying);
    result.unwrap();
    patch(
        made.orchestration,
        made.leader,
        third.id,
        ApplyState::Applied,
    )
    .unwrap();
    patch(
        made.orchestration,
        made.leader,
        third.id,
        ApplyState::Undoing,
    )
    .unwrap();
    let (_, result) = insert(made.orchestration, made.leader, 4, ApplyState::Applying);
    assert!(result.is_err(), "an undo in progress blocks an apply");

    // The seq is unique per orchestration.
    patch(
        made.orchestration,
        made.leader,
        third.id,
        ApplyState::Undone,
    )
    .unwrap();
    let (_, result) = insert(made.orchestration, made.leader, 3, ApplyState::Applying);
    assert!(result.is_err());

    let all = read::applies(&conn, made.orchestration).unwrap();
    assert_eq!(all.iter().map(|a| a.seq).collect::<Vec<_>>(), [1, 2, 3]);
    assert_eq!(
        read::latest_apply_in_state(&conn, made.orchestration, ApplyState::Applied)
            .unwrap()
            .unwrap()
            .id,
        first.id
    );
    assert_eq!(
        read::applies_in_flight(&conn).unwrap().len(),
        1,
        "the other orchestration's"
    );
}

#[test]
fn apply_and_notice_changes_cannot_cross_orchestrations_or_name_missing_rows() {
    let dir = TempDir::new().unwrap();
    let store = open(dir.path());
    let made = create_leader(&store);
    let other = create_leader(&store);
    let row = apply_row(made.orchestration, 1, ApplyState::Applying);
    apply(
        &store,
        made.orchestration,
        vec![record(made.leader, prepared(&row))],
        vec![RowChange::InsertApply(row.clone())],
    )
    .unwrap();
    let entries = all_entries(&store).len();
    let refused = |orchestration: OrchestrationId, leader: WorkerId, change: RowChange| {
        let result = apply(
            &store,
            orchestration,
            vec![stage(leader, "running")],
            vec![change],
        );
        assert!(result.is_err(), "{result:?}");
        assert_eq!(all_entries(&store).len(), entries, "the entry went with it");
    };

    // A row of another orchestration.
    refused(
        other.orchestration,
        other.leader,
        RowChange::InsertApply(apply_row(made.orchestration, 2, ApplyState::Applying)),
    );
    refused(
        other.orchestration,
        other.leader,
        RowChange::PatchApply(row.id, ApplyPatch::default()),
    );
    // A worker of another orchestration, as the applied worker and as the notice's worker.
    refused(
        made.orchestration,
        made.leader,
        RowChange::InsertApply(ApplyRow {
            source: ApplySource::Worker,
            worker_id: Some(other.leader),
            ..apply_row(made.orchestration, 2, ApplyState::Applying)
        }),
    );
    let foreign = notice_row(made.orchestration, other.leader, None);
    refused(
        made.orchestration,
        made.leader,
        RowChange::InsertNotice(foreign),
    );
    // Rows that do not exist.
    refused(
        made.orchestration,
        made.leader,
        RowChange::PatchApply(ApplyId::new(), ApplyPatch::default()),
    );
    refused(
        made.orchestration,
        made.leader,
        RowChange::PatchNotice(NoticeId::new(), NoticePatch::default()),
    );
    // A notice of a missing worker or apply fails the foreign keys.
    refused(
        made.orchestration,
        made.leader,
        RowChange::InsertNotice(notice_row(
            made.orchestration,
            made.leader,
            Some(ApplyId::new()),
        )),
    );
    let conn = store.reader().unwrap();
    assert!(read::apply(&conn, row.id).unwrap().is_some());
    assert!(read::notices(&conn, made.orchestration).unwrap().is_empty());
}

#[test]
fn a_manual_apply_names_its_worker_and_writes_to_that_workers_log() {
    let dir = TempDir::new().unwrap();
    let store = open(dir.path());
    let made = create(&store, 1);
    let worker = made.workers[0];
    let row = ApplyRow {
        source: ApplySource::Worker,
        worker_id: Some(worker),
        to_commit: None,
        included_uncommitted: true,
        mode: ApplyMode::ConflictMarkers,
        ..apply_row(made.orchestration, 1, ApplyState::Applying)
    };

    apply(
        &store,
        made.orchestration,
        vec![record(worker, prepared(&row))],
        vec![RowChange::InsertApply(row.clone())],
    )
    .unwrap();

    let conn = store.reader().unwrap();
    let stored = read::apply(&conn, row.id).unwrap().unwrap();
    assert_eq!(stored.worker_id, Some(worker));
    assert_eq!(stored.to_commit, None);
    assert!(stored.included_uncommitted);
    assert_eq!(stored.mode, ApplyMode::ConflictMarkers);
    assert_eq!(all_entries(&store).pop().unwrap().worker_id, worker);
}

#[test]
fn a_rolled_back_apply_keeps_its_report() {
    let dir = TempDir::new().unwrap();
    let store = open(dir.path());
    let made = create_leader(&store);
    let row = apply_row(made.orchestration, 1, ApplyState::Applying);
    let report = RollbackReport {
        reason: RollbackReason::FolderChanged,
        message: "src/lib.rs changed while applying".into(),
        left: vec![],
    };
    apply(
        &store,
        made.orchestration,
        vec![record(made.leader, prepared(&row))],
        vec![RowChange::InsertApply(row.clone())],
    )
    .unwrap();

    apply(
        &store,
        made.orchestration,
        vec![record(
            made.leader,
            OrchestratorRecord::ApplyRolledBack {
                apply_id: row.id,
                reason: report.reason,
                message: report.message.clone(),
                left: report.left.clone(),
            },
        )],
        vec![RowChange::PatchApply(
            row.id,
            ApplyPatch {
                state: Some(ApplyState::RolledBack),
                rollback: Some(report.clone()),
                ..ApplyPatch::default()
            },
        )],
    )
    .unwrap();

    let conn = store.reader().unwrap();
    let stored = read::apply(&conn, row.id).unwrap().unwrap();
    assert_eq!(stored.state, ApplyState::RolledBack);
    assert_eq!(stored.rollback, Some(report));
    assert_eq!(stored.applied_at, None);
}

#[test]
fn the_apply_records_have_the_json_of_the_spec_and_round_trip_through_the_log() {
    use serde_json::json;

    let apply_id = ApplyId::new();
    let notice_id = NoticeId::new();
    let reach = GitReach::Remote { op: "push".into() };
    let cases = [
        (
            OrchestratorRecord::ApplyPrepared {
                apply_id,
                seq: 2,
                source: ApplySource::Worker,
                mode: ApplyMode::ConflictMarkers,
                files: vec![PlannedFile {
                    path: "b.rs".into(),
                    old_path: Some("a.rs".into()),
                    change: ApplyChange::Renamed,
                    combined: true,
                }],
                conflicts_confirmed_at: None,
            },
            "apply_prepared",
            json!({
                "kind": "apply_prepared", "apply_id": apply_id, "seq": 2, "source": "worker",
                "mode": "conflict_markers",
                "files": [{ "path": "b.rs", "old_path": "a.rs", "change": "renamed", "combined": true }],
            }),
        ),
        (
            OrchestratorRecord::Applied {
                apply_id,
                seq: 1,
                folder_branch: None,
                to_commit: Some("c".repeat(40)),
                changed: 4,
                combined: 1,
                with_markers: 1,
                kept_yours: 2,
                subtask_refs: vec!["s1".into(), "s2".into()],
            },
            "applied",
            json!({
                "kind": "applied", "apply_id": apply_id, "seq": 1, "folder_branch": null,
                "to_commit": "c".repeat(40), "changed": 4, "combined": 1, "with_markers": 1,
                "kept_yours": 2, "subtask_refs": ["s1", "s2"],
            }),
        ),
        (
            OrchestratorRecord::ApplyRolledBack {
                apply_id,
                reason: RollbackReason::Interrupted,
                message: "the app closed".into(),
                left: vec!["a.rs".into()],
            },
            "apply_rolled_back",
            json!({
                "kind": "apply_rolled_back", "apply_id": apply_id, "reason": "interrupted",
                "message": "the app closed", "left": ["a.rs"],
            }),
        ),
        (
            OrchestratorRecord::UndoStarted { apply_id },
            "undo_started",
            json!({ "kind": "undo_started", "apply_id": apply_id }),
        ),
        (
            OrchestratorRecord::Undone {
                apply_id,
                restored: vec!["a.rs".into()],
                left: vec![UndoLeft {
                    path: "b.rs".into(),
                    reason: UndoLeftReason::Staged,
                }],
            },
            "undone",
            json!({
                "kind": "undone", "apply_id": apply_id, "restored": ["a.rs"],
                "left": [{ "path": "b.rs", "reason": "staged" }],
            }),
        ),
        (
            OrchestratorRecord::NoticeDismissed { notice_id },
            "notice_dismissed",
            json!({ "kind": "notice_dismissed", "notice_id": notice_id }),
        ),
        (
            OrchestratorRecord::GitCommandRefused {
                tool_use_id: "toolu_1".into(),
                command: "git push origin main".into(),
                reach: reach.clone(),
                reason: "it reaches a remote".into(),
                rewritten: false,
            },
            "git_command_refused",
            json!({
                "kind": "git_command_refused", "tool_use_id": "toolu_1",
                "command": "git push origin main", "reach": { "kind": "remote", "op": "push" },
                "reason": "it reaches a remote",
            }),
        ),
        (
            OrchestratorRecord::GitRemoteCommand {
                tool_use_id: "toolu_2".into(),
                command: "git -C ../x status".into(),
                reach: GitReach::OtherRepository {
                    path: "../x".into(),
                },
                summary: "ran".into(),
            },
            "git_remote_command",
            json!({
                "kind": "git_remote_command", "tool_use_id": "toolu_2",
                "command": "git -C ../x status",
                "reach": { "kind": "other_repository", "path": "../x" }, "summary": "ran",
            }),
        ),
        (
            OrchestratorRecord::RepositoryChanged {
                refs: vec![RefChange {
                    name: "refs/heads/brandnew".into(),
                    change: RefChangeKind::Created,
                    from: None,
                    to: Some("d".repeat(40)),
                }],
                head: Some(HeadChange {
                    from: "refs/heads/main".into(),
                    to: "refs/heads/other".into(),
                }),
            },
            "repository_changed",
            json!({
                "kind": "repository_changed",
                "refs": [{ "name": "refs/heads/brandnew", "change": "created", "from": null,
                           "to": "d".repeat(40) }],
                "head": { "from": "refs/heads/main", "to": "refs/heads/other" },
            }),
        ),
        (
            OrchestratorRecord::RepositoryUnchecked {
                reason: "git timed out".into(),
            },
            "repository_unchecked",
            json!({ "kind": "repository_unchecked", "reason": "git timed out" }),
        ),
        (
            OrchestratorRecord::GuardBypassed {
                tool_use_id: "toolu_3".into(),
                tool: "Bash".into(),
            },
            "guard_bypassed",
            json!({ "kind": "guard_bypassed", "tool_use_id": "toolu_3", "tool": "Bash" }),
        ),
    ];

    let dir = TempDir::new().unwrap();
    let store = open(dir.path());
    let made = create_leader(&store);
    apply(
        &store,
        made.orchestration,
        cases
            .iter()
            .map(|(r, _, _)| record(made.leader, r.clone()))
            .collect(),
        Vec::new(),
    )
    .unwrap();
    let stored: Vec<_> = all_entries(&store)
        .into_iter()
        .filter(|e| matches!(e.body, EntryBody::Orchestrator { .. }))
        .skip(1) // the stage_changed of creation
        .collect();
    assert_eq!(stored.len(), cases.len());
    for ((sent, kind, wire), entry) in cases.iter().zip(&stored) {
        assert_eq!(&serde_json::to_value(sent).unwrap(), wire, "{kind}");
        assert_eq!(sent.kind(), *kind);
        assert_eq!(entry.body.kind(), *kind, "the kind column");
        assert_eq!(
            entry.body,
            EntryBody::Orchestrator {
                record: sent.clone()
            },
            "{kind} round-trips"
        );
    }
    // The other two reach kinds.
    assert_eq!(
        serde_json::to_value(GitReach::OtherBranch { name: "dev".into() }).unwrap(),
        json!({ "kind": "other_branch", "name": "dev" })
    );
    assert_eq!(
        serde_json::to_value(GitReach::SharedState { op: "stash".into() }).unwrap(),
        json!({ "kind": "shared_state", "op": "stash" })
    );
}

#[test]
fn the_json_columns_of_applies_and_notices_have_the_documented_shape() {
    let dir = TempDir::new().unwrap();
    let store = open(dir.path());
    let made = create_leader(&store);
    let mut row = apply_row(made.orchestration, 1, ApplyState::Applying);
    row.files = vec![AppliedFile {
        path: "b.rs".into(),
        old_path: Some("a.rs".into()),
        change: ApplyChange::Renamed,
        outcome: FileOutcome::KeptYours,
        agent_version: Some(format!("{}:b.rs", "c".repeat(40))),
    }];
    let notice = NoticeRow {
        kind: NoticeKind::GitRemoteCommand,
        body: NoticeBody {
            files: vec![],
            command: Some("git fetch".into()),
            reach: Some(GitReach::Remote { op: "fetch".into() }),
            ..NoticeBody::default()
        },
        ..notice_row(made.orchestration, made.leader, None)
    };
    apply(
        &store,
        made.orchestration,
        vec![record(made.leader, prepared(&row))],
        vec![
            RowChange::InsertApply(row.clone()),
            RowChange::InsertNotice(notice.clone()),
        ],
    )
    .unwrap();

    let conn = store.reader().unwrap();
    let (subtasks, files, rollback, body): (String, String, Option<String>, String) = conn
        .query_row(
            "SELECT a.subtasks, a.files, a.rollback, n.body FROM applies a, notices n",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap();
    let subtasks: serde_json::Value = serde_json::from_str(&subtasks).unwrap();
    assert_eq!(subtasks[0]["ref"], "s1");
    assert_eq!(subtasks[0]["title"], "Add the parser");
    let files: serde_json::Value = serde_json::from_str(&files).unwrap();
    assert_eq!(
        files,
        serde_json::json!([{
            "path": "b.rs", "old_path": "a.rs", "change": "renamed", "outcome": "kept_yours",
            "agent_version": format!("{}:b.rs", "c".repeat(40)),
        }])
    );
    assert_eq!(rollback, None);
    let body: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(
        body,
        serde_json::json!({
            "files": [], "command": "git fetch", "reach": { "kind": "remote", "op": "fetch" },
            "refs": [], "head": null, "message": null,
        })
    );
    // An old notice body without every field still reads.
    let sparse: NoticeBody = serde_json::from_str(r#"{ "files": ["a"] }"#).unwrap();
    assert_eq!(sparse.command, None);
    assert_eq!(
        read::notice(&conn, notice.id).unwrap().unwrap().body,
        notice.body
    );
}

#[test]
fn the_check_constraints_of_the_new_tables_reject_unknown_values() {
    let mut conn = Connection::open_in_memory().unwrap();
    Migrations::from_slice(MIGRATIONS)
        .to_latest(&mut conn)
        .unwrap();
    conn.pragma_update(None, "foreign_keys", "ON").unwrap();
    let orchestration = OrchestrationId::new();
    let worker = WorkerId::new();
    conn.execute(
        "INSERT INTO orchestrations (id, short_id, goal, repo_path, base_commit, dirty_at_start, \
           provider, concurrency, permission_mode, allowed_commands, created_at) \
         VALUES (?1, ?2, 'g', '/repo', 'b', 0, 'claude_code', 1, 'accept_edits', '[]', 1)",
        params![orchestration, orchestration.short()],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO workers (id, orchestration_id, provider, state, branch, worktree_path, \
           created_at, role, attempt) VALUES (?1, ?2, 'claude_code', 'queued', 'b', '/w', 1, \
           'leader', 1)",
        params![worker, orchestration],
    )
    .unwrap();
    let insert_apply = |seq: u32, source: &str, mode: &str, state: &str| {
        conn.execute(
            "INSERT INTO applies (id, orchestration_id, seq, source, folder, from_commit, mode, \
               state, subtasks, files, snapshot_dir, created_at) \
             VALUES (?1, ?2, ?3, ?4, '/repo', 'a', ?5, ?6, '[]', '[]', '/s', 1)",
            params![ApplyId::new(), orchestration, seq, source, mode, state],
        )
        .is_ok()
    };
    let insert_notice = |kind: &str| {
        conn.execute(
            "INSERT INTO notices (id, orchestration_id, worker_id, kind, body, created_at) \
             VALUES (?1, ?2, ?3, ?4, '{}', 1)",
            params![NoticeId::new(), orchestration, worker, kind],
        )
        .is_ok()
    };

    assert!(!insert_apply(1, "folder", "clean", "applied"));
    assert!(!insert_apply(1, "worker", "dirty", "applied"));
    assert!(!insert_apply(1, "worker", "clean", "merged"));
    assert!(insert_apply(1, "worker", "conflict_markers", "applied"));
    assert!(!insert_notice("other"));
    assert!(insert_notice("git_remote_command"));
    assert!(insert_notice("repository_changed"));
    assert!(insert_notice("repository_unchecked"));
    assert!(
        conn.execute(
            "UPDATE orchestrations SET allow_git_remotes = 2 WHERE id = ?1",
            [orchestration]
        )
        .is_err()
    );
}

// --- repository check: migration 0005, notice kinds, notices_of_kind --------------------------

#[test]
fn migrating_a_v4_database_rebuilds_notices_keeps_rows_and_accepts_the_new_kinds() {
    let dir = TempDir::new().unwrap();
    let backup = dir.path().join("briareu.sqlite3.bak-v4");
    let (made, kept) = {
        let store = Store::open_with(dir.path(), config(2, 10), &MIGRATIONS[..4]).unwrap();
        let made = create_leader_v3(&store, dir.path());
        let notice = NoticeRow {
            kind: NoticeKind::GitRemoteCommand,
            body: NoticeBody {
                command: Some("git fetch".into()),
                reach: Some(GitReach::Remote { op: "fetch".into() }),
                ..NoticeBody::default()
            },
            ..notice_row(made.orchestration, made.leader, None)
        };
        apply(
            &store,
            made.orchestration,
            vec![record(
                made.leader,
                OrchestratorRecord::NoticeDismissed {
                    notice_id: notice.id,
                },
            )],
            vec![RowChange::InsertNotice(notice.clone())],
        )
        .unwrap();
        assert_eq!(user_version(&store.reader().unwrap()), 4);
        (made, notice)
    };
    assert!(!backup.exists());

    let store = open(dir.path());

    let old = Connection::open(&backup).unwrap();
    assert_eq!(user_version(&old), 4);
    let conn = store.reader().unwrap();
    assert_eq!(user_version(&conn), 8);
    let after = read::notice(&conn, kept.id).unwrap().unwrap();
    assert_eq!(after.body, kept.body);
    assert_eq!(after.kind, NoticeKind::GitRemoteCommand);
    assert!(after.last_event_id > 0, "the cursor column survived");
    let problems = conn
        .prepare("PRAGMA foreign_key_check")
        .unwrap()
        .query_map([], |_| Ok(()))
        .unwrap()
        .count();
    assert_eq!(problems, 0);
    let indexes: HashSet<String> = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'index' AND tbl_name = 'notices'")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert!(indexes.contains("notices_by_last_event") && indexes.contains("notices_open"));

    // The new kinds are accepted, an unknown one still is not.
    let change = NoticeRow {
        kind: NoticeKind::RepositoryChanged,
        body: NoticeBody {
            refs: vec![RefChange {
                name: "refs/heads/x".into(),
                change: RefChangeKind::Moved,
                from: Some("a".repeat(40)),
                to: Some("b".repeat(40)),
            }],
            head: Some(HeadChange {
                from: "refs/heads/main".into(),
                to: "refs/heads/x".into(),
            }),
            ..NoticeBody::default()
        },
        ..notice_row(made.orchestration, made.leader, None)
    };
    let unchecked = NoticeRow {
        kind: NoticeKind::RepositoryUnchecked,
        body: NoticeBody {
            message: Some("git timed out".into()),
            ..NoticeBody::default()
        },
        ..notice_row(made.orchestration, made.leader, None)
    };
    apply(
        &store,
        made.orchestration,
        vec![record(
            made.leader,
            OrchestratorRecord::RepositoryUnchecked { reason: "x".into() },
        )],
        vec![
            RowChange::InsertNotice(change.clone()),
            RowChange::InsertNotice(unchecked.clone()),
        ],
    )
    .unwrap();
    assert_eq!(
        read::notice(&conn, change.id).unwrap().unwrap().body,
        change.body
    );
    assert_eq!(
        read::notice(&conn, unchecked.id)
            .unwrap()
            .unwrap()
            .body
            .message,
        Some("git timed out".into())
    );
}

#[test]
fn notice_bodies_read_with_and_without_the_repository_fields() {
    let old: NoticeBody = serde_json::from_str(r#"{ "files": ["a"], "command": null }"#).unwrap();
    assert!(old.refs.is_empty() && old.head.is_none() && old.message.is_none());
    let new = NoticeBody {
        refs: vec![RefChange {
            name: "refs/heads/n".into(),
            change: RefChangeKind::Broken,
            from: None,
            to: None,
        }],
        head: None,
        message: Some("m".into()),
        ..NoticeBody::default()
    };
    assert_eq!(
        serde_json::from_str::<NoticeBody>(&serde_json::to_string(&new).unwrap()).unwrap(),
        new
    );
}

#[test]
fn notices_of_kind_lists_dismissed_ones_too_and_only_that_orchestration() {
    let dir = TempDir::new().unwrap();
    let store = open(dir.path());
    let made = create_leader(&store);
    let other = create_leader(&store);
    let mk = |m: &Leader, kind: NoticeKind, dismissed: Option<u64>| NoticeRow {
        kind,
        dismissed_at: dismissed,
        ..notice_row(m.orchestration, m.leader, None)
    };
    let rows = [
        mk(&made, NoticeKind::RepositoryChanged, Some(5)),
        mk(&made, NoticeKind::RepositoryChanged, None),
        mk(&made, NoticeKind::RepositoryUnchecked, None),
        mk(&other, NoticeKind::RepositoryChanged, None),
    ];
    for row in &rows {
        apply(
            &store,
            row.orchestration_id,
            vec![record(
                row.worker_id,
                OrchestratorRecord::RepositoryUnchecked { reason: "x".into() },
            )],
            vec![RowChange::InsertNotice(row.clone())],
        )
        .unwrap();
    }
    let conn = store.reader().unwrap();
    let found =
        read::notices_of_kind(&conn, made.orchestration, NoticeKind::RepositoryChanged).unwrap();
    assert_eq!(found.len(), 2);
    assert!(found.iter().any(|n| n.dismissed_at.is_some()));
    assert!(
        found
            .iter()
            .all(|n| n.orchestration_id == made.orchestration)
    );
}

// --- code diffs: migration 0006, the result columns on WorkerRow and WorkerPatch ---------------

#[test]
fn migrating_a_v5_database_adds_the_result_columns_with_defaults_and_backs_it_up() {
    let dir = TempDir::new().unwrap();
    let backup = dir.path().join("briareu.sqlite3.bak-v5");
    let (made, entries_before) = {
        let store = Store::open_with(dir.path(), config(2, 10), &MIGRATIONS[..5]).unwrap();
        let made = create_by_hand(&store, dir.path(), 2);
        assert_eq!(user_version(&store.reader().unwrap()), 5);
        (made, all_entries(&store))
    };
    assert!(!backup.exists(), "a current database needs no backup");

    let store = open(dir.path());

    // The pre-migration copy is a complete v5 database without the columns.
    let old = Connection::open(&backup).unwrap();
    assert_eq!(user_version(&old), 5);
    let old_has_columns: u32 = old
        .query_row(
            "SELECT COUNT(*) FROM pragma_table_info('workers') \
             WHERE name IN ('result_commit', 'result_uncommitted')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let old_workers: u32 = old
        .query_row("SELECT COUNT(*) FROM workers", [], |r| r.get(0))
        .unwrap();
    assert_eq!((old_has_columns, old_workers), (0, 2));
    assert!(!dir.path().join("briareu.sqlite3.bak-v5.partial").exists());

    // The live one is at v8: rows and log untouched, both columns at their defaults.
    let conn = store.reader().unwrap();
    assert_eq!(user_version(&conn), 8);
    assert_eq!(all_entries(&store), entries_before);
    for id in &made.workers {
        let row = read::worker(&conn, *id).unwrap().unwrap();
        assert_eq!(row.result_commit, None);
        assert!(!row.result_uncommitted);
    }
    // The flag is a boolean column: anything else is refused.
    let refused = conn.execute("UPDATE workers SET result_uncommitted = 2", []);
    assert!(refused.is_err());
}

#[test]
fn a_patch_with_the_result_fields_replaces_them_and_an_empty_one_leaves_them() {
    let dir = TempDir::new().unwrap();
    let store = open(dir.path());
    let made = create(&store, 1);
    let worker = made.workers[0];
    let commit = "c".repeat(40);
    let note = |worker| NewEntry {
        worker_id: worker,
        body: EntryBody::Runner {
            record: RunnerRecord::Stderr { text: "n".into() },
        },
    };

    apply(
        &store,
        made.orchestration,
        vec![note(worker)],
        vec![RowChange::PatchWorker(
            worker,
            WorkerPatch {
                result_commit: Some(commit.clone()),
                result_uncommitted: Some(true),
                ..WorkerPatch::default()
            },
        )],
    )
    .unwrap();
    let conn = store.reader().unwrap();
    let row = read::worker(&conn, worker).unwrap().unwrap();
    assert_eq!(row.result_commit.as_deref(), Some(commit.as_str()));
    assert!(row.result_uncommitted);

    // `None` leaves both as they are; an explicit false clears the flag.
    apply(
        &store,
        made.orchestration,
        vec![note(worker)],
        vec![RowChange::PatchWorker(
            worker,
            WorkerPatch {
                model: Some("m".into()),
                ..WorkerPatch::default()
            },
        )],
    )
    .unwrap();
    let row = read::worker(&conn, worker).unwrap().unwrap();
    assert_eq!(row.result_commit.as_deref(), Some(commit.as_str()));
    assert!(row.result_uncommitted);
    apply(
        &store,
        made.orchestration,
        vec![note(worker)],
        vec![RowChange::PatchWorker(
            worker,
            WorkerPatch {
                result_uncommitted: Some(false),
                ..WorkerPatch::default()
            },
        )],
    )
    .unwrap();
    let row = read::worker(&conn, worker).unwrap().unwrap();
    assert_eq!(row.result_commit.as_deref(), Some(commit.as_str()));
    assert!(!row.result_uncommitted);
}

#[test]
fn changed_files_records_read_with_and_without_the_result_fields() {
    let old: RunnerRecord =
        serde_json::from_str(r#"{ "kind": "changed_files", "files": [] }"#).unwrap();
    assert_eq!(
        old,
        RunnerRecord::ChangedFiles {
            files: vec![],
            result_commit: None,
            uncommitted: false
        }
    );
    let old_error: RunnerRecord =
        serde_json::from_str(r#"{ "kind": "changed_files_error", "message": "m" }"#).unwrap();
    assert_eq!(
        old_error,
        RunnerRecord::ChangedFilesError {
            message: "m".into(),
            result_commit: None,
            uncommitted: false
        }
    );
    let new = RunnerRecord::ChangedFiles {
        files: vec![],
        result_commit: Some("d".repeat(40)),
        uncommitted: true,
    };
    let round: RunnerRecord = serde_json::from_value(serde_json::to_value(&new).unwrap()).unwrap();
    assert_eq!(round, new);
}

#[test]
fn rename_records_round_trip_and_old_rows_read_without_old_path() {
    let renamed = RunnerRecord::ChangedFiles {
        files: vec![ChangedFile {
            path: "b.rs".into(),
            status: ChangedFileStatus::Renamed,
            old_path: Some("a.rs".into()),
        }],
        result_commit: None,
        uncommitted: false,
    };
    let value = serde_json::to_value(&renamed).unwrap();
    assert_eq!(value["files"][0]["old_path"], "a.rs");
    assert_eq!(
        serde_json::from_value::<RunnerRecord>(value).unwrap(),
        renamed
    );

    // A list stored before rename detection has no `old_path` and never says `renamed`.
    let old: RunnerRecord = serde_json::from_str(
        r#"{ "kind": "changed_files", "files": [
            { "path": "a.rs", "status": "deleted" },
            { "path": "b.rs", "status": "added" } ] }"#,
    )
    .unwrap();
    let RunnerRecord::ChangedFiles { files, .. } = old else {
        panic!("a changed_files record")
    };
    assert!(files.iter().all(|f| f.old_path.is_none()));
    assert_eq!(files[0].status, ChangedFileStatus::Deleted);
}

// --- agent configuration: migration 0008, the sources, `loaded` and the preferences ----------

fn loaded_config(skill: &str) -> LoadedConfig {
    LoadedConfig {
        skills: vec![skill.into()],
        agents: vec!["reviewer".into()],
        plugins: vec![LoadedPlugin {
            name: "notes".into(),
            builtin: false,
            path: Some("/home/me/.claude/plugins/notes".into()),
        }],
        mcp_servers: vec![LoadedMcpServer {
            name: "briareu".into(),
            origin: McpOrigin::Launch,
            state: McpState::Connected,
            status: "connected".into(),
        }],
    }
}

fn config_loaded_line(worker: WorkerId, config: &LoadedConfig, patch: WorkerPatch) -> WriteMsg {
    WriteMsg::Line {
        worker_id: worker,
        received_at: 6,
        bytes: b"{\"type\":\"system\"}".to_vec(),
        truncated: false,
        outcome: LineOutcome::Events(vec![AgentEvent::ConfigLoaded {
            config: config.clone(),
        }]),
        patch,
    }
}

fn set_preference(store: &Store, key: &str, value: &str) {
    call(store, |ack| WriteMsg::SetPreference {
        key: key.into(),
        value: value.into(),
        ack,
    })
    .expect("preference stored");
}

#[test]
fn migrating_a_v7_database_with_real_rows_keeps_them_isolated_and_backs_it_up() {
    let dir = TempDir::new().unwrap();
    let backup = dir.path().join("briareu.sqlite3.bak-v7");
    let (manual, leader, entries_before) = {
        let store = Store::open_with(dir.path(), config(2, 10), &MIGRATIONS[..7]).unwrap();
        let manual = create_by_hand(&store, dir.path(), 2);
        let leader = create_leader_v3(&store, dir.path());
        assert_eq!(user_version(&store.reader().unwrap()), 7);
        (manual, leader, all_entries(&store))
    };
    assert!(!backup.exists(), "a current database needs no backup");

    let store = open(dir.path());

    // The pre-migration copy is a complete v7 database without the new columns and table.
    let old = Connection::open(&backup).unwrap();
    assert_eq!(user_version(&old), 7);
    let old_new_parts: u32 = old
        .query_row(
            "SELECT (SELECT COUNT(*) FROM pragma_table_info('orchestrations') \
                       WHERE name IN ('workers_config', 'leader_config')) \
                  + (SELECT COUNT(*) FROM pragma_table_info('workers') WHERE name = 'loaded') \
                  + (SELECT COUNT(*) FROM sqlite_master WHERE name = 'preferences')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let old_rows: (u32, u32) = old
        .query_row(
            "SELECT (SELECT COUNT(*) FROM orchestrations), (SELECT COUNT(*) FROM workers)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(old_new_parts, 0);
    assert_eq!(old_rows, (2, 3));
    assert!(!dir.path().join("briareu.sqlite3.bak-v7.partial").exists());

    // The live one is at v8: every orchestration ran Isolated, nothing reported yet, log intact.
    let conn = store.reader().unwrap();
    assert_eq!(user_version(&conn), 8);
    assert_eq!(all_entries(&store), entries_before);
    let manual_row = read::orchestration(&conn, manual.orchestration)
        .unwrap()
        .unwrap();
    assert_eq!(manual_row.workers_config, ConfigSource::Isolated);
    assert_eq!(manual_row.leader_config, None, "manual mode has no leader");
    let leader_row = read::orchestration(&conn, leader.orchestration)
        .unwrap()
        .unwrap();
    assert_eq!(leader_row.workers_config, ConfigSource::Isolated);
    assert_eq!(leader_row.leader_config, Some(ConfigSource::Isolated));
    for id in manual.workers.iter().chain([&leader.leader]) {
        let row = read::worker(&conn, *id).unwrap().unwrap();
        assert_eq!(row.loaded, None);
    }
    assert_eq!(
        read::agent_defaults(&conn).unwrap(),
        AgentDefaults::default()
    );
    let problems = conn
        .prepare("PRAGMA foreign_key_check")
        .unwrap()
        .query_map([], |_| Ok(()))
        .unwrap()
        .count();
    assert_eq!(problems, 0);
}

#[test]
fn the_configuration_columns_refuse_other_values() {
    let dir = TempDir::new().unwrap();
    let store = open(dir.path());
    let made = create_leader(&store);
    let conn = Connection::open(dir.path().join("briareu.sqlite3")).unwrap();

    for statement in [
        "UPDATE orchestrations SET workers_config = 'other'",
        "UPDATE orchestrations SET workers_config = NULL",
        "UPDATE orchestrations SET leader_config = 'other'",
        "UPDATE orchestrations SET workers_config = 'Mine'",
    ] {
        assert!(conn.execute(statement, []).is_err(), "{statement}");
    }
    // A leader's source may be cleared (manual mode has none) and both values are accepted.
    conn.execute("UPDATE orchestrations SET leader_config = NULL", [])
        .unwrap();
    conn.execute(
        "UPDATE orchestrations SET leader_config = 'mine', workers_config = 'mine'",
        [],
    )
    .unwrap();
    drop(conn);
    let row = read::orchestration(&store.reader().unwrap(), made.orchestration)
        .unwrap()
        .unwrap();
    assert_eq!(row.workers_config, ConfigSource::Mine);
    assert_eq!(row.leader_config, Some(ConfigSource::Mine));
}

#[test]
fn both_sources_are_stored_at_creation_and_read_back() {
    let dir = TempDir::new().unwrap();
    let store = open(dir.path());
    let conn = store.reader().unwrap();

    // A leader orchestration whose two roles differ.
    let leader_id = OrchestrationId::new();
    let leader = OrchestrationInsert {
        workers_config: ConfigSource::Isolated,
        leader_config: Some(ConfigSource::Mine),
        ..leader_orchestration(leader_id)
    };
    call(&store, |ack| WriteMsg::CreateOrchestration {
        orchestration: leader,
        tasks: Vec::new(),
        workers: Vec::new(),
        ack,
    })
    .expect("created");
    let row = read::orchestration(&conn, leader_id).unwrap().unwrap();
    assert_eq!(row.workers_config, ConfigSource::Isolated);
    assert_eq!(row.leader_config, Some(ConfigSource::Mine));

    // The default source of a leader orchestration written through the change set.
    let made = create_leader(&store);
    let row = read::orchestration(&conn, made.orchestration)
        .unwrap()
        .unwrap();
    assert_eq!(row.workers_config, ConfigSource::Isolated);
    assert_eq!(row.leader_config, Some(ConfigSource::Isolated));

    // A manual orchestration with Mine workers, created through `CreateOrchestration`.
    let id = OrchestrationId::new();
    let insert = OrchestrationInsert {
        leader: None,
        leader_config: None,
        workers_config: ConfigSource::Mine,
        ..leader_orchestration(id)
    };
    call(&store, |ack| WriteMsg::CreateOrchestration {
        orchestration: insert,
        tasks: Vec::new(),
        workers: Vec::new(),
        ack,
    })
    .expect("created");
    let row = read::orchestration(&conn, id).unwrap().unwrap();
    assert_eq!(row.workers_config, ConfigSource::Mine);
    assert_eq!(row.leader_config, None);
}

#[test]
fn loaded_is_patched_from_the_report_with_its_entry_and_a_newer_report_replaces_it() {
    let dir = TempDir::new().unwrap();
    let store = open(dir.path());
    let made = create(&store, 1);
    let worker = made.workers[0];
    let conn = store.reader().unwrap();
    assert_eq!(read::worker(&conn, worker).unwrap().unwrap().loaded, None);

    let first = loaded_config("pdf");
    send(
        &store,
        config_loaded_line(
            worker,
            &first,
            WorkerPatch {
                loaded: Some(first.clone()),
                ..WorkerPatch::default()
            },
        ),
    );
    flush(&store);
    let row = read::worker(&conn, worker).unwrap().unwrap();
    assert_eq!(row.loaded.as_ref(), Some(&first));
    let entry = all_entries(&store)
        .into_iter()
        .find(|e| {
            matches!(
                e.body,
                EntryBody::Agent {
                    event: AgentEvent::ConfigLoaded { .. }
                }
            )
        })
        .expect("the report is in the log");
    assert_eq!(
        row.last_event_id, entry.id,
        "the row change carries its entry"
    );

    // Another patch leaves it; a newer report replaces the whole value.
    apply(
        &store,
        made.orchestration,
        vec![NewEntry {
            worker_id: worker,
            body: EntryBody::Runner {
                record: RunnerRecord::Stderr { text: "n".into() },
            },
        }],
        vec![RowChange::PatchWorker(
            worker,
            WorkerPatch {
                model: Some("m".into()),
                ..WorkerPatch::default()
            },
        )],
    )
    .unwrap();
    assert_eq!(
        read::worker(&conn, worker)
            .unwrap()
            .unwrap()
            .loaded
            .as_ref(),
        Some(&first)
    );
    let second = LoadedConfig {
        skills: Vec::new(),
        ..loaded_config("pdf")
    };
    send(
        &store,
        config_loaded_line(
            worker,
            &second,
            WorkerPatch {
                loaded: Some(second.clone()),
                ..WorkerPatch::default()
            },
        ),
    );
    flush(&store);
    assert_eq!(
        read::worker(&conn, worker)
            .unwrap()
            .unwrap()
            .loaded
            .as_ref(),
        Some(&second)
    );
}

#[test]
fn a_preference_is_upserted_without_a_log_entry_and_a_bad_value_reads_as_isolated() {
    let dir = TempDir::new().unwrap();
    let store = open(dir.path());
    let made = create(&store, 1);
    let conn = store.reader().unwrap();
    let entries_before = all_entries(&store);
    let version_of = |worker| read::worker(&conn, worker).unwrap().unwrap().last_event_id;
    let worker_before = version_of(made.workers[0]);
    let mut sub = store.subscribe();

    // Nothing stored: Isolated for both.
    assert_eq!(read::preference(&conn, AGENT_DEFAULTS_KEY).unwrap(), None);
    assert_eq!(
        read::agent_defaults(&conn).unwrap(),
        AgentDefaults::default()
    );

    set_preference(
        &store,
        AGENT_DEFAULTS_KEY,
        r#"{"leader":"isolated","workers":"mine"}"#,
    );
    assert_eq!(
        read::agent_defaults(&conn).unwrap(),
        AgentDefaults {
            leader: ConfigSource::Isolated,
            workers: ConfigSource::Mine,
        }
    );

    // The same key again replaces the value, still one row.
    set_preference(
        &store,
        AGENT_DEFAULTS_KEY,
        r#"{"leader":"mine","workers":"mine"}"#,
    );
    assert_eq!(
        read::agent_defaults(&conn).unwrap(),
        AgentDefaults {
            leader: ConfigSource::Mine,
            workers: ConfigSource::Mine,
        }
    );
    let rows: u32 = conn
        .query_row("SELECT COUNT(*) FROM preferences", [], |r| r.get(0))
        .unwrap();
    assert_eq!(rows, 1);

    // Not JSON, an unknown value and a missing field each read as Isolated for both.
    for bad in [
        "not json",
        r#"{"leader":"mine","workers":"bogus"}"#,
        r#"{"leader":"mine"}"#,
    ] {
        set_preference(&store, AGENT_DEFAULTS_KEY, bad);
        assert_eq!(
            read::agent_defaults(&conn).unwrap(),
            AgentDefaults::default(),
            "{bad}"
        );
    }

    // No log entry, no row change and nothing broadcast.
    assert_eq!(all_entries(&store), entries_before);
    assert_eq!(version_of(made.workers[0]), worker_before);
    assert!(
        drain(&mut sub).iter().all(|batch| batch.is_empty()),
        "no client hears about a preference"
    );
}

// --- first commits: migration 0007, the notes and their claim ---------------------------------

fn first_commit_row(folder: &str, commit: char, made_at: u64) -> FirstCommitRow {
    FirstCommitRow {
        id: FirstCommitId::new(),
        folder: folder.into(),
        commit_id: commit.to_string().repeat(40),
        branch: "main".into(),
        files: 128,
        made_at,
        orchestration_id: None,
        claimed_at: None,
    }
}

fn insert_first_commit(store: &Store, row: &FirstCommitRow) {
    call(store, |ack| WriteMsg::InsertFirstCommit {
        row: row.clone(),
        ack,
    })
    .expect("note inserted");
}

/// A manual orchestration with no task, created with a claim on `note`.
fn create_claiming(store: &Store, note: FirstCommitId) -> OrchestrationId {
    let id = OrchestrationId::new();
    let insert = OrchestrationInsert {
        leader: None,
        ..leader_orchestration(id)
    };
    call(store, |ack| WriteMsg::CreateOrchestrationClaiming {
        orchestration: insert,
        tasks: Vec::new(),
        workers: Vec::new(),
        claim: note,
        ack,
    })
    .expect("created");
    id
}

#[test]
fn migrating_a_v6_database_adds_the_first_commits_table_and_backs_it_up() {
    let dir = TempDir::new().unwrap();
    let backup = dir.path().join("briareu.sqlite3.bak-v6");
    let (made, entries_before) = {
        let store = Store::open_with(dir.path(), config(2, 10), &MIGRATIONS[..6]).unwrap();
        let made = create_by_hand(&store, dir.path(), 2);
        assert_eq!(user_version(&store.reader().unwrap()), 6);
        (made, all_entries(&store))
    };
    assert!(!backup.exists(), "a current database needs no backup");

    let store = open(dir.path());

    let old = Connection::open(&backup).unwrap();
    assert_eq!(user_version(&old), 6);
    let old_has_table: u32 = old
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE name = 'first_commits'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let old_workers: u32 = old
        .query_row("SELECT COUNT(*) FROM workers", [], |r| r.get(0))
        .unwrap();
    assert_eq!((old_has_table, old_workers), (0, 2));
    assert!(!dir.path().join("briareu.sqlite3.bak-v6.partial").exists());

    let conn = store.reader().unwrap();
    assert_eq!(user_version(&conn), 8);
    assert_eq!(all_entries(&store), entries_before);
    let workers = read::workers_of(&conn, made.orchestration).unwrap();
    assert_eq!(workers.len(), 2);
    let notes: u32 = conn
        .query_row("SELECT COUNT(*) FROM first_commits", [], |r| r.get(0))
        .unwrap();
    assert_eq!(notes, 0);
}

#[test]
fn a_note_round_trips_unclaimed_and_a_repeat_of_the_same_commit_changes_nothing() {
    let dir = TempDir::new().unwrap();
    let store = open(dir.path());
    let row = first_commit_row("/home/me/site", 'a', 5_000);

    insert_first_commit(&store, &row);
    let again = FirstCommitRow {
        id: FirstCommitId::new(),
        files: 1,
        ..row.clone()
    };
    insert_first_commit(&store, &again);

    let conn = store.reader().unwrap();
    assert_eq!(
        read::first_commit(&conn, row.id).unwrap(),
        Some(row.clone())
    );
    assert_eq!(read::first_commit(&conn, again.id).unwrap(), None);
    assert_eq!(
        read::first_commit_candidates(&conn, "/home/me/site").unwrap(),
        vec![row]
    );
}

#[test]
fn a_note_belongs_to_no_log_and_no_broadcast() {
    let dir = TempDir::new().unwrap();
    let store = open(dir.path());
    let mut events = store.subscribe();

    insert_first_commit(&store, &first_commit_row("/home/me/site", 'a', 5_000));
    flush(&store);

    assert!(all_entries(&store).is_empty());
    while let Ok(batch) = events.try_recv() {
        assert!(batch.is_empty(), "a note is published to nobody");
    }
}

#[test]
fn candidates_are_the_unclaimed_notes_of_the_folder_newest_first() {
    let dir = TempDir::new().unwrap();
    let store = open(dir.path());
    let old = first_commit_row("/home/me/site", 'a', 1_000);
    let new = first_commit_row("/home/me/site", 'b', 3_000);
    let claimed = first_commit_row("/home/me/site", 'c', 2_000);
    let elsewhere = first_commit_row("/home/me/other", 'd', 4_000);
    for row in [&old, &new, &claimed, &elsewhere] {
        insert_first_commit(&store, row);
    }
    create_claiming(&store, claimed.id);

    let conn = store.reader().unwrap();
    let ids: Vec<_> = read::first_commit_candidates(&conn, "/home/me/site")
        .unwrap()
        .into_iter()
        .map(|row| row.id)
        .collect();
    assert_eq!(ids, vec![new.id, old.id]);
    assert!(
        read::first_commit_candidates(&conn, "/nowhere")
            .unwrap()
            .is_empty()
    );
}

#[test]
fn the_creation_batch_claims_the_note_once_and_a_second_claim_updates_nothing() {
    let dir = TempDir::new().unwrap();
    let store = open(dir.path());
    let note = first_commit_row("/home/me/site", 'a', 1_000);
    insert_first_commit(&store, &note);

    let first = create_claiming(&store, note.id);
    let second = create_claiming(&store, note.id);

    let conn = store.reader().unwrap();
    let claimed = read::first_commit_of(&conn, first)
        .unwrap()
        .expect("claimed");
    assert_eq!(claimed.id, note.id);
    assert_eq!(claimed.orchestration_id, Some(first));
    assert!(claimed.claimed_at.is_some());
    // The second creation succeeded and has no note.
    assert!(read::orchestration(&conn, second).unwrap().is_some());
    assert_eq!(read::first_commit_of(&conn, second).unwrap(), None);
    assert!(
        read::first_commit_candidates(&conn, "/home/me/site")
            .unwrap()
            .is_empty()
    );
    // The first claim is untouched by the second.
    let again = read::first_commit(&conn, note.id).unwrap().unwrap();
    assert_eq!(again, claimed);
}

#[test]
fn a_claim_of_an_unknown_note_is_not_an_error() {
    let dir = TempDir::new().unwrap();
    let store = open(dir.path());

    let id = create_claiming(&store, FirstCommitId::new());

    let conn = store.reader().unwrap();
    assert!(read::orchestration(&conn, id).unwrap().is_some());
    assert_eq!(read::first_commit_of(&conn, id).unwrap(), None);
}

#[test]
fn a_change_set_claims_the_note_in_the_same_transaction_as_the_orchestration() {
    let dir = TempDir::new().unwrap();
    let store = open(dir.path());
    let note = first_commit_row("/home/me/site", 'a', 1_000);
    insert_first_commit(&store, &note);
    let orchestration = OrchestrationId::new();
    let leader = WorkerId::new();
    let worker = WorkerInsert {
        id: leader,
        orchestration_id: orchestration,
        task_id: None,
        role: WorkerRole::Leader,
        provider: "claude_code".into(),
        model: Some("opus".into()),
        branch: format!("briareu/{}", orchestration.short()),
        worktree_path: "/data/worktrees/x".into(),
        created_at: 1_000,
        attempt: 1,
        base_commit: Some("a".repeat(40)),
    };

    apply(
        &store,
        orchestration,
        vec![stage(leader, "planning")],
        vec![
            RowChange::InsertOrchestration(leader_orchestration(orchestration)),
            RowChange::InsertWorker(worker),
            RowChange::ClaimFirstCommit(note.id),
        ],
    )
    .expect("created");

    let conn = store.reader().unwrap();
    let claimed = read::first_commit_of(&conn, orchestration)
        .unwrap()
        .unwrap();
    assert_eq!(claimed.id, note.id);

    // A set that fails after the claim undoes it.
    let other = OrchestrationId::new();
    let second = first_commit_row("/home/me/site", 'b', 2_000);
    insert_first_commit(&store, &second);
    let refused = apply(
        &store,
        other,
        vec![stage(leader, "planning")],
        vec![
            RowChange::InsertOrchestration(leader_orchestration(other)),
            RowChange::ClaimFirstCommit(second.id),
        ],
    );
    assert!(
        refused.is_err(),
        "the entry names a worker of another orchestration"
    );
    let conn = store.reader().unwrap();
    assert_eq!(
        read::first_commit_candidates(&conn, "/home/me/site")
            .unwrap()
            .len(),
        1
    );
    assert!(read::orchestration(&conn, other).unwrap().is_none());
}
