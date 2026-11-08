//! The writer thread: the only owner of the write connection (spec 4.1 and 4.2).
//!
//! Producers send [`WriteMsg`]s over a bounded channel. The thread gathers them into batches,
//! assigns `line_seq`, per-worker `seq` and the global event id, commits one transaction per
//! batch, re-reads the rows the batch changed, publishes one [`CommittedBatch`] and then
//! answers the acks (so an ack means "committed and published").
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

use super::rows::{OrchestrationInsert, TaskRow, WorkerFailure, WorkerInsert, WorkerPatch};
use super::{CommittedBatch, read, unix_millis};
use crate::event::AgentEvent;
use crate::id::{OrchestrationId, WorkerId};
use crate::log::{EntryBody, LogEntry, RunnerRecord};
use crate::state::{
    InterruptReason, InvalidTransition, StateReason, WorkerState, check_transition,
};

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
            Self::Line { .. } => false,
            Self::CreateOrchestration { .. }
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
    deferred: Vec<Deferred>,
}

impl BatchState {
    fn note_worker(&mut self, id: WorkerId) {
        if !self.workers.contains(&id) {
            self.workers.push(id);
        }
    }

    fn note_orchestration(&mut self, id: OrchestrationId) {
        if !self.orchestrations.contains(&id) {
            self.orchestrations.push(id);
        }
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
        .name("orquestra-writer".into())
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
            batch.entries.clear();
            batch.workers.clear();
            batch.orchestrations.clear();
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

        if let Some(last) = batch.entries.last() {
            self.cursor = last.id;
        }
        if !(batch.entries.is_empty() && workers.is_empty() && orchestrations.is_empty()) {
            // No receivers is fine: nobody is subscribed yet.
            let _ = self.events.send(Arc::new(CommittedBatch {
                cursor: self.cursor,
                entries: batch.entries,
                workers,
                orchestrations,
            }));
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
            let entries_before = batch.entries.len();
            let workers_before = batch.workers.len();
            let orchestrations_before = batch.orchestrations.len();
            self.conn.execute_batch("SAVEPOINT msg")?;
            if self.handle(msg, batch) {
                self.conn.execute_batch("ROLLBACK TO msg")?;
                batch.entries.truncate(entries_before);
                batch.workers.truncate(workers_before);
                batch.orchestrations.truncate(orchestrations_before);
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
        self.conn.execute(
            "INSERT INTO orchestrations (id, short_id, goal, repo_path, base_commit, base_ref, \
               dirty_at_start, provider, model, concurrency, permission_mode, allowed_commands, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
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
            ],
        )?;
        batch.note_orchestration(orchestration.id);
        for task in tasks {
            self.conn.execute(
                "INSERT INTO tasks (id, orchestration_id, position, title, slug, brief) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    task.id,
                    task.orchestration_id,
                    task.position,
                    task.title,
                    task.slug,
                    task.brief
                ],
            )?;
        }
        let ts = unix_millis();
        let mut last = 0;
        for worker in workers {
            self.conn.execute(
                "INSERT INTO workers (id, orchestration_id, task_id, provider, model, state, branch, \
                   worktree_path, created_at) VALUES (?1, ?2, ?3, ?4, ?5, 'queued', ?6, ?7, ?8)",
                params![
                    worker.id,
                    worker.orchestration_id,
                    worker.task_id,
                    worker.provider,
                    worker.model,
                    worker.branch,
                    worker.worktree_path,
                    worker.created_at,
                ],
            )?;
            last = self.insert_entry(
                worker.id,
                None,
                ts,
                EntryBody::Runner {
                    record: RunnerRecord::StateChanged {
                        state: WorkerState::Queued,
                        reason: None,
                        message: None,
                    },
                },
                batch,
            )?;
            self.set_last_event(worker.id, last, batch)?;
        }
        if last > 0 {
            self.conn.execute(
                "UPDATE orchestrations SET last_event_id = ?2 WHERE id = ?1",
                params![orchestration.id, last],
            )?;
        }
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
        let from: Option<WorkerState> = self
            .conn
            .query_row(
                "SELECT state FROM workers WHERE id = ?1",
                [worker_id],
                |row| row.get(0),
            )
            .optional()?;
        let from = from.ok_or(WriteError::UnknownWorker(worker_id))?;
        check_transition(from, to)?;

        if patch.failure.is_none()
            && let Some(StateReason::Failure(reason)) = reason
        {
            patch.failure = Some(WorkerFailure {
                reason,
                message: message.clone(),
            });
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

        if to.is_final() {
            let orchestration_id = self.counters(worker_id)?.orchestration_id;
            self.finish_orchestration_if_done(orchestration_id, ts, id, batch)?;
        }
        Ok(id)
    }

    /// Sets `finished_at` once the last worker of an orchestration reached a final state.
    fn finish_orchestration_if_done(
        &mut self,
        orchestration_id: OrchestrationId,
        ts: u64,
        event_id: u64,
        batch: &mut BatchState,
    ) -> Result<(), WriteError> {
        let active: u64 = self.conn.query_row(
            "SELECT COUNT(*) FROM workers WHERE orchestration_id = ?1 \
             AND state IN ('queued', 'starting', 'running')",
            [orchestration_id],
            |row| row.get(0),
        )?;
        if active > 0 {
            return Ok(());
        }
        let changed = self.conn.execute(
            "UPDATE orchestrations SET finished_at = ?2, last_event_id = ?3 \
             WHERE id = ?1 AND finished_at IS NULL",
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

    fn recover(&mut self, batch: &mut BatchState) -> Result<Vec<WorkerId>, WriteError> {
        let ids = self
            .conn
            .prepare_cached(
                "SELECT id FROM workers WHERE state IN ('queued', 'starting', 'running') ORDER BY rowid",
            )?
            .query_map([], |row| row.get::<_, WorkerId>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        for id in &ids {
            let patch = WorkerPatch {
                ended_at: Some(unix_millis()),
                ..WorkerPatch::default()
            };
            self.transition(
                *id,
                WorkerState::Interrupted,
                Some(StateReason::Interrupt(InterruptReason::AppClosed)),
                None,
                patch,
                batch,
            )?;
        }
        Ok(ids)
    }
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
