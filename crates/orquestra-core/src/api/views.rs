//! Rows to API views: the pure mapping, the 16 KiB cut and the blocking read helpers that
//! snapshots and subscriptions share.

use std::collections::HashMap;
use std::path::Path;

use rusqlite::Connection;
use serde_json::Value;

use super::types::{
    ExitView, LogEntryView, OrchestrationDetail, OrchestrationState, OrchestrationSummary,
    RawLineView, TaskView, Totals, WorkerCounts, WorkerView,
};
use crate::event::{AgentEvent, RunResult, TokenUsage};
use crate::id::OrchestrationId;
use crate::log::{EntryBody, LogEntry, OrchestratorRecord, RunnerRecord};
use crate::orchestrator::repo_present_blocking;
use crate::store::read;
use crate::store::rows::{OrchestrationRow, RawLine, TaskRow, WorkerRow};

/// Longest string field a page or stream carries (spec 5.2).
pub(crate) const MAX_FIELD_BYTES: usize = 16 * 1024;

// ---- the cut ----------------------------------------------------------------------------------

/// Cuts `text` to at most `MAX_FIELD_BYTES`, on a character boundary.
fn cut_str(text: &mut String, cut: &mut bool) {
    if text.len() <= MAX_FIELD_BYTES {
        return;
    }
    let mut end = MAX_FIELD_BYTES;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    *cut = true;
}

fn cut_json(value: &mut Value, cut: &mut bool) {
    match value {
        Value::String(text) => cut_str(text, cut),
        Value::Array(items) => items.iter_mut().for_each(|item| cut_json(item, cut)),
        Value::Object(map) => map.values_mut().for_each(|item| cut_json(item, cut)),
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

fn cut_result(result: &mut RunResult, cut: &mut bool) {
    if let Some(text) = &mut result.text {
        cut_str(text, cut);
    }
    for denial in &mut result.permission_denials {
        cut_str(&mut denial.summary, cut);
        cut_json(&mut denial.input, cut);
    }
}

fn cut_body(body: &mut EntryBody) -> bool {
    let mut cut = false;
    match body {
        EntryBody::Agent { event } => match event {
            AgentEvent::Message { text } => cut_str(text, &mut cut),
            AgentEvent::ToolCall { input, .. } => cut_json(input, &mut cut),
            AgentEvent::Command { command, .. } => cut_str(command, &mut cut),
            AgentEvent::ToolResult { output, .. } => cut_str(output, &mut cut),
            AgentEvent::PermissionDenied { summary, .. } => cut_str(summary, &mut cut),
            AgentEvent::Error { message, .. } => cut_str(message, &mut cut),
            AgentEvent::Completed(result) => cut_result(result, &mut cut),
            AgentEvent::SessionStarted { .. }
            | AgentEvent::FileChanged { .. }
            | AgentEvent::Usage { .. } => {}
        },
        EntryBody::Runner { record } => match record {
            RunnerRecord::Stderr { text } => cut_str(text, &mut cut),
            RunnerRecord::ParseError { message }
            | RunnerRecord::ChangedFilesError { message }
            | RunnerRecord::InternalError { message } => cut_str(message, &mut cut),
            RunnerRecord::StateChanged { message, .. } => {
                if let Some(message) = message {
                    cut_str(message, &mut cut);
                }
            }
            RunnerRecord::Spawned { program, args, .. } => {
                cut_str(program, &mut cut);
                args.iter_mut().for_each(|arg| cut_str(arg, &mut cut));
            }
            RunnerRecord::CancelRequested
            | RunnerRecord::Exited { .. }
            | RunnerRecord::ChangedFiles { .. }
            | RunnerRecord::OrphanTerminated { .. }
            | RunnerRecord::OrphanUnverified { .. } => {}
        },
        EntryBody::Orchestrator { record } => match record {
            OrchestratorRecord::LeaderInput { text, .. }
            | OrchestratorRecord::MessageReceived { text, .. } => cut_str(text, &mut cut),
            OrchestratorRecord::ToolRefused { message, .. } => cut_str(message, &mut cut),
            OrchestratorRecord::CheckCommandFinished { output, .. } => cut_str(output, &mut cut),
            // The other records hold ids, versions and short names.
            _ => {}
        },
    }
    cut
}

/// The view of an entry; string fields past 16 KiB are cut and flagged unless `full`.
pub(crate) fn entry_view(entry: LogEntry, full: bool) -> LogEntryView {
    let LogEntry {
        id,
        orchestration_id,
        worker_id,
        seq,
        ts,
        raw_line_seq,
        mut body,
    } = entry;
    let truncated = !full && cut_body(&mut body);
    LogEntryView {
        id,
        orchestration_id,
        worker_id,
        seq,
        ts,
        raw_line_seq,
        body,
        truncated,
    }
}

/// The view of a raw line; text past 16 KiB is cut unless `full`.
pub(crate) fn raw_line_view(line: RawLine, full: bool) -> RawLineView {
    let byte_len = line.bytes.len() as u64;
    let valid_utf8 = std::str::from_utf8(&line.bytes).is_ok();
    let (text, cut) = if full || line.bytes.len() <= MAX_FIELD_BYTES {
        (String::from_utf8_lossy(&line.bytes).into_owned(), false)
    } else {
        let prefix = &line.bytes[..MAX_FIELD_BYTES];
        let text = match std::str::from_utf8(prefix) {
            // A character split by the cut is dropped, not replaced.
            Err(error) if error.error_len().is_none() => {
                String::from_utf8_lossy(&prefix[..error.valid_up_to()]).into_owned()
            }
            _ => String::from_utf8_lossy(prefix).into_owned(),
        };
        (text, true)
    };
    RawLineView {
        worker_id: line.worker_id,
        line_seq: line.line_seq,
        received_at: line.received_at,
        byte_len,
        text,
        valid_utf8,
        truncated: cut || line.truncated,
    }
}

// ---- rows to views ----------------------------------------------------------------------------

fn task_view(task: &TaskRow) -> TaskView {
    TaskView {
        id: task.id,
        position: task.position,
        title: task.title.clone(),
        slug: task.slug.clone(),
        brief: task.brief.clone(),
    }
}

/// The view of a subtask worker. `None` for a leader row: the leader has no task, and its views
/// come with the leader API (phase 2a, step 11).
pub(crate) fn worker_view(
    worker: &WorkerRow,
    task: Option<&TaskRow>,
    orchestration: Option<&OrchestrationRow>,
) -> Option<WorkerView> {
    let task_id = worker.task_id?;
    let exit = (worker.exit_code.is_some() || worker.exit_signal.is_some()).then_some(ExitView {
        code: worker.exit_code,
        signal: worker.exit_signal,
    });
    Some(WorkerView {
        id: worker.id,
        orchestration_id: worker.orchestration_id,
        task_id,
        position: task.map_or(0, |task| task.position),
        title: task.map_or_else(String::new, |task| task.title.clone()),
        provider: worker.provider.clone(),
        model: worker.model.clone(),
        state: worker.state,
        failure: worker.failure.clone(),
        hints: worker.hints.clone(),
        branch: worker.branch.clone(),
        worktree_path: worker.worktree_path.clone(),
        pid: worker.pid,
        session_id: worker.session_id.clone(),
        started_at: worker.started_at,
        ended_at: worker.ended_at,
        usage: worker.usage,
        usage_final: worker.usage_final,
        cost_usd: worker.cost_usd,
        cost_final: worker.cost_final,
        last_step: worker.last_step.clone(),
        denials: worker.denials.clone(),
        changed_files: worker.changed_files.clone(),
        exit,
        bypass_permissions: orchestration.is_some_and(|row| {
            row.permission_mode == crate::store::rows::PermissionMode::BypassPermissions
        }),
        last_event_id: worker.last_event_id,
    })
}

/// The summary of an orchestration from its row and all its workers.
pub(crate) fn summary(
    row: &OrchestrationRow,
    workers: &[WorkerRow],
    repo_present: bool,
) -> OrchestrationSummary {
    let mut counts = WorkerCounts::default();
    let mut usage = TokenUsage::default();
    let mut cost: Option<f64> = None;
    let mut usage_is_estimate = false;
    let mut cost_is_estimate = false;
    let mut cost_partial = false;
    let mut last_event_id = row.last_event_id;
    for worker in workers {
        counts.add(worker.state);
        last_event_id = last_event_id.max(worker.last_event_id);
        usage.input = usage.input.saturating_add(worker.usage.input);
        usage.output = usage.output.saturating_add(worker.usage.output);
        usage.cache_read = usage.cache_read.saturating_add(worker.usage.cache_read);
        usage.cache_write = usage.cache_write.saturating_add(worker.usage.cache_write);
        if let Some(worker_cost) = worker.cost_usd {
            cost = Some(cost.map_or(worker_cost, |sum| sum + worker_cost));
        }
        // A worker that never ran has nothing to estimate and nothing missing.
        if worker.started_at.is_some() {
            cost_partial |= worker.cost_usd.is_none();
            usage_is_estimate |= !worker.usage_final;
            cost_is_estimate |= worker.cost_usd.is_some() && !worker.cost_final;
        }
    }
    OrchestrationSummary {
        id: row.id,
        short_id: row.short_id.clone(),
        goal: row.goal.clone(),
        repo_path: row.repo_path.clone(),
        repo_missing: !repo_present,
        base_commit: row.base_commit.clone(),
        base_ref: row.base_ref.clone(),
        dirty_at_start: row.dirty_at_start,
        state: if row.finished_at.is_some() {
            OrchestrationState::Finished
        } else {
            OrchestrationState::Running
        },
        permission_mode: row.permission_mode,
        allowed_commands: row.allowed_commands.clone(),
        concurrency: row.concurrency,
        model: row.model.clone(),
        created_at: row.created_at,
        finished_at: row.finished_at,
        worker_counts: counts,
        totals: Totals {
            usage,
            cost_usd: cost,
            usage_is_estimate,
            cost_is_estimate,
            cost_partial,
        },
        last_event_id,
    }
}

// ---- blocking reads ---------------------------------------------------------------------------

/// Per-call cache of orchestration rows and their tasks.
#[derive(Default)]
pub(crate) struct Reader {
    cache: HashMap<OrchestrationId, (OrchestrationRow, Vec<TaskRow>)>,
}

impl Reader {
    fn load(
        &mut self,
        conn: &Connection,
        id: OrchestrationId,
    ) -> rusqlite::Result<Option<&(OrchestrationRow, Vec<TaskRow>)>> {
        if let std::collections::hash_map::Entry::Vacant(slot) = self.cache.entry(id) {
            let Some(row) = read::orchestration(conn, id)? else {
                return Ok(None);
            };
            let tasks = read::tasks(conn, id)?;
            slot.insert((row, tasks));
        }
        Ok(self.cache.get(&id))
    }

    /// The views of worker rows (positions and titles come from the tasks).
    pub(crate) fn worker_views(
        &mut self,
        conn: &Connection,
        workers: &[WorkerRow],
    ) -> rusqlite::Result<Vec<WorkerView>> {
        let mut views = Vec::with_capacity(workers.len());
        for worker in workers {
            let loaded = self.load(conn, worker.orchestration_id)?;
            let task = loaded
                .and_then(|(_, tasks)| tasks.iter().find(|task| Some(task.id) == worker.task_id));
            views.extend(worker_view(worker, task, loaded.map(|(row, _)| row)));
        }
        Ok(views)
    }
}

/// The summary of one orchestration, with its workers read now.
pub(crate) fn summary_of(
    conn: &Connection,
    row: &OrchestrationRow,
) -> rusqlite::Result<OrchestrationSummary> {
    let workers = read::workers_of(conn, row.id)?;
    Ok(summary(
        row,
        &workers,
        repo_present_blocking(Path::new(&row.repo_path)),
    ))
}

/// The list snapshot, in one read transaction.
pub(crate) fn list(conn: &Connection) -> rusqlite::Result<super::types::OrchestrationList> {
    let tx = conn.unchecked_transaction()?;
    let cursor = read::max_event_id(&tx)?;
    let items = read::orchestrations_newest_first(&tx)?
        .iter()
        .map(|row| summary_of(&tx, row))
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(super::types::OrchestrationList { cursor, items })
}

/// The detail snapshot of one orchestration, in one read transaction.
pub(crate) fn detail(
    conn: &Connection,
    id: OrchestrationId,
) -> rusqlite::Result<Option<OrchestrationDetail>> {
    let tx = conn.unchecked_transaction()?;
    let cursor = read::max_event_id(&tx)?;
    let Some(row) = read::orchestration(&tx, id)? else {
        return Ok(None);
    };
    Ok(Some(detail_of(&tx, cursor, &row)?))
}

/// The detail of an orchestration whose row was already read (inside the same transaction).
pub(crate) fn detail_of(
    conn: &Connection,
    cursor: u64,
    row: &OrchestrationRow,
) -> rusqlite::Result<OrchestrationDetail> {
    let tasks = read::tasks(conn, row.id)?;
    let workers = read::workers_of(conn, row.id)?;
    Ok(detail_from_rows(cursor, row, &tasks, &workers))
}

/// The detail of rows already in hand.
pub(crate) fn detail_from_rows(
    cursor: u64,
    row: &OrchestrationRow,
    tasks: &[TaskRow],
    workers: &[WorkerRow],
) -> OrchestrationDetail {
    let summary = summary(
        row,
        workers,
        repo_present_blocking(Path::new(&row.repo_path)),
    );
    let views = workers
        .iter()
        .filter_map(|worker| {
            let task = tasks.iter().find(|task| Some(task.id) == worker.task_id);
            worker_view(worker, task, Some(row))
        })
        .collect();
    OrchestrationDetail {
        cursor,
        summary,
        tasks: tasks.iter().map(task_view).collect(),
        workers: views,
    }
}
