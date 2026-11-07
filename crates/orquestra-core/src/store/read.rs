//! Read queries over a plain `&Connection`: the writer uses them on its own connection to
//! re-read rows after a commit, readers use them on a read-only one. Async wrappers come with
//! the API.

use rusqlite::types::Type;
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::de::DeserializeOwned;

use super::rows::{OrchestrationRow, RawLine, TaskRow, WorkerFailure, WorkerRow};
use crate::event::TokenUsage;
use crate::id::{OrchestrationId, WorkerId};
use crate::log::{EntryBody, LogEntry};
use crate::state::WorkerFailureReason;

const WORKER_COLUMNS: &str = "id, orchestration_id, task_id, provider, model, state, \
    failure_reason, failure_message, branch, worktree_path, pid, session_id, exit_code, \
    exit_signal, started_at, ended_at, cancel_requested_at, usage_input, usage_output, \
    usage_cache_read, usage_cache_write, usage_final, cost_usd, cost_final, last_step, denials, \
    changed_files, hints, created_at, last_event_id";

const ORCHESTRATION_COLUMNS: &str = "id, short_id, goal, repo_path, base_commit, base_ref, \
    dirty_at_start, provider, model, concurrency, permission_mode, allowed_commands, \
    created_at, finished_at, last_event_id";

const EVENT_COLUMNS: &str =
    "id, orchestration_id, worker_id, seq, ts, raw_line_seq, source, kind, payload";

fn json_column<T: DeserializeOwned>(row: &Row<'_>, index: usize) -> rusqlite::Result<T> {
    let text: String = row.get(index)?;
    serde_json::from_str(&text).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(index, Type::Text, Box::new(error))
    })
}

fn optional_json_column<T: DeserializeOwned>(
    row: &Row<'_>,
    index: usize,
) -> rusqlite::Result<Option<T>> {
    let text: Option<String> = row.get(index)?;
    text.map(|text| {
        serde_json::from_str(&text).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(index, Type::Text, Box::new(error))
        })
    })
    .transpose()
}

fn worker_from_row(row: &Row<'_>) -> rusqlite::Result<WorkerRow> {
    let reason: Option<WorkerFailureReason> = row.get(6)?;
    let message = row.get(7)?;
    Ok(WorkerRow {
        id: row.get(0)?,
        orchestration_id: row.get(1)?,
        task_id: row.get(2)?,
        provider: row.get(3)?,
        model: row.get(4)?,
        state: row.get(5)?,
        failure: reason.map(|reason| WorkerFailure { reason, message }),
        branch: row.get(8)?,
        worktree_path: row.get(9)?,
        pid: row.get(10)?,
        session_id: row.get(11)?,
        exit_code: row.get(12)?,
        exit_signal: row.get(13)?,
        started_at: row.get(14)?,
        ended_at: row.get(15)?,
        cancel_requested_at: row.get(16)?,
        usage: TokenUsage {
            input: row.get(17)?,
            output: row.get(18)?,
            cache_read: row.get(19)?,
            cache_write: row.get(20)?,
        },
        usage_final: row.get(21)?,
        cost_usd: row.get(22)?,
        cost_final: row.get(23)?,
        last_step: optional_json_column(row, 24)?,
        denials: json_column(row, 25)?,
        changed_files: optional_json_column(row, 26)?,
        hints: json_column(row, 27)?,
        created_at: row.get(28)?,
        last_event_id: row.get(29)?,
    })
}

fn orchestration_from_row(row: &Row<'_>) -> rusqlite::Result<OrchestrationRow> {
    Ok(OrchestrationRow {
        id: row.get(0)?,
        short_id: row.get(1)?,
        goal: row.get(2)?,
        repo_path: row.get(3)?,
        base_commit: row.get(4)?,
        base_ref: row.get(5)?,
        dirty_at_start: row.get(6)?,
        provider: row.get(7)?,
        model: row.get(8)?,
        concurrency: row.get(9)?,
        permission_mode: row.get(10)?,
        allowed_commands: json_column(row, 11)?,
        created_at: row.get(12)?,
        finished_at: row.get(13)?,
        last_event_id: row.get(14)?,
    })
}

fn entry_from_row(row: &Row<'_>) -> rusqlite::Result<LogEntry> {
    let source: String = row.get(6)?;
    let payload: String = row.get(8)?;
    let invalid = |error: Box<dyn std::error::Error + Send + Sync>| {
        rusqlite::Error::FromSqlConversionFailure(8, Type::Text, error)
    };
    let body = match source.as_str() {
        "agent" => EntryBody::Agent {
            event: serde_json::from_str(&payload).map_err(|error| invalid(Box::new(error)))?,
        },
        "runner" => EntryBody::Runner {
            record: serde_json::from_str(&payload).map_err(|error| invalid(Box::new(error)))?,
        },
        other => return Err(invalid(format!("unknown entry source: {other}").into())),
    };
    Ok(LogEntry {
        id: row.get(0)?,
        orchestration_id: row.get(1)?,
        worker_id: row.get(2)?,
        seq: row.get(3)?,
        ts: row.get(4)?,
        raw_line_seq: row.get(5)?,
        body,
    })
}

/// One worker row.
pub(crate) fn worker(conn: &Connection, id: WorkerId) -> rusqlite::Result<Option<WorkerRow>> {
    conn.prepare_cached(&format!(
        "SELECT {WORKER_COLUMNS} FROM workers WHERE id = ?1"
    ))?
    .query_row([id], worker_from_row)
    .optional()
}

/// The workers of an orchestration, in creation order.
pub(crate) fn workers_of(
    conn: &Connection,
    orchestration_id: OrchestrationId,
) -> rusqlite::Result<Vec<WorkerRow>> {
    conn.prepare_cached(&format!(
        "SELECT {WORKER_COLUMNS} FROM workers WHERE orchestration_id = ?1 ORDER BY rowid"
    ))?
    .query_map([orchestration_id], worker_from_row)?
    .collect()
}

/// One orchestration row.
pub(crate) fn orchestration(
    conn: &Connection,
    id: OrchestrationId,
) -> rusqlite::Result<Option<OrchestrationRow>> {
    conn.prepare_cached(&format!(
        "SELECT {ORCHESTRATION_COLUMNS} FROM orchestrations WHERE id = ?1"
    ))?
    .query_row([id], orchestration_from_row)
    .optional()
}

/// The tasks of an orchestration, in the order the user wrote them.
pub(crate) fn tasks(
    conn: &Connection,
    orchestration_id: OrchestrationId,
) -> rusqlite::Result<Vec<TaskRow>> {
    conn.prepare_cached(
        "SELECT id, orchestration_id, position, title, slug, brief FROM tasks \
         WHERE orchestration_id = ?1 ORDER BY position",
    )?
    .query_map([orchestration_id], |row| {
        Ok(TaskRow {
            id: row.get(0)?,
            orchestration_id: row.get(1)?,
            position: row.get(2)?,
            title: row.get(3)?,
            slug: row.get(4)?,
            brief: row.get(5)?,
        })
    })?
    .collect()
}

/// A page of a worker's log: `seq > after_seq`, ascending, at most `limit` entries.
pub(crate) fn worker_log_page(
    conn: &Connection,
    worker_id: WorkerId,
    after_seq: u64,
    limit: u32,
) -> rusqlite::Result<Vec<LogEntry>> {
    conn.prepare_cached(&format!(
        "SELECT {EVENT_COLUMNS} FROM events WHERE worker_id = ?1 AND seq > ?2 \
         ORDER BY seq LIMIT ?3"
    ))?
    .query_map(params![worker_id, after_seq, limit], entry_from_row)?
    .collect()
}

/// A page of a worker's raw stdout lines: `line_seq > after_line_seq`, ascending.
pub(crate) fn raw_lines_page(
    conn: &Connection,
    worker_id: WorkerId,
    after_line_seq: u64,
    limit: u32,
) -> rusqlite::Result<Vec<RawLine>> {
    conn.prepare_cached(
        "SELECT worker_id, line_seq, received_at, bytes, truncated FROM raw_lines \
         WHERE worker_id = ?1 AND line_seq > ?2 ORDER BY line_seq LIMIT ?3",
    )?
    .query_map(params![worker_id, after_line_seq, limit], |row| {
        Ok(RawLine {
            worker_id: row.get(0)?,
            line_seq: row.get(1)?,
            received_at: row.get(2)?,
            bytes: row.get(3)?,
            truncated: row.get(4)?,
        })
    })?
    .collect()
}

/// Entries with `id > after_id` in commit order, optionally limited to one orchestration.
pub(crate) fn entries_after(
    conn: &Connection,
    after_id: u64,
    orchestration_id: Option<OrchestrationId>,
    limit: u32,
) -> rusqlite::Result<Vec<LogEntry>> {
    match orchestration_id {
        Some(orchestration_id) => conn
            .prepare_cached(&format!(
                "SELECT {EVENT_COLUMNS} FROM events WHERE orchestration_id = ?1 AND id > ?2 \
                 ORDER BY id LIMIT ?3"
            ))?
            .query_map(params![orchestration_id, after_id, limit], entry_from_row)?
            .collect(),
        None => conn
            .prepare_cached(&format!(
                "SELECT {EVENT_COLUMNS} FROM events WHERE id > ?1 ORDER BY id LIMIT ?2"
            ))?
            .query_map(params![after_id, limit], entry_from_row)?
            .collect(),
    }
}

/// The id of the newest log entry, or 0 for an empty log.
pub(crate) fn max_event_id(conn: &Connection) -> rusqlite::Result<u64> {
    conn.query_row("SELECT COALESCE(MAX(id), 0) FROM events", [], |row| {
        row.get(0)
    })
}
