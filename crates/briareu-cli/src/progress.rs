//! Follows a subscription and turns it into the lines of the human output of `run`.
//!
//! One line per worker state change and one per change of a worker's last step, each prefixed
//! with the task slug so the lines of parallel workers are easy to tell apart.

use std::collections::HashMap;

use briareu_core::api::{
    EntryBody, LastStep, OrchestrationDetail, OrchestratorRecord, RunnerRecord, StateReason,
    StreamMessage, WorkerId, WorkerRole, WorkerState, WorkerView,
};

use crate::apply_text;
use crate::format;

struct Tracked {
    /// The task slug, for sentences.
    slug: String,
    label: String,
    state: WorkerState,
    last_step: Option<LastStep>,
}

pub struct Progress {
    workers: HashMap<WorkerId, Tracked>,
    /// The newest entry id already accounted for; a redelivered entry is ignored.
    seen_entry: u64,
}

impl Progress {
    /// Starts from the answer of `create_orchestration`: every worker queued.
    pub fn new(detail: &OrchestrationDetail) -> Self {
        let slugs: HashMap<_, _> = detail
            .tasks
            .iter()
            .map(|task| (task.id, task.slug.as_str()))
            .collect();
        let width = detail
            .tasks
            .iter()
            .map(|task| task.slug.chars().count())
            .max()
            .unwrap_or(0);
        let workers = detail
            .workers
            .iter()
            .map(|worker| {
                let slug = worker
                    .task_id
                    .as_ref()
                    .and_then(|id| slugs.get(id).copied())
                    .unwrap_or("?");
                (
                    worker.id,
                    Tracked {
                        slug: slug.to_owned(),
                        label: format!("[{slug:<width$}]"),
                        state: worker.state,
                        last_step: worker.last_step.clone(),
                    },
                )
            })
            .collect();
        Self {
            workers,
            seen_entry: 0,
        }
    }

    /// Every worker reached a final state.
    pub fn all_final(&self) -> bool {
        self.workers
            .values()
            .all(|worker| worker.state.is_final(WorkerRole::Worker))
    }

    /// The lines one message adds to the output, in order.
    pub fn apply(&mut self, message: &StreamMessage) -> Vec<String> {
        let StreamMessage::Batch(batch) = message else {
            return Vec::new();
        };
        let rows: HashMap<WorkerId, &WorkerView> =
            batch.workers.iter().map(|row| (row.id, row)).collect();
        let mut lines = Vec::new();

        for entry in &batch.entries {
            if entry.id <= self.seen_entry {
                continue;
            }
            self.seen_entry = entry.id;
            if let EntryBody::Orchestrator { record } = &entry.body {
                if let Some(line) = self
                    .workers
                    .get(&entry.worker_id)
                    .and_then(|worker| record_line(worker, record))
                {
                    lines.push(line);
                }
                continue;
            }
            let EntryBody::Runner {
                record:
                    RunnerRecord::StateChanged {
                        state,
                        reason,
                        message,
                    },
            } = &entry.body
            else {
                continue;
            };
            let Some(worker) = self.workers.get_mut(&entry.worker_id) else {
                continue;
            };
            // The step the worker took last is told before it ends.
            if state.is_final(WorkerRole::Worker)
                && let Some(row) = rows.get(&entry.worker_id)
            {
                step_line(worker, row, &mut lines);
            }
            worker.state = *state;
            lines.push(state_line(
                &worker.label,
                *state,
                reason.as_ref(),
                message.as_deref(),
            ));
        }

        // Rows cover what no entry told: a state seen only through the row (after the
        // subscription fell behind) and the last step.
        for row in &batch.workers {
            let Some(worker) = self.workers.get_mut(&row.id) else {
                continue;
            };
            if row.state != worker.state
                && !(worker.state.is_final(WorkerRole::Worker)
                    && !row.state.is_final(WorkerRole::Worker))
            {
                worker.state = row.state;
                let reason = row.failure.as_ref().map(|failure| failure.reason);
                let message = row
                    .failure
                    .as_ref()
                    .and_then(|failure| failure.message.as_deref());
                lines.push(state_line(
                    &worker.label,
                    row.state,
                    reason.map(StateReason::Failure).as_ref(),
                    message,
                ));
            }
            step_line(worker, row, &mut lines);
        }
        lines
    }
}

/// The line of an orchestrator record the live output tells: the repository records (Design 8.2)
/// and a refused subagent.
fn record_line(worker: &Tracked, record: &OrchestratorRecord) -> Option<String> {
    let slug = &worker.slug;
    match record {
        OrchestratorRecord::SubagentRefused { agent, reason, .. } => Some(format!(
            "{} {}",
            worker.label,
            format::subagent_refused(agent, *reason)
        )),
        OrchestratorRecord::RepositoryChanged { refs, head } => {
            Some(apply_text::repository_changed(slug, refs, head.as_ref()))
        }
        OrchestratorRecord::RepositoryUnchecked { reason } => {
            Some(apply_text::repository_unchecked(slug, reason))
        }
        _ => None,
    }
}

fn step_line(worker: &mut Tracked, row: &WorkerView, lines: &mut Vec<String>) {
    if row.last_step != worker.last_step
        && let Some(step) = &row.last_step
    {
        lines.push(format!(
            "{} step: {}",
            worker.label,
            format::last_step(step)
        ));
    }
    worker.last_step.clone_from(&row.last_step);
}

fn state_line(
    label: &str,
    state: WorkerState,
    reason: Option<&StateReason>,
    message: Option<&str>,
) -> String {
    let mut line = format!("{label} {state}");
    if let Some(reason) = reason {
        line.push_str(&format!(" ({reason})"));
    }
    if let Some(message) = message {
        line.push_str(&format!(": {}", format::one_line(message, 200)));
    }
    line
}

#[cfg(test)]
mod tests {
    use briareu_core::api::{
        LogBatch, LogEntryView, OrchestrationSummary, TaskView, WorkerFailureReason,
    };

    use super::*;

    const ID: &str = "6f1d2c3b-0000-4000-8000-000000000001";

    fn worker(n: u8, state: WorkerState) -> WorkerView {
        let json = serde_json::json!({
            "id": format!("6f1d2c3b-0000-4000-8000-00000000010{n}"),
            "orchestration_id": ID,
            "task_id": format!("6f1d2c3b-0000-4000-8000-00000000020{n}"),
            "position": n, "title": format!("task {n}"), "provider": "claude_code",
            "model": null, "state": state, "failure": null, "hints": [], "branch": "b",
            "worktree_path": "/w", "pid": null, "session_id": null, "started_at": null,
            "ended_at": null,
            "usage": {"input": 0, "output": 0, "cache_read": 0, "cache_write": 0},
            "usage_final": false, "cost_usd": null, "cost_final": false, "last_step": null,
            "denials": [], "changed_files": null, "exit": null, "bypass_permissions": false,
            "last_event_id": 0, "role": "worker", "attempt": 1, "base_commit": null,
            "cancellation": null, "waiting": null, "leftover_commit": null,
            "applied_by": null, "worktree_exists": true, "config_source": "isolated"
        });
        serde_json::from_value(json).expect("a worker view")
    }

    fn detail() -> OrchestrationDetail {
        let tasks = (1..=2)
            .map(|n| TaskView {
                id: format!("6f1d2c3b-0000-4000-8000-00000000020{n}")
                    .parse()
                    .expect("a UUID"),
                position: n - 1,
                title: format!("task {n}"),
                slug: if n == 1 { "a" } else { "long-slug" }.into(),
                brief: String::new(),
            })
            .collect();
        let summary: OrchestrationSummary = serde_json::from_value(serde_json::json!({
            "id": ID, "short_id": "6f1d2c3b", "goal": "g", "repo_path": "/r",
            "repo_missing": false, "base_commit": "abc", "base_ref": "main",
            "dirty_at_start": false, "state": "running", "permission_mode": "accept_edits",
            "allowed_commands": [], "concurrency": 2, "model": null, "created_at": 0,
            "finished_at": null,
            "worker_counts": {"queued":2,"starting":0,"running":0,"waiting":0,"succeeded":0,"failed":0,"cancelled":0,"interrupted":0},
            "totals": {"usage": {"input":0,"output":0,"cache_read":0,"cache_write":0},
                       "cost_usd": null, "usage_is_estimate": false, "cost_is_estimate": false,
                       "cost_partial": false},
            "last_event_id": 0, "mode": "manual", "stage": null, "leader": null,
            "needs_user": {"plan_version": null, "questions": [], "review": null,
                           "leader_action": null, "notices": 0},
            "orchestration_branch": null, "orchestration_worktree": null,
            "allow_git_remotes": false,
            "apply": {"pending_subtasks": 0, "pending_results": 0, "in_flight": false,
                      "last": null, "undoable_apply_id": null},
            "config": {"leader": null, "workers": "isolated"},
            "merge": null, "cleanup": null
        }))
        .expect("a summary");
        OrchestrationDetail {
            cursor: 0,
            summary,
            tasks,
            workers: vec![
                worker(1, WorkerState::Queued),
                worker(2, WorkerState::Queued),
            ],
            subtasks: Vec::new(),
            plans: Vec::new(),
            questions: Vec::new(),
            checks: Vec::new(),
            summaries: Vec::new(),
            leader_messages: Vec::new(),
            applies: Vec::new(),
            notices: Vec::new(),
        }
    }

    fn state_entry(
        id: u64,
        n: u8,
        state: WorkerState,
        reason: Option<StateReason>,
    ) -> LogEntryView {
        LogEntryView {
            id,
            orchestration_id: ID.parse().expect("a UUID"),
            worker_id: worker(n, state).id,
            seq: id,
            ts: 0,
            raw_line_seq: None,
            body: EntryBody::Runner {
                record: RunnerRecord::StateChanged {
                    state,
                    reason,
                    message: reason.map(|_| "it broke".to_owned()),
                },
            },
            truncated: false,
        }
    }

    fn batch(entries: Vec<LogEntryView>, workers: Vec<WorkerView>) -> StreamMessage {
        StreamMessage::Batch(LogBatch {
            cursor: entries.last().map_or(0, |entry| entry.id),
            entries,
            workers,
            orchestrations: Vec::new(),
            subtasks: Vec::new(),
            plans: Vec::new(),
            questions: Vec::new(),
            checks: Vec::new(),
            summaries: Vec::new(),
            leader_messages: Vec::new(),
            applies: Vec::new(),
            notices: Vec::new(),
        })
    }

    #[test]
    fn state_changes_are_prefixed_with_the_padded_slug_and_carry_the_reason() {
        let mut progress = Progress::new(&detail());
        let failed = StateReason::Failure(WorkerFailureReason::ExitNonzero);

        let lines = progress.apply(&batch(
            vec![
                state_entry(1, 1, WorkerState::Running, None),
                state_entry(2, 2, WorkerState::Failed, Some(failed)),
            ],
            vec![
                worker(1, WorkerState::Running),
                worker(2, WorkerState::Failed),
            ],
        ));

        assert_eq!(
            lines,
            [
                "[a        ] running",
                "[long-slug] failed (exit_nonzero): it broke",
            ]
        );
        assert!(!progress.all_final());
    }

    #[test]
    fn a_redelivered_entry_prints_nothing_and_all_final_ends_the_run() {
        let mut progress = Progress::new(&detail());
        let done = |id, n| {
            batch(
                vec![state_entry(id, n, WorkerState::Succeeded, None)],
                vec![worker(n, WorkerState::Succeeded)],
            )
        };

        assert_eq!(progress.apply(&done(1, 1)).len(), 1);
        assert!(progress.apply(&done(1, 1)).is_empty());
        assert!(!progress.all_final());
        assert_eq!(progress.apply(&done(2, 2)).len(), 1);
        assert!(progress.all_final());
    }

    #[test]
    fn a_state_only_seen_in_the_row_is_still_reported() {
        let mut progress = Progress::new(&detail());

        let lines = progress.apply(&batch(Vec::new(), vec![worker(1, WorkerState::Running)]));

        assert_eq!(lines, ["[a        ] running"]);
    }

    #[test]
    fn a_changed_last_step_is_one_line_and_is_not_repeated() {
        let mut progress = Progress::new(&detail());
        let mut row = worker(1, WorkerState::Running);
        row.last_step = Some(LastStep::ToolCall {
            tool: "Write".into(),
            target: "a.txt".into(),
        });

        let first = progress.apply(&batch(Vec::new(), vec![row.clone()]));
        let again = progress.apply(&batch(Vec::new(), vec![row]));

        assert_eq!(
            first,
            ["[a        ] running", "[a        ] step: Write a.txt"]
        );
        assert!(again.is_empty());
    }

    #[test]
    fn the_repository_check_records_are_told_with_the_task_slug() {
        let mut progress = Progress::new(&detail());
        let record = |id, n, record| LogEntryView {
            body: EntryBody::Orchestrator { record },
            ..state_entry(id, n, WorkerState::Running, None)
        };
        let changed = OrchestratorRecord::RepositoryChanged {
            refs: vec![briareu_core::api::RefChange {
                name: "refs/heads/brandnew".into(),
                change: briareu_core::api::RefChangeKind::Created,
                from: None,
                to: Some("9e01b7a".into()),
            }],
            head: None,
        };
        let unchecked = OrchestratorRecord::RepositoryUnchecked {
            reason: "git timed out".into(),
        };

        let lines = progress.apply(&batch(
            vec![record(1, 2, changed), record(2, 1, unchecked)],
            Vec::new(),
        ));

        assert_eq!(
            lines,
            [
                "Repository changed while long-slug ran: new branch brandnew",
                "Repository not checked after a: git timed out",
            ]
        );
    }
}
