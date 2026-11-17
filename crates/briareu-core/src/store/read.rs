//! Read queries over a plain `&Connection`: the writer uses them on its own connection to
//! re-read rows after a commit, readers use them on a read-only one. Async wrappers come with
//! the API.

use rusqlite::types::Type;
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::de::DeserializeOwned;

use super::rows::{
    AGENT_DEFAULTS_KEY, AgentDefaults, ApplyRow, CheckRow, FirstCommitRow, InboxRow, NoticeKind,
    NoticeRow, OrchestrationRow, PlanVersionRow, QuestionRow, RawLine, SummaryRow, TaskRow,
    WorkerFailure, WorkerRow,
};
use crate::adapter::ConfigSource;
use crate::event::TokenUsage;
use crate::id::{
    ApplyId, CheckId, FirstCommitId, InboxId, NoticeId, OrchestrationId, QuestionId, SummaryId,
    TaskId, WorkerId,
};
use crate::log::{EntryBody, LogEntry};
use crate::state::WorkerFailureReason;

const WORKER_COLUMNS: &str = "id, orchestration_id, task_id, provider, model, state, \
    failure_reason, failure_message, branch, worktree_path, pid, session_id, exit_code, \
    exit_signal, started_at, ended_at, cancel_requested_at, usage_input, usage_output, \
    usage_cache_read, usage_cache_write, usage_final, cost_usd, cost_final, last_step, denials, \
    changed_files, hints, created_at, last_event_id, role, attempt, base_commit, cancel_by, \
    cancel_message, waiting_question_id, waiting_since, leftover_commit, \
    result_commit, result_uncommitted, loaded";

const ORCHESTRATION_COLUMNS: &str = "id, short_id, goal, repo_path, base_commit, base_ref, \
    dirty_at_start, provider, model, concurrency, permission_mode, allowed_commands, \
    created_at, finished_at, last_event_id, mode, phase, leader_provider, leader_model, \
    orchestration_branch, orchestration_worktree, orchestration_tip, current_plan_version, \
    pending_plan_version, cleanup, merged_at, merge_commit, allow_git_remotes, \
    workers_config, leader_config";

const TASK_COLUMNS: &str = "id, orchestration_id, ref, position, title, slug, brief, provider, \
    model, depends_on, added_in_version, changed_in_version, removed_in_version, \
    accepted_worker_id, accepted_at, accept_commit, conflict, last_event_id";

const PLAN_COLUMNS: &str = "orchestration_id, version, author, based_on, edits_version, \
    rationale, plan, status, feedback, created_at, decided_at, last_event_id";

const QUESTION_COLUMNS: &str = "id, orchestration_id, ref, asked_by_worker_id, addressed_to, \
    forwards_question_id, question, context, tool_use_id, state, answer, answered_by, \
    close_reason, created_at, answered_at, last_event_id, suggestion";

const INBOX_COLUMNS: &str = "id, orchestration_id, seq, kind, body, created_at, delivered_at, \
    delivered_run, settled_at, last_event_id";

const CHECK_COLUMNS: &str = "id, orchestration_id, ref, commands, state, results, requested_at, \
    ended_at, last_event_id";

const SUMMARY_COLUMNS: &str = "id, orchestration_id, round, plan_version, body, changed_files, \
    branch_commit, state, feedback, created_at, decided_at, last_event_id";

const APPLY_COLUMNS: &str = "id, orchestration_id, seq, source, worker_id, folder, folder_head, \
    folder_branch, from_commit, to_commit, included_uncommitted, mode, state, subtasks, files, \
    rollback, undo_report, snapshot_dir, snapshot_pruned, created_at, applied_at, undone_at, \
    last_event_id";

const NOTICE_COLUMNS: &str = "id, orchestration_id, worker_id, kind, apply_id, body, created_at, \
    dismissed_at, last_event_id";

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

/// A `workers_config` or `leader_config` text; the CHECK constraint keeps anything else out.
fn config_source(text: &str, index: usize) -> rusqlite::Result<ConfigSource> {
    match text {
        "isolated" => Ok(ConfigSource::Isolated),
        "mine" => Ok(ConfigSource::Mine),
        other => Err(rusqlite::Error::FromSqlConversionFailure(
            index,
            Type::Text,
            format!("unknown configuration source: {other}").into(),
        )),
    }
}

fn source_column(row: &Row<'_>, index: usize) -> rusqlite::Result<ConfigSource> {
    let text: String = row.get(index)?;
    config_source(&text, index)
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
        role: row.get(30)?,
        attempt: row.get(31)?,
        base_commit: row.get(32)?,
        cancel_by: row.get(33)?,
        cancel_message: row.get(34)?,
        waiting_question_id: row.get(35)?,
        waiting_since: row.get(36)?,
        leftover_commit: row.get(37)?,
        result_commit: row.get(38)?,
        result_uncommitted: row.get(39)?,
        loaded: optional_json_column(row, 40)?,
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
        mode: row.get(15)?,
        phase: row.get(16)?,
        leader_provider: row.get(17)?,
        leader_model: row.get(18)?,
        orchestration_branch: row.get(19)?,
        orchestration_worktree: row.get(20)?,
        orchestration_tip: row.get(21)?,
        current_plan_version: row.get(22)?,
        pending_plan_version: row.get(23)?,
        cleanup: optional_json_column(row, 24)?,
        merged_at: row.get(25)?,
        merge_commit: row.get(26)?,
        allow_git_remotes: row.get(27)?,
        workers_config: source_column(row, 28)?,
        leader_config: row
            .get::<_, Option<String>>(29)?
            .map(|text| config_source(&text, 29))
            .transpose()?,
    })
}

fn task_from_row(row: &Row<'_>) -> rusqlite::Result<TaskRow> {
    Ok(TaskRow {
        id: row.get(0)?,
        orchestration_id: row.get(1)?,
        reference: row.get(2)?,
        position: row.get(3)?,
        title: row.get(4)?,
        slug: row.get(5)?,
        brief: row.get(6)?,
        provider: row.get(7)?,
        model: row.get(8)?,
        depends_on: json_column(row, 9)?,
        added_in_version: row.get(10)?,
        changed_in_version: row.get(11)?,
        removed_in_version: row.get(12)?,
        accepted_worker_id: row.get(13)?,
        accepted_at: row.get(14)?,
        accept_commit: row.get(15)?,
        conflict: optional_json_column(row, 16)?,
        last_event_id: row.get(17)?,
    })
}

fn plan_from_row(row: &Row<'_>) -> rusqlite::Result<PlanVersionRow> {
    Ok(PlanVersionRow {
        orchestration_id: row.get(0)?,
        version: row.get(1)?,
        author: row.get(2)?,
        based_on: row.get(3)?,
        edits_version: row.get(4)?,
        rationale: row.get(5)?,
        plan: json_column(row, 6)?,
        status: row.get(7)?,
        feedback: row.get(8)?,
        created_at: row.get(9)?,
        decided_at: row.get(10)?,
        last_event_id: row.get(11)?,
    })
}

fn question_from_row(row: &Row<'_>) -> rusqlite::Result<QuestionRow> {
    Ok(QuestionRow {
        id: row.get(0)?,
        orchestration_id: row.get(1)?,
        reference: row.get(2)?,
        asked_by_worker_id: row.get(3)?,
        addressed_to: row.get(4)?,
        forwards_question_id: row.get(5)?,
        question: row.get(6)?,
        context: row.get(7)?,
        tool_use_id: row.get(8)?,
        state: row.get(9)?,
        answer: row.get(10)?,
        answered_by: row.get(11)?,
        close_reason: row.get(12)?,
        created_at: row.get(13)?,
        answered_at: row.get(14)?,
        last_event_id: row.get(15)?,
        suggestion: row.get(16)?,
    })
}

fn inbox_from_row(row: &Row<'_>) -> rusqlite::Result<InboxRow> {
    Ok(InboxRow {
        id: row.get(0)?,
        orchestration_id: row.get(1)?,
        seq: row.get(2)?,
        kind: row.get(3)?,
        body: json_column(row, 4)?,
        created_at: row.get(5)?,
        delivered_at: row.get(6)?,
        delivered_run: row.get(7)?,
        settled_at: row.get(8)?,
        last_event_id: row.get(9)?,
    })
}

fn check_from_row(row: &Row<'_>) -> rusqlite::Result<CheckRow> {
    Ok(CheckRow {
        id: row.get(0)?,
        orchestration_id: row.get(1)?,
        reference: row.get(2)?,
        commands: json_column(row, 3)?,
        state: row.get(4)?,
        results: json_column(row, 5)?,
        requested_at: row.get(6)?,
        ended_at: row.get(7)?,
        last_event_id: row.get(8)?,
    })
}

fn summary_from_row(row: &Row<'_>) -> rusqlite::Result<SummaryRow> {
    Ok(SummaryRow {
        id: row.get(0)?,
        orchestration_id: row.get(1)?,
        round: row.get(2)?,
        plan_version: row.get(3)?,
        body: json_column(row, 4)?,
        changed_files: json_column(row, 5)?,
        branch_commit: row.get(6)?,
        state: row.get(7)?,
        feedback: row.get(8)?,
        created_at: row.get(9)?,
        decided_at: row.get(10)?,
        last_event_id: row.get(11)?,
    })
}

fn apply_from_row(row: &Row<'_>) -> rusqlite::Result<ApplyRow> {
    Ok(ApplyRow {
        id: row.get(0)?,
        orchestration_id: row.get(1)?,
        seq: row.get(2)?,
        source: row.get(3)?,
        worker_id: row.get(4)?,
        folder: row.get(5)?,
        folder_head: row.get(6)?,
        folder_branch: row.get(7)?,
        from_commit: row.get(8)?,
        to_commit: row.get(9)?,
        included_uncommitted: row.get(10)?,
        mode: row.get(11)?,
        state: row.get(12)?,
        subtasks: json_column(row, 13)?,
        files: json_column(row, 14)?,
        rollback: optional_json_column(row, 15)?,
        undo_report: optional_json_column(row, 16)?,
        snapshot_dir: row.get(17)?,
        snapshot_pruned: row.get(18)?,
        created_at: row.get(19)?,
        applied_at: row.get(20)?,
        undone_at: row.get(21)?,
        last_event_id: row.get(22)?,
    })
}

fn notice_from_row(row: &Row<'_>) -> rusqlite::Result<NoticeRow> {
    Ok(NoticeRow {
        id: row.get(0)?,
        orchestration_id: row.get(1)?,
        worker_id: row.get(2)?,
        kind: row.get(3)?,
        apply_id: row.get(4)?,
        body: json_column(row, 5)?,
        created_at: row.get(6)?,
        dismissed_at: row.get(7)?,
        last_event_id: row.get(8)?,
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
        "orchestrator" => EntryBody::Orchestrator {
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

/// The tasks of an orchestration, in plan order (removed subtasks included; check
/// `removed_in_version`).
pub(crate) fn tasks(
    conn: &Connection,
    orchestration_id: OrchestrationId,
) -> rusqlite::Result<Vec<TaskRow>> {
    conn.prepare_cached(&format!(
        "SELECT {TASK_COLUMNS} FROM tasks WHERE orchestration_id = ?1 ORDER BY position, rowid"
    ))?
    .query_map([orchestration_id], task_from_row)?
    .collect()
}

/// One task row.
pub(crate) fn task(conn: &Connection, id: TaskId) -> rusqlite::Result<Option<TaskRow>> {
    conn.prepare_cached(&format!("SELECT {TASK_COLUMNS} FROM tasks WHERE id = ?1"))?
        .query_row([id], task_from_row)
        .optional()
}

/// The tasks whose row changed after `after_id`.
pub(crate) fn tasks_changed_after(
    conn: &Connection,
    after_id: u64,
) -> rusqlite::Result<Vec<TaskRow>> {
    conn.prepare_cached(&format!(
        "SELECT {TASK_COLUMNS} FROM tasks WHERE last_event_id > ?1 ORDER BY last_event_id, rowid"
    ))?
    .query_map([after_id], task_from_row)?
    .collect()
}

/// The plan versions of an orchestration, oldest first.
pub(crate) fn plan_versions(
    conn: &Connection,
    orchestration_id: OrchestrationId,
) -> rusqlite::Result<Vec<PlanVersionRow>> {
    conn.prepare_cached(&format!(
        "SELECT {PLAN_COLUMNS} FROM plan_versions WHERE orchestration_id = ?1 ORDER BY version"
    ))?
    .query_map([orchestration_id], plan_from_row)?
    .collect()
}

/// One plan version.
pub(crate) fn plan_version(
    conn: &Connection,
    orchestration_id: OrchestrationId,
    version: u32,
) -> rusqlite::Result<Option<PlanVersionRow>> {
    conn.prepare_cached(&format!(
        "SELECT {PLAN_COLUMNS} FROM plan_versions WHERE orchestration_id = ?1 AND version = ?2"
    ))?
    .query_row(params![orchestration_id, version], plan_from_row)
    .optional()
}

/// The plan versions whose row changed after `after_id`.
pub(crate) fn plan_versions_changed_after(
    conn: &Connection,
    after_id: u64,
) -> rusqlite::Result<Vec<PlanVersionRow>> {
    conn.prepare_cached(&format!(
        "SELECT {PLAN_COLUMNS} FROM plan_versions WHERE last_event_id > ?1 \
         ORDER BY last_event_id, rowid"
    ))?
    .query_map([after_id], plan_from_row)?
    .collect()
}

/// The questions of an orchestration, oldest first.
pub(crate) fn questions(
    conn: &Connection,
    orchestration_id: OrchestrationId,
) -> rusqlite::Result<Vec<QuestionRow>> {
    conn.prepare_cached(&format!(
        "SELECT {QUESTION_COLUMNS} FROM questions WHERE orchestration_id = ?1 ORDER BY rowid"
    ))?
    .query_map([orchestration_id], question_from_row)?
    .collect()
}

/// One question.
pub(crate) fn question(conn: &Connection, id: QuestionId) -> rusqlite::Result<Option<QuestionRow>> {
    conn.prepare_cached(&format!(
        "SELECT {QUESTION_COLUMNS} FROM questions WHERE id = ?1"
    ))?
    .query_row([id], question_from_row)
    .optional()
}

/// The questions whose row changed after `after_id`.
pub(crate) fn questions_changed_after(
    conn: &Connection,
    after_id: u64,
) -> rusqlite::Result<Vec<QuestionRow>> {
    conn.prepare_cached(&format!(
        "SELECT {QUESTION_COLUMNS} FROM questions WHERE last_event_id > ?1 \
         ORDER BY last_event_id, rowid"
    ))?
    .query_map([after_id], question_from_row)?
    .collect()
}

/// The leader inbox of an orchestration in delivery order.
pub(crate) fn inbox(
    conn: &Connection,
    orchestration_id: OrchestrationId,
) -> rusqlite::Result<Vec<InboxRow>> {
    conn.prepare_cached(&format!(
        "SELECT {INBOX_COLUMNS} FROM leader_inbox WHERE orchestration_id = ?1 ORDER BY seq"
    ))?
    .query_map([orchestration_id], inbox_from_row)?
    .collect()
}

/// One inbox row.
pub(crate) fn inbox_row(conn: &Connection, id: InboxId) -> rusqlite::Result<Option<InboxRow>> {
    conn.prepare_cached(&format!(
        "SELECT {INBOX_COLUMNS} FROM leader_inbox WHERE id = ?1"
    ))?
    .query_row([id], inbox_from_row)
    .optional()
}

/// The inbox rows whose row changed after `after_id`.
pub(crate) fn inbox_changed_after(
    conn: &Connection,
    after_id: u64,
) -> rusqlite::Result<Vec<InboxRow>> {
    conn.prepare_cached(&format!(
        "SELECT {INBOX_COLUMNS} FROM leader_inbox WHERE last_event_id > ?1 \
         ORDER BY last_event_id, rowid"
    ))?
    .query_map([after_id], inbox_from_row)?
    .collect()
}

/// The check runs of an orchestration, oldest first.
pub(crate) fn checks(
    conn: &Connection,
    orchestration_id: OrchestrationId,
) -> rusqlite::Result<Vec<CheckRow>> {
    conn.prepare_cached(&format!(
        "SELECT {CHECK_COLUMNS} FROM checks WHERE orchestration_id = ?1 ORDER BY rowid"
    ))?
    .query_map([orchestration_id], check_from_row)?
    .collect()
}

/// One check run.
pub(crate) fn check(conn: &Connection, id: CheckId) -> rusqlite::Result<Option<CheckRow>> {
    conn.prepare_cached(&format!("SELECT {CHECK_COLUMNS} FROM checks WHERE id = ?1"))?
        .query_row([id], check_from_row)
        .optional()
}

/// The check runs whose row changed after `after_id`.
pub(crate) fn checks_changed_after(
    conn: &Connection,
    after_id: u64,
) -> rusqlite::Result<Vec<CheckRow>> {
    conn.prepare_cached(&format!(
        "SELECT {CHECK_COLUMNS} FROM checks WHERE last_event_id > ?1 \
         ORDER BY last_event_id, rowid"
    ))?
    .query_map([after_id], check_from_row)?
    .collect()
}

/// The `seq` of the leader's log entry holding the full output of each check command, by
/// `(check id, command index)`.
pub(crate) fn check_output_seqs(
    conn: &Connection,
    orchestration_id: OrchestrationId,
) -> rusqlite::Result<std::collections::HashMap<(String, u32), u64>> {
    let mut statement = conn.prepare_cached(
        "SELECT json_extract(payload, '$.check_id'), json_extract(payload, '$.index'), seq \
         FROM events WHERE orchestration_id = ?1 AND kind = 'check_command_finished'",
    )?;
    let rows = statement.query_map([orchestration_id], |row| {
        Ok((
            (row.get::<_, String>(0)?, row.get::<_, u32>(1)?),
            row.get::<_, u64>(2)?,
        ))
    })?;
    rows.collect()
}

/// The review summaries of an orchestration, by round.
pub(crate) fn summaries(
    conn: &Connection,
    orchestration_id: OrchestrationId,
) -> rusqlite::Result<Vec<SummaryRow>> {
    conn.prepare_cached(&format!(
        "SELECT {SUMMARY_COLUMNS} FROM review_summaries WHERE orchestration_id = ?1 ORDER BY round"
    ))?
    .query_map([orchestration_id], summary_from_row)?
    .collect()
}

/// One review summary.
pub(crate) fn summary(conn: &Connection, id: SummaryId) -> rusqlite::Result<Option<SummaryRow>> {
    conn.prepare_cached(&format!(
        "SELECT {SUMMARY_COLUMNS} FROM review_summaries WHERE id = ?1"
    ))?
    .query_row([id], summary_from_row)
    .optional()
}

/// The review summaries whose row changed after `after_id`.
pub(crate) fn summaries_changed_after(
    conn: &Connection,
    after_id: u64,
) -> rusqlite::Result<Vec<SummaryRow>> {
    conn.prepare_cached(&format!(
        "SELECT {SUMMARY_COLUMNS} FROM review_summaries WHERE last_event_id > ?1 \
         ORDER BY last_event_id, rowid"
    ))?
    .query_map([after_id], summary_from_row)?
    .collect()
}

/// The applies of an orchestration, oldest first (`seq`).
pub(crate) fn applies(
    conn: &Connection,
    orchestration_id: OrchestrationId,
) -> rusqlite::Result<Vec<ApplyRow>> {
    conn.prepare_cached(&format!(
        "SELECT {APPLY_COLUMNS} FROM applies WHERE orchestration_id = ?1 ORDER BY seq"
    ))?
    .query_map([orchestration_id], apply_from_row)?
    .collect()
}

/// One apply.
pub(crate) fn apply(conn: &Connection, id: ApplyId) -> rusqlite::Result<Option<ApplyRow>> {
    conn.prepare_cached(&format!(
        "SELECT {APPLY_COLUMNS} FROM applies WHERE id = ?1"
    ))?
    .query_row([id], apply_from_row)
    .optional()
}

/// The apply of an orchestration that is `applying` or `undoing`, if any.
#[cfg(test)]
pub(crate) fn apply_in_flight(
    conn: &Connection,
    orchestration_id: OrchestrationId,
) -> rusqlite::Result<Option<ApplyRow>> {
    conn.prepare_cached(&format!(
        "SELECT {APPLY_COLUMNS} FROM applies WHERE orchestration_id = ?1 \
         AND state IN ('applying', 'undoing')"
    ))?
    .query_row([orchestration_id], apply_from_row)
    .optional()
}

/// The newest apply of an orchestration that is in `state` (highest `seq`).
#[cfg(test)]
pub(crate) fn latest_apply_in_state(
    conn: &Connection,
    orchestration_id: OrchestrationId,
    state: super::rows::ApplyState,
) -> rusqlite::Result<Option<ApplyRow>> {
    conn.prepare_cached(&format!(
        "SELECT {APPLY_COLUMNS} FROM applies WHERE orchestration_id = ?1 AND state = ?2 \
         ORDER BY seq DESC LIMIT 1"
    ))?
    .query_row(params![orchestration_id, state], apply_from_row)
    .optional()
}

/// Every apply in `applying` or `undoing`, oldest first: what restart recovery finishes.
pub(crate) fn applies_in_flight(conn: &Connection) -> rusqlite::Result<Vec<ApplyRow>> {
    conn.prepare_cached(&format!(
        "SELECT {APPLY_COLUMNS} FROM applies WHERE state IN ('applying', 'undoing') \
         ORDER BY created_at, rowid"
    ))?
    .query_map([], apply_from_row)?
    .collect()
}

/// The applies whose row changed after `after_id`.
pub(crate) fn applies_changed_after(
    conn: &Connection,
    after_id: u64,
) -> rusqlite::Result<Vec<ApplyRow>> {
    conn.prepare_cached(&format!(
        "SELECT {APPLY_COLUMNS} FROM applies WHERE last_event_id > ?1 \
         ORDER BY last_event_id, rowid"
    ))?
    .query_map([after_id], apply_from_row)?
    .collect()
}

/// The notices of an orchestration, oldest first.
pub(crate) fn notices(
    conn: &Connection,
    orchestration_id: OrchestrationId,
) -> rusqlite::Result<Vec<NoticeRow>> {
    conn.prepare_cached(&format!(
        "SELECT {NOTICE_COLUMNS} FROM notices WHERE orchestration_id = ?1 \
         ORDER BY created_at, rowid"
    ))?
    .query_map([orchestration_id], notice_from_row)?
    .collect()
}

/// The notices of an orchestration nobody dismissed yet, oldest first.
pub(crate) fn open_notices(
    conn: &Connection,
    orchestration_id: OrchestrationId,
) -> rusqlite::Result<Vec<NoticeRow>> {
    conn.prepare_cached(&format!(
        "SELECT {NOTICE_COLUMNS} FROM notices WHERE orchestration_id = ?1 \
         AND dismissed_at IS NULL ORDER BY created_at, rowid"
    ))?
    .query_map([orchestration_id], notice_from_row)?
    .collect()
}

/// The notices of an orchestration of one kind, dismissed or not, oldest first (the repository
/// check's dedupe reads them).
pub(crate) fn notices_of_kind(
    conn: &Connection,
    orchestration_id: OrchestrationId,
    kind: NoticeKind,
) -> rusqlite::Result<Vec<NoticeRow>> {
    conn.prepare_cached(&format!(
        "SELECT {NOTICE_COLUMNS} FROM notices WHERE orchestration_id = ?1 AND kind = ?2 \
         ORDER BY created_at, rowid"
    ))?
    .query_map(params![orchestration_id, kind], notice_from_row)?
    .collect()
}

/// Every branch name the store records: workers' branches and orchestration branches, of every
/// orchestration. Briareu itself creates, moves and deletes these, so the repository check
/// ignores them (Design 8.2).
pub(crate) fn recorded_branches(conn: &Connection) -> rusqlite::Result<Vec<String>> {
    conn.prepare_cached(
        "SELECT branch FROM workers UNION \
         SELECT orchestration_branch FROM orchestrations WHERE orchestration_branch IS NOT NULL",
    )?
    .query_map([], |row| row.get(0))?
    .collect()
}

/// One notice.
pub(crate) fn notice(conn: &Connection, id: NoticeId) -> rusqlite::Result<Option<NoticeRow>> {
    conn.prepare_cached(&format!(
        "SELECT {NOTICE_COLUMNS} FROM notices WHERE id = ?1"
    ))?
    .query_row([id], notice_from_row)
    .optional()
}

/// The notices whose row changed after `after_id`.
pub(crate) fn notices_changed_after(
    conn: &Connection,
    after_id: u64,
) -> rusqlite::Result<Vec<NoticeRow>> {
    conn.prepare_cached(&format!(
        "SELECT {NOTICE_COLUMNS} FROM notices WHERE last_event_id > ?1 \
         ORDER BY last_event_id, rowid"
    ))?
    .query_map([after_id], notice_from_row)?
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

/// The newest `limit` entries of one `kind` in a worker's log, newest first (the final message
/// of a run, the end of its error output).
pub(crate) fn latest_entries_of_kind(
    conn: &Connection,
    worker_id: WorkerId,
    kind: &str,
    limit: u32,
) -> rusqlite::Result<Vec<LogEntry>> {
    conn.prepare_cached(&format!(
        "SELECT {EVENT_COLUMNS} FROM events WHERE worker_id = ?1 AND kind = ?2 \
         ORDER BY seq DESC LIMIT ?3"
    ))?
    .query_map(params![worker_id, kind, limit], entry_from_row)?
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
#[cfg(test)]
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

/// Which entries a subscription or a read wants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EntryFilter {
    All,
    Orchestration(OrchestrationId),
    Worker(WorkerId),
}

/// Entries with `after_id < id <= up_to_id` in commit order, at most `limit`. Entries never
/// change and ids are never reused, so pages of one range can be read in separate transactions.
pub(crate) fn entries_between(
    conn: &Connection,
    filter: EntryFilter,
    after_id: u64,
    up_to_id: u64,
    limit: u32,
) -> rusqlite::Result<Vec<LogEntry>> {
    match filter {
        EntryFilter::All => conn
            .prepare_cached(&format!(
                "SELECT {EVENT_COLUMNS} FROM events WHERE id > ?1 AND id <= ?2 \
                 ORDER BY id LIMIT ?3"
            ))?
            .query_map(params![after_id, up_to_id, limit], entry_from_row)?
            .collect(),
        EntryFilter::Orchestration(id) => conn
            .prepare_cached(&format!(
                "SELECT {EVENT_COLUMNS} FROM events WHERE orchestration_id = ?1 \
                 AND id > ?2 AND id <= ?3 ORDER BY id LIMIT ?4"
            ))?
            .query_map(params![id, after_id, up_to_id, limit], entry_from_row)?
            .collect(),
        EntryFilter::Worker(id) => conn
            .prepare_cached(&format!(
                "SELECT {EVENT_COLUMNS} FROM events WHERE worker_id = ?1 \
                 AND id > ?2 AND id <= ?3 ORDER BY id LIMIT ?4"
            ))?
            .query_map(params![id, after_id, up_to_id, limit], entry_from_row)?
            .collect(),
    }
}

/// One log entry of a worker, by its per-worker `seq`.
pub(crate) fn worker_entry(
    conn: &Connection,
    worker_id: WorkerId,
    seq: u64,
) -> rusqlite::Result<Option<LogEntry>> {
    conn.prepare_cached(&format!(
        "SELECT {EVENT_COLUMNS} FROM events WHERE worker_id = ?1 AND seq = ?2"
    ))?
    .query_row(params![worker_id, seq], entry_from_row)
    .optional()
}

/// One raw stdout line of a worker.
pub(crate) fn raw_line(
    conn: &Connection,
    worker_id: WorkerId,
    line_seq: u64,
) -> rusqlite::Result<Option<RawLine>> {
    conn.prepare_cached(
        "SELECT worker_id, line_seq, received_at, bytes, truncated FROM raw_lines \
         WHERE worker_id = ?1 AND line_seq = ?2",
    )?
    .query_row(params![worker_id, line_seq], |row| {
        Ok(RawLine {
            worker_id: row.get(0)?,
            line_seq: row.get(1)?,
            received_at: row.get(2)?,
            bytes: row.get(3)?,
            truncated: row.get(4)?,
        })
    })
    .optional()
}

/// Every orchestration, newest first.
pub(crate) fn orchestrations_newest_first(
    conn: &Connection,
) -> rusqlite::Result<Vec<OrchestrationRow>> {
    conn.prepare_cached(&format!(
        "SELECT {ORCHESTRATION_COLUMNS} FROM orchestrations ORDER BY created_at DESC, rowid DESC"
    ))?
    .query_map([], orchestration_from_row)?
    .collect()
}

/// The leader of the newest leader orchestration: provider and model.
pub(crate) fn newest_leader(
    conn: &Connection,
) -> rusqlite::Result<Option<(String, Option<String>)>> {
    conn.prepare_cached(
        "SELECT leader_provider, leader_model FROM orchestrations \
         WHERE mode = 'leader' AND leader_provider IS NOT NULL \
         ORDER BY created_at DESC, rowid DESC LIMIT 1",
    )?
    .query_row([], |row| Ok((row.get(0)?, row.get(1)?)))
    .optional()
}

/// The completed leader orchestrations whose clean-up never finished (a crash during it).
pub(crate) fn orchestrations_awaiting_cleanup(
    conn: &Connection,
) -> rusqlite::Result<Vec<OrchestrationRow>> {
    conn.prepare_cached(&format!(
        "SELECT {ORCHESTRATION_COLUMNS} FROM orchestrations \
         WHERE mode = 'leader' AND phase = 'completed' AND cleanup IS NULL \
         ORDER BY created_at, rowid"
    ))?
    .query_map([], orchestration_from_row)?
    .collect()
}

/// The orchestrations whose summary changed after `after_id`: their own row changed, or one of
/// their workers did (a summary aggregates its workers, so a worker change alone changes it,
/// while the orchestration row's own `last_event_id` stays where it was), or a plan version,
/// a question, a review summary, an apply or a notice did (the summary says what needs the user
/// and what is pending).
pub(crate) fn orchestrations_changed_after(
    conn: &Connection,
    after_id: u64,
) -> rusqlite::Result<Vec<OrchestrationRow>> {
    conn.prepare_cached(&format!(
        "SELECT {ORCHESTRATION_COLUMNS} FROM orchestrations WHERE last_event_id > ?1 \
         OR id IN (SELECT orchestration_id FROM workers WHERE last_event_id > ?1) \
         OR id IN (SELECT orchestration_id FROM plan_versions WHERE last_event_id > ?1) \
         OR id IN (SELECT orchestration_id FROM questions WHERE last_event_id > ?1) \
         OR id IN (SELECT orchestration_id FROM review_summaries WHERE last_event_id > ?1) \
         OR id IN (SELECT orchestration_id FROM applies WHERE last_event_id > ?1) \
         OR id IN (SELECT orchestration_id FROM notices WHERE last_event_id > ?1) \
         ORDER BY created_at, rowid"
    ))?
    .query_map([after_id], orchestration_from_row)?
    .collect()
}

/// The workers whose row changed after `after_id`.
pub(crate) fn workers_changed_after(
    conn: &Connection,
    after_id: u64,
) -> rusqlite::Result<Vec<WorkerRow>> {
    conn.prepare_cached(&format!(
        "SELECT {WORKER_COLUMNS} FROM workers WHERE last_event_id > ?1 \
         ORDER BY last_event_id, rowid"
    ))?
    .query_map([after_id], worker_from_row)?
    .collect()
}

const FIRST_COMMIT_COLUMNS: &str =
    "id, folder, commit_id, branch, files, made_at, orchestration_id, claimed_at";

fn first_commit_from_row(row: &Row<'_>) -> rusqlite::Result<FirstCommitRow> {
    Ok(FirstCommitRow {
        id: row.get(0)?,
        folder: row.get(1)?,
        commit_id: row.get(2)?,
        branch: row.get(3)?,
        files: row.get(4)?,
        made_at: row.get(5)?,
        orchestration_id: row.get(6)?,
        claimed_at: row.get(7)?,
    })
}

/// The notes of first commits made in `folder` that no orchestration claimed yet, newest
/// first.
pub(crate) fn first_commit_candidates(
    conn: &Connection,
    folder: &str,
) -> rusqlite::Result<Vec<FirstCommitRow>> {
    conn.prepare_cached(&format!(
        "SELECT {FIRST_COMMIT_COLUMNS} FROM first_commits \
         WHERE folder = ?1 AND orchestration_id IS NULL ORDER BY made_at DESC, rowid DESC"
    ))?
    .query_map([folder], first_commit_from_row)?
    .collect()
}

/// The note the orchestration claimed, if any.
pub(crate) fn first_commit_of(
    conn: &Connection,
    orchestration_id: OrchestrationId,
) -> rusqlite::Result<Option<FirstCommitRow>> {
    conn.prepare_cached(&format!(
        "SELECT {FIRST_COMMIT_COLUMNS} FROM first_commits WHERE orchestration_id = ?1"
    ))?
    .query_row([orchestration_id], first_commit_from_row)
    .optional()
}

/// One note by id.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "read back by the store tests only")
)]
pub(crate) fn first_commit(
    conn: &Connection,
    id: FirstCommitId,
) -> rusqlite::Result<Option<FirstCommitRow>> {
    conn.prepare_cached(&format!(
        "SELECT {FIRST_COMMIT_COLUMNS} FROM first_commits WHERE id = ?1"
    ))?
    .query_row([id], first_commit_from_row)
    .optional()
}

/// The stored JSON text of a preference, if any.
pub(crate) fn preference(conn: &Connection, key: &str) -> rusqlite::Result<Option<String>> {
    conn.prepare_cached("SELECT value FROM preferences WHERE key = ?1")?
        .query_row([key], |row| row.get(0))
        .optional()
}

/// The defaults for new orchestrations. A missing or unreadable value is Isolated for both
/// (rule 5's first default): a bad preference never blocks creating an orchestration.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the orchestrator and the API read it (tasks 8 and 9)"
    )
)]
pub(crate) fn agent_defaults(conn: &Connection) -> rusqlite::Result<AgentDefaults> {
    Ok(preference(conn, AGENT_DEFAULTS_KEY)?
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default())
}
