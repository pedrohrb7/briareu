//! The writer thread: the only owner of the write connection (spec 4.1 and 4.2).
//!
//! Producers send [`WriteMsg`]s over a bounded channel. The thread gathers them into batches,
//! assigns `line_seq`, per-worker `seq` and the global event id, commits one transaction per
//! batch, re-reads the rows the batch changed, publishes one [`CommittedBatch`] and then
//! answers the acks (so an ack means "committed and published").
//!
//! [`WriteMsg::Apply`] (phase 2a) applies a [`ChangeSet`] of orchestrator decisions atomically;
//! it lives in [`apply`].
//!
//! Deviation from spec 4.1: the thread never touches a tokio runtime. It uses
//! `blocking_recv` for the first message of a batch and `try_recv` plus short sleeps for the
//! rest, so the store works the same under any runtime flavor (or none).

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rusqlite::{Connection, OptionalExtension, named_params, params};
use serde::Serialize;
use tokio::sync::mpsc::error::TryRecvError;
use tokio::sync::{broadcast, mpsc, oneshot};

use super::rows::{
    FirstCommitRow, OrchestrationInsert, TaskRow, WorkerFailure, WorkerInsert, WorkerPatch,
    source_text,
};
use super::{CommittedBatch, read, unix_millis};
use crate::event::AgentEvent;
use crate::id::{
    ApplyId, CheckId, FirstCommitId, InboxId, NoticeId, OrchestrationId, QuestionId, SummaryId,
    TaskId, WorkerId,
};
use crate::log::{EntryBody, LogEntry, OrchestratorRecord, RunnerRecord};
use crate::state::{
    InterruptReason, InvalidTransition, StateReason, WorkerRole, WorkerState, check_transition,
};

pub(crate) mod apply;

use apply::ChangeSet;

/// Longest the writer sleeps between two polls of an empty channel while a batch is open.
const POLL_INTERVAL: Duration = Duration::from_millis(1);

/// Why a message was not written. Cloneable so one failed commit can answer many acks.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum WriteError {
    /// The transition is not in the table of spec 4.4.
    #[error(transparent)]
    InvalidTransition(#[from] InvalidTransition),
    /// The message names a worker that does not exist.
    #[error("unknown worker {0}")]
    UnknownWorker(WorkerId),
    /// A change set patches a row that does not exist.
    #[error("unknown {kind} {id}")]
    UnknownRow { kind: &'static str, id: String },
    /// A change set came without a log entry: a row change must never be invisible to a client
    /// catching up from a cursor.
    #[error("a change set needs at least one log entry")]
    NoEntry,
    /// A change set touches a row or log of another orchestration than the one it names.
    #[error("the change set names orchestration {expected} but touches {found}")]
    WrongOrchestration {
        expected: OrchestrationId,
        found: OrchestrationId,
    },
    /// A phase can only be set on a leader orchestration.
    #[error("orchestration {0} is not a leader orchestration")]
    NotLeaderOrchestration(OrchestrationId),
    /// SQLite or JSON encoding failed; the message was rolled back.
    #[error("database error: {0}")]
    Database(String),
}

impl From<rusqlite::Error> for WriteError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Database(error.to_string())
    }
}

impl From<serde_json::Error> for WriteError {
    fn from(error: serde_json::Error) -> Self {
        Self::Database(format!("json: {error}"))
    }
}

/// Answer to a message, sent after the batch carrying it committed.
pub(crate) type Ack<T> = oneshot::Sender<Result<T, WriteError>>;

/// What the runner made of one stdout line.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum LineOutcome {
    /// The adapter produced these events (possibly none).
    Events(Vec<AgentEvent>),
    /// The line failed to parse or is not UTF-8; recorded as a `parse_error` entry.
    ParseError(String),
}

/// A request to the writer (spec 4.2).
#[derive(Debug)]
pub(crate) enum WriteMsg {
    /// Insert the rows and one `state_changed(queued)` entry per worker. The ack carries the id
    /// of the last entry.
    CreateOrchestration {
        orchestration: OrchestrationInsert,
        tasks: Vec<TaskRow>,
        workers: Vec<WorkerInsert>,
        ack: Ack<u64>,
    },
    /// [`WriteMsg::CreateOrchestration`] that also claims a note of a first commit in the same
    /// transaction (Design 17.6). A note another creation claimed first is not an error: the
    /// orchestration is created without it.
    CreateOrchestrationClaiming {
        orchestration: OrchestrationInsert,
        tasks: Vec<TaskRow>,
        workers: Vec<WorkerInsert>,
        claim: FirstCommitId,
        ack: Ack<u64>,
    },
    /// Record a first commit Briareu made. It has no log entry: a note belongs to no
    /// orchestration or worker until it is claimed, and no client subscribes to it. A note
    /// for the same folder and commit already stored is kept as it is.
    InsertFirstCommit { row: FirstCommitRow, ack: Ack<()> },
    /// Store a user preference (`value` is JSON text), replacing the one under `key`. Like a
    /// first commit it has no log entry: it belongs to no orchestration or worker, and no
    /// client subscribes to it.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "the API stores the defaults (task 9); the store tests send it until then"
        )
    )]
    SetPreference {
        key: String,
        value: String,
        ack: Ack<()>,
    },
    /// Check the transition, update the row, add a `state_changed` entry. A rejected
    /// transition writes nothing and answers `Err`. The ack carries the entry id.
    Transition {
        worker_id: WorkerId,
        to: WorkerState,
        reason: Option<StateReason>,
        message: Option<String>,
        patch: WorkerPatch,
        ack: Option<Ack<u64>>,
    },
    /// Raw line first, then its entries with `raw_line_seq` set, then the row patch.
    Line {
        worker_id: WorkerId,
        received_at: u64,
        bytes: Vec<u8>,
        truncated: bool,
        outcome: LineOutcome,
        patch: WorkerPatch,
    },
    /// One runner entry plus an optional row patch. The ack carries the entry id.
    Record {
        worker_id: WorkerId,
        record: RunnerRecord,
        patch: WorkerPatch,
        ack: Option<Ack<u64>>,
    },
    /// Database part of restart recovery (spec 4.7): queued, starting and running workers
    /// become `interrupted(app_closed)` and their orchestrations get `finished_at`. The ack
    /// carries the recovered workers.
    Recover { ack: Ack<Vec<WorkerId>> },
    /// Apply a [`ChangeSet`] of orchestrator decisions atomically (phase 2a). The ack carries the
    /// id of the set's last entry; a refused transition or a constraint error undoes the whole
    /// set and answers `Err`.
    Apply(ChangeSet),
    /// Commit everything before this message, then answer.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "only the store tests flush; callers wait on acks and shutdown"
        )
    )]
    Flush { ack: Ack<()> },
    /// Commit, answer, drain whatever is still queued and stop the thread.
    Shutdown { ack: Ack<()> },
}

impl WriteMsg {
    /// Messages that carry an ack close the batch window (spec 4.2).
    fn ends_window(&self) -> bool {
        match self {
            Self::Transition { ack, .. } | Self::Record { ack, .. } => ack.is_some(),
            Self::Apply(set) => set.ack.is_some(),
            Self::Line { .. } => false,
            Self::CreateOrchestration { .. }
            | Self::CreateOrchestrationClaiming { .. }
            | Self::InsertFirstCommit { .. }
            | Self::SetPreference { .. }
            | Self::Recover { .. }
            | Self::Flush { .. }
            | Self::Shutdown { .. } => true,
        }
    }
}

/// Batching knobs of the writer thread.
#[derive(Debug, Clone, Copy)]
pub(super) struct WriterConfig {
    pub(super) batch_window: Duration,
    pub(super) batch_cap: usize,
}

/// Counters of one worker, loaded from the database on first use.
struct Counters {
    orchestration_id: OrchestrationId,
    seq: u64,
    line_seq: u64,
}

/// Everything one batch produced, collected while its transaction is open.
#[derive(Default)]
struct BatchState {
    entries: Vec<LogEntry>,
    workers: Vec<WorkerId>,
    orchestrations: Vec<OrchestrationId>,
    tasks: Vec<TaskId>,
    plans: Vec<(OrchestrationId, u32)>,
    questions: Vec<QuestionId>,
    inbox: Vec<InboxId>,
    checks: Vec<CheckId>,
    summaries: Vec<SummaryId>,
    applies: Vec<ApplyId>,
    notices: Vec<NoticeId>,
    deferred: Vec<Deferred>,
    /// While a change set is applied: every row it touched, so each gets the set's last entry
    /// as `last_event_id` (also rows the batch already listed).
    set_touched: Option<Vec<apply::Touched>>,
}

/// How much of a [`BatchState`] existed before one message, to undo that message's notes.
#[derive(Clone, Copy)]
struct BatchMark {
    entries: usize,
    workers: usize,
    orchestrations: usize,
    tasks: usize,
    plans: usize,
    questions: usize,
    inbox: usize,
    checks: usize,
    summaries: usize,
    applies: usize,
    notices: usize,
}

fn note_once<T: PartialEq>(list: &mut Vec<T>, item: T) {
    if !list.contains(&item) {
        list.push(item);
    }
}

impl BatchState {
    fn mark(&self) -> BatchMark {
        BatchMark {
            entries: self.entries.len(),
            workers: self.workers.len(),
            orchestrations: self.orchestrations.len(),
            tasks: self.tasks.len(),
            plans: self.plans.len(),
            questions: self.questions.len(),
            inbox: self.inbox.len(),
            checks: self.checks.len(),
            summaries: self.summaries.len(),
            applies: self.applies.len(),
            notices: self.notices.len(),
        }
    }

    fn truncate_to(&mut self, mark: BatchMark) {
        self.entries.truncate(mark.entries);
        self.workers.truncate(mark.workers);
        self.orchestrations.truncate(mark.orchestrations);
        self.tasks.truncate(mark.tasks);
        self.plans.truncate(mark.plans);
        self.questions.truncate(mark.questions);
        self.inbox.truncate(mark.inbox);
        self.checks.truncate(mark.checks);
        self.summaries.truncate(mark.summaries);
        self.applies.truncate(mark.applies);
        self.notices.truncate(mark.notices);
        self.set_touched = None;
    }

    fn clear_rows(&mut self) {
        self.truncate_to(BatchMark {
            entries: 0,
            workers: 0,
            orchestrations: 0,
            tasks: 0,
            plans: 0,
            questions: 0,
            inbox: 0,
            checks: 0,
            summaries: 0,
            applies: 0,
            notices: 0,
        });
    }

    fn touch(&mut self, touched: apply::Touched) {
        if let Some(set) = &mut self.set_touched {
            note_once(set, touched);
        }
    }

    fn note_worker(&mut self, id: WorkerId) {
        note_once(&mut self.workers, id);
        self.touch(apply::Touched::Worker(id));
    }

    fn note_orchestration(&mut self, id: OrchestrationId) {
        note_once(&mut self.orchestrations, id);
        self.touch(apply::Touched::Orchestration(id));
    }

    fn note_task(&mut self, id: TaskId) {
        note_once(&mut self.tasks, id);
        self.touch(apply::Touched::Task(id));
    }

    fn note_plan(&mut self, orchestration_id: OrchestrationId, version: u32) {
        note_once(&mut self.plans, (orchestration_id, version));
        self.touch(apply::Touched::Plan(orchestration_id, version));
    }

    fn note_question(&mut self, id: QuestionId) {
        note_once(&mut self.questions, id);
        self.touch(apply::Touched::Question(id));
    }

    fn note_inbox(&mut self, id: InboxId) {
        note_once(&mut self.inbox, id);
        self.touch(apply::Touched::Inbox(id));
    }

    fn note_check(&mut self, id: CheckId) {
        note_once(&mut self.checks, id);
        self.touch(apply::Touched::Check(id));
    }

    fn note_summary(&mut self, id: SummaryId) {
        note_once(&mut self.summaries, id);
        self.touch(apply::Touched::Summary(id));
    }

    fn note_apply(&mut self, id: ApplyId) {
        note_once(&mut self.applies, id);
        self.touch(apply::Touched::Apply(id));
    }

    fn note_notice(&mut self, id: NoticeId) {
        note_once(&mut self.notices, id);
        self.touch(apply::Touched::Notice(id));
    }
}

/// An ack waiting for the commit result.
type Deferred = Box<dyn FnOnce(&Result<(), WriteError>) + Send>;

fn defer<T: Send + 'static>(ack: Ack<T>, result: Result<T, WriteError>) -> Deferred {
    Box::new(move |commit| {
        let answer = match (result, commit) {
            (Err(error), _) => Err(error),
            (Ok(_), Err(error)) => Err(error.clone()),
            (Ok(value), Ok(())) => Ok(value),
        };
        // The caller may have stopped waiting; that is fine.
        let _ = ack.send(answer);
    })
}

pub(super) struct Writer {
    conn: Connection,
    rx: mpsc::Receiver<WriteMsg>,
    events: broadcast::Sender<Arc<CommittedBatch>>,
    config: WriterConfig,
    stop: Arc<AtomicBool>,
    counters: HashMap<WorkerId, Counters>,
    cursor: u64,
}

/// Starts the writer thread, which owns `conn` until it stops.
pub(super) fn spawn(
    conn: Connection,
    rx: mpsc::Receiver<WriteMsg>,
    events: broadcast::Sender<Arc<CommittedBatch>>,
    config: WriterConfig,
    stop: Arc<AtomicBool>,
) -> std::io::Result<JoinHandle<()>> {
    let cursor = read::max_event_id(&conn)
        .map_err(|error| std::io::Error::other(format!("reading the event cursor: {error}")))?;
    let writer = Writer {
        conn,
        rx,
        events,
        config,
        stop,
        counters: HashMap::new(),
        cursor,
    };
    thread::Builder::new()
        .name("briareu-writer".into())
        .spawn(move || writer.run())
}

impl Writer {
    fn run(mut self) {
        let mut shutting_down = false;
        while !shutting_down && !self.stop.load(Ordering::Acquire) {
            let Some(first) = self.rx.blocking_recv() else {
                break;
            };
            let started = Instant::now();
            let mut closing = first.ends_window();
            let mut batch = vec![first];
            while !closing && batch.len() < self.config.batch_cap {
                match self.rx.try_recv() {
                    Ok(msg) => {
                        closing = msg.ends_window();
                        batch.push(msg);
                    }
                    Err(TryRecvError::Empty) => {
                        let left = self.config.batch_window.saturating_sub(started.elapsed());
                        if left.is_zero() {
                            break;
                        }
                        thread::sleep(left.min(POLL_INTERVAL));
                    }
                    Err(TryRecvError::Disconnected) => break,
                }
                if started.elapsed() >= self.config.batch_window {
                    break;
                }
            }
            shutting_down = batch
                .iter()
                .any(|msg| matches!(msg, WriteMsg::Shutdown { .. }));
            self.commit(batch);
        }
        self.drain();
    }

    /// Writes whatever is still queued, then refuses new messages.
    fn drain(&mut self) {
        self.rx.close();
        let mut rest = Vec::new();
        while let Ok(msg) = self.rx.try_recv() {
            rest.push(msg);
            if rest.len() >= self.config.batch_cap {
                self.commit(std::mem::take(&mut rest));
            }
        }
        if !rest.is_empty() {
            self.commit(rest);
        }
    }

    /// One transaction for the whole batch, then acks, then the broadcast.
    fn commit(&mut self, messages: Vec<WriteMsg>) {
        let mut batch = BatchState::default();
        let result = self.write_batch(messages, &mut batch);
        if let Err(error) = &result {
            tracing::error!(%error, "batch commit failed; its messages were not written");
            batch.clear_rows();
            self.counters.clear();
        }

        let workers = batch
            .workers
            .iter()
            .filter_map(|id| match read::worker(&self.conn, *id) {
                Ok(row) => row,
                Err(error) => {
                    tracing::error!(%error, worker_id = %id, "re-reading a worker row failed");
                    None
                }
            })
            .collect::<Vec<_>>();
        let orchestrations = batch
            .orchestrations
            .iter()
            .filter_map(|id| match read::orchestration(&self.conn, *id) {
                Ok(row) => row,
                Err(error) => {
                    tracing::error!(%error, orchestration_id = %id, "re-reading an orchestration row failed");
                    None
                }
            })
            .collect::<Vec<_>>();

        let tasks = reread(&batch.tasks, "a task", |id| read::task(&self.conn, *id));
        let plans = reread(
            &batch.plans,
            "a plan version",
            |(orchestration_id, version)| {
                read::plan_version(&self.conn, *orchestration_id, *version)
            },
        );
        let questions = reread(&batch.questions, "a question", |id| {
            read::question(&self.conn, *id)
        });
        let inbox = reread(&batch.inbox, "an inbox row", |id| {
            read::inbox_row(&self.conn, *id)
        });
        let checks = reread(&batch.checks, "a check", |id| read::check(&self.conn, *id));
        let summaries = reread(&batch.summaries, "a summary", |id| {
            read::summary(&self.conn, *id)
        });
        let applies = reread(&batch.applies, "an apply", |id| {
            read::apply(&self.conn, *id)
        });
        let notices = reread(&batch.notices, "a notice", |id| {
            read::notice(&self.conn, *id)
        });

        if let Some(last) = batch.entries.last() {
            self.cursor = last.id;
        }
        let published = CommittedBatch {
            cursor: self.cursor,
            entries: batch.entries,
            workers,
            orchestrations,
            tasks,
            plans,
            questions,
            inbox,
            checks,
            summaries,
            applies,
            notices,
        };
        if !published.is_empty() {
            // No receivers is fine: nobody is subscribed yet.
            let _ = self.events.send(Arc::new(published));
        }
        // After the publish, so a caller woken by its ack already finds the batch queued on
        // every subscription it made before sending.
        for deferred in std::mem::take(&mut batch.deferred) {
            deferred(&result);
        }
    }

    fn write_batch(
        &mut self,
        messages: Vec<WriteMsg>,
        batch: &mut BatchState,
    ) -> Result<(), WriteError> {
        self.conn.execute_batch("BEGIN")?;
        let result = self
            .apply_all(messages, batch)
            .and_then(|()| self.conn.execute_batch("COMMIT").map_err(WriteError::from));
        if result.is_err() {
            // Best effort: the connection may already have rolled back.
            let _ = self.conn.execute_batch("ROLLBACK");
        }
        result
    }

    /// Applies every message, each inside its own savepoint so one bad message undoes only
    /// itself.
    fn apply_all(
        &mut self,
        messages: Vec<WriteMsg>,
        batch: &mut BatchState,
    ) -> Result<(), WriteError> {
        for msg in messages {
            let mark = batch.mark();
            self.conn.execute_batch("SAVEPOINT msg")?;
            if self.handle(msg, batch) {
                self.conn.execute_batch("ROLLBACK TO msg")?;
                batch.truncate_to(mark);
                // Counters may have advanced for rows that no longer exist.
                self.counters.clear();
            }
            self.conn.execute_batch("RELEASE msg")?;
        }
        Ok(())
    }

    /// Applies one message inside the open transaction. Returns true when it failed and its
    /// writes must be rolled back. Its ack, if any, is queued either way.
    fn handle(&mut self, msg: WriteMsg, batch: &mut BatchState) -> bool {
        match msg {
            WriteMsg::CreateOrchestration {
                orchestration,
                tasks,
                workers,
                ack,
            } => {
                let result = self.create_orchestration(&orchestration, &tasks, &workers, batch);
                finish(result, Some(ack), batch)
            }
            WriteMsg::CreateOrchestrationClaiming {
                orchestration,
                tasks,
                workers,
                claim,
                ack,
            } => {
                let result = self
                    .create_orchestration(&orchestration, &tasks, &workers, batch)
                    .and_then(|last| {
                        self.claim_first_commit(claim, orchestration.id)?;
                        Ok(last)
                    });
                finish(result, Some(ack), batch)
            }
            WriteMsg::InsertFirstCommit { row, ack } => {
                let result = self.insert_first_commit(&row);
                finish(result, Some(ack), batch)
            }
            WriteMsg::SetPreference { key, value, ack } => {
                let result = self.set_preference(&key, &value);
                finish(result, Some(ack), batch)
            }
            WriteMsg::Transition {
                worker_id,
                to,
                reason,
                message,
                patch,
                ack,
            } => {
                let result = self.transition(worker_id, to, reason, message, patch, batch);
                finish(result, ack, batch)
            }
            WriteMsg::Line {
                worker_id,
                received_at,
                bytes,
                truncated,
                outcome,
                patch,
            } => {
                let result = self.line(
                    worker_id,
                    received_at,
                    &bytes,
                    truncated,
                    outcome,
                    &patch,
                    batch,
                );
                finish(result, None, batch)
            }
            WriteMsg::Record {
                worker_id,
                record,
                patch,
                ack,
            } => {
                let result = self.record(worker_id, record, &patch, batch);
                finish(result, ack, batch)
            }
            WriteMsg::Apply(mut set) => {
                let ack = set.ack.take();
                let result = self.apply(set, batch);
                finish(result, ack, batch)
            }
            WriteMsg::Recover { ack } => {
                let result = self.recover(batch);
                finish(result, Some(ack), batch)
            }
            WriteMsg::Flush { ack } | WriteMsg::Shutdown { ack } => {
                finish(Ok(()), Some(ack), batch)
            }
        }
    }

    fn counters(&mut self, worker_id: WorkerId) -> Result<&mut Counters, WriteError> {
        if !self.counters.contains_key(&worker_id) {
            let orchestration_id: Option<OrchestrationId> = self
                .conn
                .query_row(
                    "SELECT orchestration_id FROM workers WHERE id = ?1",
                    [worker_id],
                    |row| row.get(0),
                )
                .optional()?;
            let orchestration_id = orchestration_id.ok_or(WriteError::UnknownWorker(worker_id))?;
            let seq = self.conn.query_row(
                "SELECT COALESCE(MAX(seq), 0) FROM events WHERE worker_id = ?1",
                [worker_id],
                |row| row.get(0),
            )?;
            let line_seq = self.conn.query_row(
                "SELECT COALESCE(MAX(line_seq), 0) FROM raw_lines WHERE worker_id = ?1",
                [worker_id],
                |row| row.get(0),
            )?;
            self.counters.insert(
                worker_id,
                Counters {
                    orchestration_id,
                    seq,
                    line_seq,
                },
            );
        }
        self.counters
            .get_mut(&worker_id)
            .ok_or(WriteError::UnknownWorker(worker_id))
    }

    /// Appends one entry to a worker's log and returns its global id.
    fn insert_entry(
        &mut self,
        worker_id: WorkerId,
        raw_line_seq: Option<u64>,
        ts: u64,
        body: EntryBody,
        batch: &mut BatchState,
    ) -> Result<u64, WriteError> {
        let payload = match &body {
            EntryBody::Agent { event } => serde_json::to_string(event)?,
            EntryBody::Runner { record } => serde_json::to_string(record)?,
            EntryBody::Orchestrator { record } => serde_json::to_string(record)?,
        };
        let counters = self.counters(worker_id)?;
        counters.seq += 1;
        let (orchestration_id, seq) = (counters.orchestration_id, counters.seq);
        self.conn.prepare_cached(
            "INSERT INTO events (orchestration_id, worker_id, seq, ts, raw_line_seq, source, kind, payload) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        )?.execute(params![
            orchestration_id,
            worker_id,
            seq,
            ts,
            raw_line_seq,
            body.source(),
            body.kind(),
            payload
        ])?;
        let id = u64::try_from(self.conn.last_insert_rowid())
            .map_err(|_| WriteError::Database("negative event id".into()))?;
        batch.entries.push(LogEntry {
            id,
            orchestration_id,
            worker_id,
            seq,
            ts,
            raw_line_seq,
            body,
        });
        Ok(id)
    }

    /// Updates the worker row. `last_event_id` is the entry this change came with.
    fn update_worker(
        &mut self,
        worker_id: WorkerId,
        state: Option<WorkerState>,
        patch: &WorkerPatch,
        last_event_id: Option<u64>,
        batch: &mut BatchState,
    ) -> Result<(), WriteError> {
        if state.is_none() && patch.is_empty() {
            return Ok(());
        }
        let failure = patch.failure.as_ref();
        let usage = patch.usage.as_ref();
        self.conn
            .prepare_cached(
                "UPDATE workers SET \
                   state = COALESCE(:state, state), \
                   failure_reason = COALESCE(:failure_reason, failure_reason), \
                   failure_message = COALESCE(:failure_message, failure_message), \
                   model = COALESCE(:model, model), \
                   pid = COALESCE(:pid, pid), \
                   session_id = COALESCE(:session_id, session_id), \
                   exit_code = COALESCE(:exit_code, exit_code), \
                   exit_signal = COALESCE(:exit_signal, exit_signal), \
                   started_at = COALESCE(:started_at, started_at), \
                   ended_at = COALESCE(:ended_at, ended_at), \
                   cancel_requested_at = COALESCE(:cancel_requested_at, cancel_requested_at), \
                   usage_input = COALESCE(:usage_input, usage_input), \
                   usage_output = COALESCE(:usage_output, usage_output), \
                   usage_cache_read = COALESCE(:usage_cache_read, usage_cache_read), \
                   usage_cache_write = COALESCE(:usage_cache_write, usage_cache_write), \
                   usage_final = COALESCE(:usage_final, usage_final), \
                   cost_usd = COALESCE(:cost_usd, cost_usd), \
                   cost_final = COALESCE(:cost_final, cost_final), \
                   last_step = COALESCE(:last_step, last_step), \
                   denials = COALESCE(:denials, denials), \
                   changed_files = COALESCE(:changed_files, changed_files), \
                   hints = COALESCE(:hints, hints), \
                   attempt = COALESCE(:attempt, attempt), \
                   base_commit = COALESCE(:base_commit, base_commit), \
                   cancel_by = COALESCE(:cancel_by, cancel_by), \
                   cancel_message = COALESCE(:cancel_message, cancel_message), \
                   waiting_question_id = CASE WHEN :waiting_question_set \
                     THEN :waiting_question_id ELSE waiting_question_id END, \
                   waiting_since = CASE WHEN :waiting_since_set \
                     THEN :waiting_since ELSE waiting_since END, \
                   leftover_commit = COALESCE(:leftover_commit, leftover_commit), \
                   result_commit = COALESCE(:result_commit, result_commit), \
                   result_uncommitted = COALESCE(:result_uncommitted, result_uncommitted), \
                   loaded = COALESCE(:loaded, loaded), \
                   last_event_id = COALESCE(:last_event_id, last_event_id) \
                 WHERE id = :id",
            )?
            .execute(named_params! {
                ":id": worker_id,
                ":state": state,
                ":failure_reason": failure.map(|f| f.reason),
                ":failure_message": failure.and_then(|f| f.message.as_deref()),
                ":model": patch.model,
                ":pid": patch.pid,
                ":session_id": patch.session_id,
                ":exit_code": patch.exit_code,
                ":exit_signal": patch.exit_signal,
                ":started_at": patch.started_at,
                ":ended_at": patch.ended_at,
                ":cancel_requested_at": patch.cancel_requested_at,
                ":usage_input": usage.map(|u| u.input),
                ":usage_output": usage.map(|u| u.output),
                ":usage_cache_read": usage.map(|u| u.cache_read),
                ":usage_cache_write": usage.map(|u| u.cache_write),
                ":usage_final": patch.usage_final,
                ":cost_usd": patch.cost_usd,
                ":cost_final": patch.cost_final,
                ":last_step": json(patch.last_step.as_ref())?,
                ":denials": json(patch.denials.as_ref())?,
                ":changed_files": json(patch.changed_files.as_ref())?,
                ":hints": json(patch.hints.as_ref())?,
                ":attempt": patch.attempt,
                ":base_commit": patch.base_commit,
                ":cancel_by": patch.cancel_by,
                ":cancel_message": patch.cancel_message,
                ":waiting_question_set": patch.waiting_question_id.is_some(),
                ":waiting_question_id": patch.waiting_question_id.flatten(),
                ":waiting_since_set": patch.waiting_since.is_some(),
                ":waiting_since": patch.waiting_since.flatten(),
                ":leftover_commit": patch.leftover_commit,
                ":result_commit": patch.result_commit,
                ":result_uncommitted": patch.result_uncommitted,
                ":loaded": json(patch.loaded.as_ref())?,
                ":last_event_id": last_event_id,
            })?;
        batch.note_worker(worker_id);
        Ok(())
    }

    fn create_orchestration(
        &mut self,
        orchestration: &OrchestrationInsert,
        tasks: &[TaskRow],
        workers: &[WorkerInsert],
        batch: &mut BatchState,
    ) -> Result<u64, WriteError> {
        self.insert_orchestration(orchestration, batch)?;
        for task in tasks {
            self.insert_task(task, batch)?;
        }
        let ts = unix_millis();
        let mut last = 0;
        for worker in workers {
            last = self.insert_worker(worker, ts, batch)?;
        }
        if last > 0 {
            self.conn.execute(
                "UPDATE orchestrations SET last_event_id = ?2 WHERE id = ?1",
                params![orchestration.id, last],
            )?;
        }
        Ok(last)
    }

    fn set_preference(&mut self, key: &str, value: &str) -> Result<(), WriteError> {
        self.conn.execute(
            "INSERT INTO preferences (key, value, updated_at) VALUES (?1, ?2, ?3) \
             ON CONFLICT (key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            params![key, value, unix_millis()],
        )?;
        Ok(())
    }

    fn insert_first_commit(&mut self, row: &FirstCommitRow) -> Result<(), WriteError> {
        self.conn.execute(
            "INSERT INTO first_commits (id, folder, commit_id, branch, files, made_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6) ON CONFLICT (folder, commit_id) DO NOTHING",
            params![
                row.id,
                row.folder,
                row.commit_id,
                row.branch,
                row.files,
                row.made_at
            ],
        )?;
        Ok(())
    }

    /// Gives the note to the orchestration unless another one has it. Zero rows changed (the
    /// note is claimed, or gone) is not an error.
    fn claim_first_commit(
        &mut self,
        id: FirstCommitId,
        orchestration_id: OrchestrationId,
    ) -> Result<(), WriteError> {
        self.conn.execute(
            "UPDATE first_commits SET orchestration_id = ?2, claimed_at = ?3 \
             WHERE id = ?1 AND orchestration_id IS NULL",
            params![id, orchestration_id, unix_millis()],
        )?;
        Ok(())
    }

    fn insert_orchestration(
        &mut self,
        orchestration: &OrchestrationInsert,
        batch: &mut BatchState,
    ) -> Result<(), WriteError> {
        let leader = orchestration.leader.as_ref();
        self.conn.execute(
            "INSERT INTO orchestrations (id, short_id, goal, repo_path, base_commit, base_ref, \
               dirty_at_start, provider, model, concurrency, permission_mode, allowed_commands, \
               created_at, mode, phase, leader_provider, leader_model, orchestration_branch, \
               orchestration_worktree, orchestration_tip, allow_git_remotes, workers_config, \
               leader_config) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, \
               ?18, ?19, ?20, ?21, ?22, ?23)",
            params![
                orchestration.id,
                orchestration.short_id,
                orchestration.goal,
                orchestration.repo_path,
                orchestration.base_commit,
                orchestration.base_ref,
                orchestration.dirty_at_start,
                orchestration.provider,
                orchestration.model,
                orchestration.concurrency,
                orchestration.permission_mode,
                serde_json::to_string(&orchestration.allowed_commands)?,
                orchestration.created_at,
                if leader.is_some() { "leader" } else { "manual" },
                leader.map(|_| "planning"),
                leader.map(|l| l.leader_provider.as_str()),
                leader.and_then(|l| l.leader_model.as_deref()),
                leader.map(|l| l.orchestration_branch.as_str()),
                leader.map(|l| l.orchestration_worktree.as_str()),
                leader.map(|l| l.orchestration_tip.as_str()),
                orchestration.allow_git_remotes,
                source_text(orchestration.workers_config),
                orchestration.leader_config.map(source_text),
            ],
        )?;
        batch.note_orchestration(orchestration.id);
        Ok(())
    }

    fn insert_task(&mut self, task: &TaskRow, batch: &mut BatchState) -> Result<(), WriteError> {
        self.conn.execute(
            "INSERT INTO tasks (id, orchestration_id, ref, position, title, slug, brief, provider, \
               model, depends_on, added_in_version, changed_in_version, removed_in_version, \
               accepted_worker_id, accepted_at, accept_commit, conflict) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
            params![
                task.id,
                task.orchestration_id,
                task.reference,
                task.position,
                task.title,
                task.slug,
                task.brief,
                task.provider,
                task.model,
                serde_json::to_string(&task.depends_on)?,
                task.added_in_version,
                task.changed_in_version,
                task.removed_in_version,
                task.accepted_worker_id,
                task.accepted_at,
                task.accept_commit,
                json(task.conflict.as_ref())?,
            ],
        )?;
        batch.note_task(task.id);
        Ok(())
    }

    /// Inserts a worker row in its first state (`queued`, or `starting` for the leader) with the
    /// `state_changed` entry that says so. Returns the entry id.
    fn insert_worker(
        &mut self,
        worker: &WorkerInsert,
        ts: u64,
        batch: &mut BatchState,
    ) -> Result<u64, WriteError> {
        let state = WorkerState::initial(worker.role);
        self.conn.execute(
            "INSERT INTO workers (id, orchestration_id, task_id, provider, model, state, branch, \
               worktree_path, created_at, role, attempt, base_commit) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                worker.id,
                worker.orchestration_id,
                worker.task_id,
                worker.provider,
                worker.model,
                state,
                worker.branch,
                worker.worktree_path,
                worker.created_at,
                worker.role,
                worker.attempt,
                worker.base_commit,
            ],
        )?;
        let last = self.insert_entry(
            worker.id,
            None,
            ts,
            EntryBody::Runner {
                record: RunnerRecord::StateChanged {
                    state,
                    reason: None,
                    message: None,
                },
            },
            batch,
        )?;
        self.set_last_event(worker.id, last, batch)?;
        Ok(last)
    }

    /// Sets only `last_event_id` on a worker row (a row change with no column patch).
    fn set_last_event(
        &mut self,
        worker_id: WorkerId,
        id: u64,
        batch: &mut BatchState,
    ) -> Result<(), WriteError> {
        self.conn.execute(
            "UPDATE workers SET last_event_id = ?2 WHERE id = ?1",
            params![worker_id, id],
        )?;
        batch.note_worker(worker_id);
        Ok(())
    }

    fn transition(
        &mut self,
        worker_id: WorkerId,
        to: WorkerState,
        reason: Option<StateReason>,
        message: Option<String>,
        mut patch: WorkerPatch,
        batch: &mut BatchState,
    ) -> Result<u64, WriteError> {
        let current: Option<(WorkerState, WorkerRole)> = self
            .conn
            .query_row(
                "SELECT state, role FROM workers WHERE id = ?1",
                [worker_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let (from, role) = current.ok_or(WriteError::UnknownWorker(worker_id))?;
        check_transition(role, from, to)?;

        if patch.failure.is_none()
            && let Some(StateReason::Failure(reason)) = reason
        {
            patch.failure = Some(WorkerFailure {
                reason,
                message: message.clone(),
            });
        }
        if let Some(StateReason::Cancel(by)) = reason {
            patch.cancel_by.get_or_insert(by);
            if patch.cancel_message.is_none() {
                patch.cancel_message.clone_from(&message);
            }
        }
        if from == WorkerState::Waiting && to != WorkerState::Waiting {
            // Whoever stops waiting, a worker that is not blocked in a question points at none.
            patch.waiting_question_id.get_or_insert(None);
            patch.waiting_since.get_or_insert(None);
        }
        let ts = unix_millis();
        let id = self.insert_entry(
            worker_id,
            None,
            ts,
            EntryBody::Runner {
                record: RunnerRecord::StateChanged {
                    state: to,
                    reason,
                    message,
                },
            },
            batch,
        )?;
        self.update_worker(worker_id, Some(to), &patch, Some(id), batch)?;

        if to.is_final(role) {
            let orchestration_id = self.counters(worker_id)?.orchestration_id;
            self.finish_orchestration_if_done(orchestration_id, ts, id, batch)?;
        }
        Ok(id)
    }

    /// Sets `finished_at` once the last worker of a manual orchestration reached a final state.
    /// A leader orchestration finishes through its `phase` instead.
    fn finish_orchestration_if_done(
        &mut self,
        orchestration_id: OrchestrationId,
        ts: u64,
        event_id: u64,
        batch: &mut BatchState,
    ) -> Result<(), WriteError> {
        let active: u64 = self.conn.query_row(
            "SELECT COUNT(*) FROM workers WHERE orchestration_id = ?1 \
             AND state IN ('queued', 'starting', 'running', 'waiting', 'idle')",
            [orchestration_id],
            |row| row.get(0),
        )?;
        if active > 0 {
            return Ok(());
        }
        let changed = self.conn.execute(
            "UPDATE orchestrations SET finished_at = ?2, last_event_id = ?3 \
             WHERE id = ?1 AND finished_at IS NULL AND mode = 'manual'",
            params![orchestration_id, ts, event_id],
        )?;
        if changed > 0 {
            batch.note_orchestration(orchestration_id);
        }
        Ok(())
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "mirrors the fields of WriteMsg::Line"
    )]
    fn line(
        &mut self,
        worker_id: WorkerId,
        received_at: u64,
        bytes: &[u8],
        truncated: bool,
        outcome: LineOutcome,
        patch: &WorkerPatch,
        batch: &mut BatchState,
    ) -> Result<(), WriteError> {
        let counters = self.counters(worker_id)?;
        counters.line_seq += 1;
        let line_seq = counters.line_seq;
        self.conn
            .prepare_cached(
                "INSERT INTO raw_lines (worker_id, line_seq, received_at, bytes, truncated) \
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?
            .execute(params![worker_id, line_seq, received_at, bytes, truncated])?;

        let bodies = match outcome {
            LineOutcome::Events(events) => events
                .into_iter()
                .map(|event| EntryBody::Agent { event })
                .collect(),
            LineOutcome::ParseError(message) => vec![EntryBody::Runner {
                record: RunnerRecord::ParseError { message },
            }],
        };
        let mut last = None;
        for body in bodies {
            last = Some(self.insert_entry(worker_id, Some(line_seq), received_at, body, batch)?);
        }
        match last {
            Some(entry_id) => self.update_worker(worker_id, None, patch, Some(entry_id), batch),
            None => {
                // Every row change must come with a log entry (spec 1, "Rules that hold
                // everywhere"), or a client catching up from a cursor would miss it. A line
                // that produced no event cannot carry one, so its patch is dropped. The runner
                // derives patches from events, so this only happens through a bug.
                if !patch.is_empty() {
                    tracing::warn!(%worker_id, line_seq, "dropped a row patch sent with a line that produced no event");
                }
                Ok(())
            }
        }
    }

    fn record(
        &mut self,
        worker_id: WorkerId,
        record: RunnerRecord,
        patch: &WorkerPatch,
        batch: &mut BatchState,
    ) -> Result<u64, WriteError> {
        let id = self.insert_entry(
            worker_id,
            None,
            unix_millis(),
            EntryBody::Runner { record },
            batch,
        )?;
        self.update_worker(worker_id, None, patch, Some(id), batch)?;
        Ok(id)
    }

    /// Restart recovery, database part (spec 4.7 and 5.6). Every row with a process or a pending
    /// start becomes `interrupted(app_closed)`, except a leader that was idle while nothing else
    /// was active: it becomes `dormant` and nothing is lost (lazy resume wakes it). Checks still
    /// running become `interrupted`, and the questions that interrupted workers were blocked on
    /// are closed. Returns every recovered worker row, leader included, so recovery can look for
    /// leftover processes.
    fn recover(&mut self, batch: &mut BatchState) -> Result<Vec<WorkerId>, WriteError> {
        struct Active {
            id: WorkerId,
            orchestration_id: OrchestrationId,
            role: WorkerRole,
            state: WorkerState,
        }
        let rows = self
            .conn
            .prepare_cached(
                "SELECT id, orchestration_id, role, state FROM workers \
                 WHERE state IN ('queued', 'starting', 'running', 'waiting', 'idle') ORDER BY rowid",
            )?
            .query_map([], |row| {
                Ok(Active {
                    id: row.get(0)?,
                    orchestration_id: row.get(1)?,
                    role: row.get(2)?,
                    state: row.get(3)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let running_checks = self
            .conn
            .prepare_cached(
                "SELECT id, orchestration_id FROM checks WHERE state = 'running' ORDER BY rowid",
            )?
            .query_map([], |row| {
                Ok((row.get::<_, CheckId>(0)?, row.get::<_, OrchestrationId>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;

        // Decided before anything changes: a leader is only idle-and-alone if no worker of its
        // orchestration and no check is active.
        let busy = |orchestration_id: OrchestrationId| {
            rows.iter().any(|row| {
                row.orchestration_id == orchestration_id && row.role == WorkerRole::Worker
            }) || running_checks
                .iter()
                .any(|(_, check_orchestration)| *check_orchestration == orchestration_id)
        };
        let ts = unix_millis();
        for row in &rows {
            let dormant = row.role == WorkerRole::Leader
                && row.state == WorkerState::Idle
                && !busy(row.orchestration_id);
            let patch = WorkerPatch {
                ended_at: Some(ts),
                ..WorkerPatch::default()
            };
            let (to, reason) = if dormant {
                (WorkerState::Dormant, None)
            } else {
                (
                    WorkerState::Interrupted,
                    Some(StateReason::Interrupt(InterruptReason::AppClosed)),
                )
            };
            self.transition(row.id, to, reason, None, patch, batch)?;
        }

        for (check_id, orchestration_id) in running_checks {
            let leader: WorkerId = self.conn.query_row(
                "SELECT id FROM workers WHERE orchestration_id = ?1 AND role = 'leader'",
                [orchestration_id],
                |row| row.get(0),
            )?;
            let entry = self.insert_entry(
                leader,
                None,
                ts,
                EntryBody::Orchestrator {
                    record: OrchestratorRecord::CheckInterrupted { check_id },
                },
                batch,
            )?;
            self.conn.execute(
                "UPDATE checks SET state = 'interrupted', ended_at = ?2, last_event_id = ?3 WHERE id = ?1",
                params![check_id, ts, entry],
            )?;
            batch.note_check(check_id);
        }

        // Interrupted workers will never receive an answer; the user's own questions (asked by
        // the leader) stay open for the resumed leader.
        let stale = self
            .conn
            .prepare_cached(
                "SELECT q.id, q.asked_by_worker_id FROM questions q \
                 JOIN workers w ON w.id = q.asked_by_worker_id \
                 WHERE q.state = 'open' AND w.role = 'worker' AND w.state = 'interrupted' \
                 ORDER BY q.rowid",
            )?
            .query_map([], |row| {
                Ok((row.get::<_, QuestionId>(0)?, row.get::<_, WorkerId>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        for (question_id, asker) in stale {
            let entry = self.insert_entry(
                asker,
                None,
                ts,
                EntryBody::Orchestrator {
                    record: OrchestratorRecord::QuestionClosed {
                        question_id,
                        reason: "worker_ended".to_owned(),
                    },
                },
                batch,
            )?;
            self.conn.execute(
                "UPDATE questions SET state = 'closed', close_reason = 'worker_ended', \
                   last_event_id = ?2 WHERE id = ?1",
                params![question_id, entry],
            )?;
            batch.note_question(question_id);
        }
        Ok(rows.into_iter().map(|row| row.id).collect())
    }
}

fn reread<K, T>(
    keys: &[K],
    what: &str,
    mut read: impl FnMut(&K) -> rusqlite::Result<Option<T>>,
) -> Vec<T> {
    keys.iter()
        .filter_map(|key| match read(key) {
            Ok(row) => row,
            Err(error) => {
                tracing::error!(%error, "re-reading {what} row failed");
                None
            }
        })
        .collect()
}

/// Queues the ack for a message result. Returns true when the message failed.
fn finish<T: Send + 'static>(
    result: Result<T, WriteError>,
    ack: Option<Ack<T>>,
    batch: &mut BatchState,
) -> bool {
    let failed = result.is_err();
    if let Err(error) = &result {
        tracing::error!(%error, "write message rejected");
    }
    if let Some(ack) = ack {
        batch.deferred.push(defer(ack, result));
    }
    failed
}

fn json<T: Serialize + ?Sized>(value: Option<&T>) -> Result<Option<String>, serde_json::Error> {
    value.map(serde_json::to_string).transpose()
}
