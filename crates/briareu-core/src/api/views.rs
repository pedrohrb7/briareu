//! Rows to API views: the pure mapping, the 16 KiB cut and the blocking read helpers that
//! snapshots and subscriptions share.

use std::collections::HashMap;
use std::path::Path;

use rusqlite::Connection;
use serde_json::Value;

use super::first_commit::FirstCommitBrief;
use super::types::{
    AcceptedView, ApplyBrief, ApplyStatus, ApplyView, Cancellation, CheckCommandView, CheckView,
    ConfigSources, ConflictView, ExitView, LeaderAction, LeaderBrief, LeaderMessageView,
    LogEntryView, MergeRecord, NeedsUser, NoticeView, OrchestrationDetail, OrchestrationStage,
    OrchestrationState, OrchestrationSummary, PlanSubtaskView, PlanVersionView, QuestionAsker,
    QuestionView, RawLineView, ReviewSummaryView, SubtaskLink, SubtaskStatus, SubtaskView,
    TaskView, Totals, Waiting, WorkerCounts, WorkerView,
};
use crate::adapter::ConfigSource;
use crate::event::{AgentEvent, RunResult, TokenUsage};
use crate::id::{ApplyId, OrchestrationId, TaskId};
use crate::log::FileOutcome;
use crate::log::{EntryBody, LogEntry, OrchestratorRecord, RunnerRecord, WorkerHint};
use crate::orchestrator::apply::{latest_applied, pending_subtasks, pending_workers, undo_blocker};
use crate::orchestrator::{CheckCommandResult, CleanupReport, PlanBody, SummaryBody};
use crate::orchestrator::{plan_diff, repo_present_blocking};
use crate::state::{CancelledBy, WorkerRole, WorkerState};
use crate::store::read;
use crate::store::rows::{
    ApplyMode, ApplyRow, ApplyState, CheckRow, FirstCommitRow, InboxRow, NoticeRow,
    OrchestrationMode, OrchestrationPhase, OrchestrationRow, Party, PlanVersionRow, QuestionRow,
    QuestionState, RawLine, SummaryRow, SummaryState, TaskRow, WorkerRow,
};

/// Longest string field a page or stream carries (spec 5.2).
pub(crate) const MAX_FIELD_BYTES: usize = 16 * 1024;

/// How many dismissed notices a detail snapshot keeps besides the open ones.
const DISMISSED_NOTICES_KEPT: usize = 50;

/// How much of a check command's output a view keeps (the tail); the full text is in the log.
const CHECK_OUTPUT_BYTES: usize = 4 * 1024;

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

/// The last `max` bytes of `text`, on a character boundary.
fn tail_str(text: &str, max: usize) -> (String, bool) {
    if text.len() <= max {
        return (text.to_owned(), false);
    }
    let mut start = text.len() - max;
    while !text.is_char_boundary(start) {
        start += 1;
    }
    (text[start..].to_owned(), true)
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
            AgentEvent::Message { text, .. } => cut_str(text, &mut cut),
            AgentEvent::ToolCall { input, .. } => cut_json(input, &mut cut),
            AgentEvent::Command { command, .. } => cut_str(command, &mut cut),
            AgentEvent::ToolResult { output, .. } => cut_str(output, &mut cut),
            AgentEvent::PermissionDenied { summary, .. } => cut_str(summary, &mut cut),
            AgentEvent::Error { message, .. } => cut_str(message, &mut cut),
            AgentEvent::Completed(result) => cut_result(result, &mut cut),
            AgentEvent::SessionStarted { .. }
            | AgentEvent::FileChanged { .. }
            | AgentEvent::ConfigLoaded { .. }
            | AgentEvent::Subagent { .. }
            | AgentEvent::Usage { .. } => {}
        },
        EntryBody::Runner { record } => match record {
            RunnerRecord::Stderr { text } => cut_str(text, &mut cut),
            RunnerRecord::ParseError { message }
            | RunnerRecord::ChangedFilesError { message, .. }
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

/// The configuration source of one role of an orchestration (rule 18); the leader of a manual
/// orchestration has none and cannot exist.
pub(crate) fn source_of(row: &OrchestrationRow, role: WorkerRole) -> ConfigSource {
    match role {
        WorkerRole::Leader => row.leader_config.unwrap_or_default(),
        WorkerRole::Worker => row.workers_config,
    }
}

/// The hints a worker view shows: the stored ones, then the two that only an agent that loaded
/// the user's configuration gets, computed here (no column).
fn hints_of(worker: &WorkerRow, source: ConfigSource) -> Vec<WorkerHint> {
    let mut hints = worker.hints.clone();
    if source != ConfigSource::Mine {
        return hints;
    }
    // Cancelling is the user's own act, not a failure of the configuration.
    if worker.state == WorkerState::Failed {
        hints.push(WorkerHint::UsedYourConfiguration);
    }
    let prefix = format!("mcp__{}__", crate::mcp::SERVER_NAME);
    let mut denied: Vec<&str> = Vec::new();
    for denial in &worker.denials {
        if denial.tool.starts_with(&prefix) && !denied.contains(&denial.tool.as_str()) {
            denied.push(&denial.tool);
            hints.push(WorkerHint::BriareuToolDenied {
                tool: denial.tool.clone(),
            });
        }
    }
    hints
}

/// The view of a worker row, the leader's included. A leader row can be started again, and the
/// writer cannot clear `ended_at` or `failure`, so they are read only while the leader has no
/// process (spec 5.6).
pub(crate) fn worker_view(
    worker: &WorkerRow,
    task: Option<&TaskRow>,
    orchestration: Option<&OrchestrationRow>,
    applies: &[ApplyRow],
) -> WorkerView {
    let leader = worker.role == WorkerRole::Leader;
    let source = orchestration.map_or(ConfigSource::Isolated, |row| source_of(row, worker.role));
    let ended = !leader || !worker.state.is_active();
    let exit = (ended && (worker.exit_code.is_some() || worker.exit_signal.is_some())).then_some(
        ExitView {
            code: worker.exit_code,
            signal: worker.exit_signal,
        },
    );
    let title = if leader {
        "Leader".to_owned()
    } else {
        task.map_or_else(String::new, |task| task.title.clone())
    };
    WorkerView {
        id: worker.id,
        orchestration_id: worker.orchestration_id,
        role: worker.role,
        task_id: worker.task_id,
        position: if leader {
            None
        } else {
            Some(task.map_or(0, |task| task.position))
        },
        title,
        provider: worker.provider.clone(),
        model: worker.model.clone(),
        state: worker.state,
        failure: if ended { worker.failure.clone() } else { None },
        hints: hints_of(worker, source),
        config_source: source,
        loaded: worker.loaded.clone(),
        branch: worker.branch.clone(),
        worktree_path: worker.worktree_path.clone(),
        pid: worker.pid,
        session_id: worker.session_id.clone(),
        started_at: worker.started_at,
        ended_at: if ended { worker.ended_at } else { None },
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
        attempt: worker.attempt,
        base_commit: worker.base_commit.clone(),
        cancellation: worker.cancel_by.map(|by: CancelledBy| Cancellation {
            by,
            message: worker.cancel_message.clone(),
        }),
        waiting: worker
            .waiting_question_id
            .zip(worker.waiting_since)
            .map(|(question_id, since)| Waiting { question_id, since }),
        leftover_commit: worker.leftover_commit.clone(),
        applied_by: applies
            .iter()
            .find(|apply| apply.state == ApplyState::Applied && apply.worker_id == Some(worker.id))
            .map(|apply| apply.id),
        worktree_exists: Path::new(&worker.worktree_path).exists(),
    }
}

/// Everything about one orchestration that its views are made of, read in one transaction.
/// `load(.., false)` leaves the detail-only tables (inbox, checks, dismissed notices) empty: all
/// a summary needs.
pub(crate) struct Rows {
    pub(crate) orchestration: OrchestrationRow,
    pub(crate) tasks: Vec<TaskRow>,
    pub(crate) workers: Vec<WorkerRow>,
    pub(crate) plans: Vec<PlanVersionRow>,
    pub(crate) questions: Vec<QuestionRow>,
    pub(crate) inbox: Vec<InboxRow>,
    pub(crate) checks: Vec<CheckRow>,
    pub(crate) summaries: Vec<SummaryRow>,
    /// Oldest first (`seq`).
    pub(crate) applies: Vec<ApplyRow>,
    /// Oldest first. A summary load holds only the open ones.
    pub(crate) notices: Vec<NoticeRow>,
    /// The first commit this orchestration shows (claimed at its creation).
    first_commit: Option<FirstCommitRow>,
    /// `(check id, command index)` to the `seq` of the leader's log entry with the full output.
    check_seqs: HashMap<(String, u32), u64>,
}

fn is_leader_mode(row: &OrchestrationRow) -> bool {
    row.mode == OrchestrationMode::Leader
}

impl Rows {
    /// The rows of a manual orchestration already in hand (the creation answer).
    pub(crate) fn manual(
        orchestration: OrchestrationRow,
        tasks: Vec<TaskRow>,
        workers: Vec<WorkerRow>,
    ) -> Self {
        Self {
            orchestration,
            tasks,
            workers,
            plans: Vec::new(),
            questions: Vec::new(),
            inbox: Vec::new(),
            checks: Vec::new(),
            summaries: Vec::new(),
            applies: Vec::new(),
            notices: Vec::new(),
            first_commit: None,
            check_seqs: HashMap::new(),
        }
    }

    /// Reads the rows of `row`; `full` also reads tasks, inbox and checks.
    pub(crate) fn load(
        conn: &Connection,
        row: &OrchestrationRow,
        full: bool,
    ) -> rusqlite::Result<Self> {
        let id = row.id;
        let workers = read::workers_of(conn, id)?;
        // The tasks decide which work is pending, which every summary says.
        let tasks = read::tasks(conn, id)?;
        let applies = read::applies(conn, id)?;
        let first_commit = read::first_commit_of(conn, id)?;
        let notices = if full {
            read::notices(conn, id)?
        } else {
            read::open_notices(conn, id)?
        };
        if !is_leader_mode(row) {
            return Ok(Self {
                applies,
                notices,
                first_commit,
                ..Self::manual(row.clone(), tasks, workers)
            });
        }
        let checks = if full {
            read::checks(conn, id)?
        } else {
            Vec::new()
        };
        let check_seqs = if checks.is_empty() {
            HashMap::new()
        } else {
            read::check_output_seqs(conn, id)?
        };
        Ok(Self {
            orchestration: row.clone(),
            tasks,
            workers,
            plans: read::plan_versions(conn, id)?,
            questions: read::questions(conn, id)?,
            inbox: if full {
                read::inbox(conn, id)?
            } else {
                Vec::new()
            },
            checks,
            summaries: read::summaries(conn, id)?,
            applies,
            notices,
            first_commit,
            check_seqs,
        })
    }

    fn leader(&self) -> Option<&WorkerRow> {
        self.workers
            .iter()
            .find(|worker| worker.role == WorkerRole::Leader)
    }

    fn task(&self, id: TaskId) -> Option<&TaskRow> {
        self.tasks.iter().find(|task| task.id == id)
    }

    fn plan_body(row: &PlanVersionRow) -> PlanBody {
        PlanBody::from_json(&row.plan).unwrap_or_else(|error| {
            tracing::error!(%error, version = row.version, "a stored plan cannot be read");
            PlanBody::default()
        })
    }

    fn plan(&self, version: u32) -> Option<&PlanVersionRow> {
        self.plans.iter().find(|plan| plan.version == version)
    }

    // ---- summary ----------------------------------------------------------------------------

    /// The summary of the orchestration.
    pub(crate) fn summary(&self, repo_present: bool) -> OrchestrationSummary {
        let row = &self.orchestration;
        let mut counts = WorkerCounts::default();
        let mut usage = TokenUsage::default();
        let mut cost: Option<f64> = None;
        let mut usage_is_estimate = false;
        let mut cost_is_estimate = false;
        let mut cost_partial = false;
        let mut last_event_id = row.last_event_id;
        // The summary also says what needs the user, which these rows decide.
        last_event_id = self
            .plans
            .iter()
            .map(|plan| plan.last_event_id)
            .chain(self.questions.iter().map(|q| q.last_event_id))
            .chain(self.summaries.iter().map(|s| s.last_event_id))
            .chain(self.applies.iter().map(|a| a.last_event_id))
            .chain(self.notices.iter().map(|n| n.last_event_id))
            .fold(last_event_id, u64::max);
        for worker in &self.workers {
            // The leader is not a subtask worker, but its tokens and cost are the
            // orchestration's (rule 5).
            if worker.role == WorkerRole::Worker {
                counts.add(worker.state);
            }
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
        let leader = self.leader();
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
            config: ConfigSources {
                leader: row.leader_config,
                workers: row.workers_config,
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
            mode: row.mode,
            stage: leader.and_then(|leader| stage_of(row, leader)),
            leader: leader.map(leader_brief),
            needs_user: NeedsUser {
                notices: self.open_notices(),
                ..leader.map_or_else(NeedsUser::default, |leader| self.needs_user(leader))
            },
            orchestration_branch: row.orchestration_branch.clone(),
            orchestration_worktree: row
                .orchestration_worktree
                .clone()
                .filter(|path| Path::new(path).exists()),
            allow_git_remotes: row.allow_git_remotes,
            apply: self.apply_status(),
            merge: row
                .merge_commit
                .clone()
                .zip(row.merged_at)
                .map(|(commit, at)| MergeRecord { commit, at }),
            first_commit: self.first_commit.as_ref().map(FirstCommitBrief::from),
            cleanup: row.cleanup.as_ref().and_then(|value| {
                serde_json::from_value::<CleanupReport>(value.clone())
                    .map_err(
                        |error| tracing::error!(%error, "a stored clean-up report cannot be read"),
                    )
                    .ok()
            }),
        }
    }

    /// What waits for the user. Nothing once the orchestration ended.
    fn needs_user(&self, leader: &WorkerRow) -> NeedsUser {
        let row = &self.orchestration;
        let Some(phase) = row.phase else {
            return NeedsUser::default();
        };
        if phase.is_terminal() {
            return NeedsUser::default();
        }
        NeedsUser {
            plan_version: row.pending_plan_version,
            questions: self
                .questions
                .iter()
                .filter(|q| q.state == QuestionState::Open && q.addressed_to == Party::User)
                .map(|q| q.reference.clone())
                .collect(),
            review: (phase == OrchestrationPhase::AwaitingReview)
                .then(|| {
                    self.summaries
                        .iter()
                        .filter(|s| s.state == SummaryState::Pending)
                        .max_by_key(|s| s.round)
                        .map(|s| s.id)
                })
                .flatten(),
            leader_action: match leader.state {
                WorkerState::Failed => Some(LeaderAction::Restart),
                WorkerState::Interrupted => Some(LeaderAction::Resume),
                _ => None,
            },
            notices: 0,
        }
    }

    fn open_notices(&self) -> u32 {
        let open = self
            .notices
            .iter()
            .filter(|notice| notice.dismissed_at.is_none())
            .count();
        u32::try_from(open).unwrap_or(u32::MAX)
    }

    /// What Apply has to offer and what it did last (rules 3, 16, 19).
    fn apply_status(&self) -> ApplyStatus {
        let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        let (pending_subtasks, pending_results) = if is_leader_mode(&self.orchestration) {
            (count(pending_subtasks(&self.tasks, &self.applies).len()), 0)
        } else {
            (
                0,
                count(pending_workers(&self.workers, &self.applies).len()),
            )
        };
        ApplyStatus {
            pending_subtasks,
            pending_results,
            in_flight: apply_in_flight(&self.applies),
            last: self
                .applies
                .iter()
                .max_by_key(|apply| apply.seq)
                .map(apply_brief),
            undoable_apply_id: latest_applied(&self.applies)
                .filter(|apply| undoable(&self.applies, apply))
                .map(|apply| apply.id),
        }
    }

    // ---- detail rows -------------------------------------------------------------------------

    /// The worker views (the leader's included).
    pub(crate) fn worker_views(&self) -> Vec<WorkerView> {
        self.workers
            .iter()
            .map(|worker| {
                let task = worker.task_id.and_then(|id| self.task(id));
                worker_view(worker, task, Some(&self.orchestration), &self.applies)
            })
            .collect()
    }

    /// The apply views, oldest first.
    pub(crate) fn apply_views(&self) -> Vec<ApplyView> {
        self.applies
            .iter()
            .map(|apply| apply_view(apply, &self.applies))
            .collect()
    }

    /// The open notices and the last [`DISMISSED_NOTICES_KEPT`] dismissed ones, oldest first.
    pub(crate) fn notice_views(&self) -> Vec<NoticeView> {
        let dismissed = self
            .notices
            .iter()
            .filter(|notice| notice.dismissed_at.is_some())
            .count();
        let mut skip = dismissed.saturating_sub(DISMISSED_NOTICES_KEPT);
        self.notices
            .iter()
            .filter(|notice| {
                if notice.dismissed_at.is_none() {
                    return true;
                }
                if skip > 0 {
                    skip -= 1;
                    return false;
                }
                true
            })
            .map(notice_view)
            .collect()
    }

    /// The subtask views of a leader orchestration, in plan order.
    pub(crate) fn subtask_views(&self) -> Vec<SubtaskView> {
        if !is_leader_mode(&self.orchestration) {
            return Vec::new();
        }
        let current = self
            .orchestration
            .current_plan_version
            .and_then(|version| self.plan(version));
        let current_body = current.map(Self::plan_body);
        let pending = self
            .orchestration
            .pending_plan_version
            .and_then(|version| self.plan(version));
        let held = match (&current_body, pending) {
            (Some(current), Some(pending)) => {
                crate::orchestrator::held_refs(current, &Self::plan_body(pending))
            }
            _ => std::collections::HashSet::new(),
        };
        let plans_event = self
            .plans
            .iter()
            .map(|p| p.last_event_id)
            .max()
            .unwrap_or(0);
        self.tasks
            .iter()
            .filter(|task| task.reference.is_some())
            .map(|task| {
                self.subtask_view(
                    task,
                    current,
                    current_body.as_ref(),
                    &held,
                    pending.map(|p| p.version),
                    plans_event,
                )
            })
            .collect()
    }

    fn subtask_view(
        &self,
        task: &TaskRow,
        current: Option<&PlanVersionRow>,
        current_body: Option<&PlanBody>,
        held: &std::collections::HashSet<String>,
        pending_version: Option<u32>,
        plans_event: u64,
    ) -> SubtaskView {
        let reference = task.reference.clone().unwrap_or_default();
        let attempts: Vec<&WorkerRow> = self
            .workers
            .iter()
            .filter(|worker| worker.task_id == Some(task.id))
            .collect();
        let latest = attempts.iter().copied().max_by_key(|worker| worker.attempt);
        let dependencies: Vec<&TaskRow> = task
            .depends_on
            .iter()
            .filter_map(|id| self.task(*id))
            .collect();
        let blocked_by: Vec<String> = dependencies
            .iter()
            .filter(|dependency| dependency.accepted_at.is_none())
            .filter_map(|dependency| dependency.reference.clone())
            .collect();
        let conflict = task
            .conflict
            .as_ref()
            .and_then(|value| {
                let worker_id = value.get("worker_id")?.as_str()?.parse().ok()?;
                let files = value
                    .get("files")?
                    .as_array()?
                    .iter()
                    .filter_map(|file| file.as_str().map(str::to_owned))
                    .collect();
                Some(ConflictView { worker_id, files })
            })
            // A new attempt makes an older refusal history.
            .filter(|conflict| latest.is_some_and(|latest| latest.id == conflict.worker_id));

        let ready_or_planned = if blocked_by.is_empty() {
            SubtaskStatus::Ready
        } else {
            SubtaskStatus::Planned
        };
        let status = if task.removed_in_version.is_some() {
            SubtaskStatus::Removed
        } else if task.accepted_at.is_some() {
            SubtaskStatus::Accepted
        } else {
            match latest {
                None => ready_or_planned,
                Some(worker) if worker.state.is_active() => SubtaskStatus::Active,
                Some(worker) => {
                    // The same rules as the dispatcher: an attempt a replan stopped, or one the
                    // current plan marks for a rerun, runs again.
                    let replanned = worker.state == WorkerState::Cancelled
                        && worker.cancel_by == Some(CancelledBy::Replan);
                    let marked = current_body
                        .and_then(|body| body.subtasks.iter().find(|s| s.reference == reference))
                        .is_some_and(|subtask| subtask.rerun)
                        && current
                            .and_then(|plan| plan.decided_at)
                            .is_some_and(|decided| worker.created_at < decided);
                    if replanned || marked {
                        ready_or_planned
                    } else {
                        match worker.state {
                            WorkerState::Succeeded if conflict.is_some() => SubtaskStatus::Conflict,
                            WorkerState::Succeeded => SubtaskStatus::Succeeded,
                            WorkerState::Cancelled => SubtaskStatus::Cancelled,
                            WorkerState::Interrupted | WorkerState::Dormant => {
                                SubtaskStatus::Interrupted
                            }
                            _ => SubtaskStatus::Failed,
                        }
                    }
                }
            }
        };
        let last_event_id = attempts
            .iter()
            .map(|worker| worker.last_event_id)
            .chain(
                dependencies
                    .iter()
                    .map(|dependency| dependency.last_event_id),
            )
            .chain([task.last_event_id, plans_event])
            .max()
            .unwrap_or(0);
        let mut brief = task.brief.clone();
        let mut brief_truncated = false;
        cut_str(&mut brief, &mut brief_truncated);
        SubtaskView {
            id: task.id,
            reference: reference.clone(),
            position: task.position,
            title: task.title.clone(),
            slug: task.slug.clone(),
            brief,
            brief_truncated,
            provider: task.provider.clone(),
            model: task.model.clone(),
            depends_on: dependencies
                .iter()
                .map(|dependency| SubtaskLink {
                    id: dependency.id,
                    reference: dependency.reference.clone().unwrap_or_default(),
                })
                .collect(),
            status,
            blocked_by,
            held_by_version: if held.contains(&reference) && task.removed_in_version.is_none() {
                pending_version
            } else {
                None
            },
            latest_worker_id: latest.map(|worker| worker.id),
            attempts: u32::try_from(attempts.len()).unwrap_or(u32::MAX),
            accepted: task
                .accepted_worker_id
                .zip(task.accepted_at)
                .map(|(worker_id, at)| AcceptedView {
                    worker_id,
                    at,
                    commit: task.accept_commit.clone(),
                }),
            conflict,
            last_event_id,
        }
    }

    /// A plan version; `full` keeps the briefs whole.
    pub(crate) fn plan_view(&self, row: &PlanVersionRow, full: bool) -> PlanVersionView {
        let body = Self::plan_body(row);
        let diff = row
            .based_on
            .and_then(|version| self.plan(version))
            .map(|base| plan_diff(&Self::plan_body(base), &body));
        PlanVersionView {
            orchestration_id: row.orchestration_id,
            version: row.version,
            author: row.author,
            based_on: row.based_on,
            edits_version: row.edits_version,
            rationale: row.rationale.clone(),
            status: row.status,
            feedback: row.feedback.clone(),
            created_at: row.created_at,
            decided_at: row.decided_at,
            subtasks: body
                .subtasks
                .into_iter()
                .map(|subtask| {
                    let mut brief = subtask.brief;
                    let mut brief_truncated = false;
                    if !full {
                        cut_str(&mut brief, &mut brief_truncated);
                    }
                    PlanSubtaskView {
                        reference: subtask.reference,
                        title: subtask.title,
                        brief,
                        brief_truncated,
                        provider: subtask.provider,
                        model: subtask.model,
                        depends_on: subtask.depends_on,
                        rerun: subtask.rerun,
                    }
                })
                .collect(),
            diff,
            last_event_id: row.last_event_id,
        }
    }

    pub(crate) fn question_view(&self, row: &QuestionRow) -> QuestionView {
        let worker = self
            .workers
            .iter()
            .find(|worker| worker.id == row.asked_by_worker_id);
        let task = worker
            .and_then(|worker| worker.task_id)
            .and_then(|id| self.task(id));
        QuestionView {
            id: row.id,
            orchestration_id: row.orchestration_id,
            reference: row.reference.clone(),
            asked_by: QuestionAsker {
                worker_id: row.asked_by_worker_id,
                role: worker.map_or(WorkerRole::Leader, |worker| worker.role),
                subtask_ref: task.and_then(|task| task.reference.clone()),
                subtask_title: task.map(|task| task.title.clone()),
            },
            addressed_to: row.addressed_to,
            forwards_question_id: row.forwards_question_id,
            question: row.question.clone(),
            context: row.context.clone(),
            suggestion: row.suggestion.clone(),
            state: row.state,
            answer: row.answer.clone(),
            answered_by: row.answered_by,
            close_reason: row.close_reason.clone(),
            created_at: row.created_at,
            answered_at: row.answered_at,
            last_event_id: row.last_event_id,
        }
    }

    pub(crate) fn check_view(&self, row: &CheckRow) -> CheckView {
        let results: Vec<CheckCommandResult> =
            serde_json::from_value(row.results.clone()).unwrap_or_else(|error| {
                tracing::error!(%error, check = %row.reference, "stored check results cannot be read");
                Vec::new()
            });
        CheckView {
            id: row.id,
            orchestration_id: row.orchestration_id,
            reference: row.reference.clone(),
            commands: row.commands.clone(),
            state: row.state,
            results: results
                .into_iter()
                .enumerate()
                .map(|(index, result)| {
                    let (output, cut) = tail_str(&result.output, CHECK_OUTPUT_BYTES);
                    CheckCommandView {
                        output_seq: u32::try_from(index).ok().and_then(|index| {
                            self.check_seqs.get(&(row.id.to_string(), index)).copied()
                        }),
                        command: result.command,
                        exit_code: result.exit_code,
                        signal: result.signal,
                        duration_ms: result.duration_ms,
                        timed_out: result.timed_out,
                        output,
                        output_truncated: cut || result.output_truncated,
                    }
                })
                .collect(),
            requested_at: row.requested_at,
            ended_at: row.ended_at,
            last_event_id: row.last_event_id,
        }
    }

    pub(crate) fn summary_view(row: &SummaryRow) -> ReviewSummaryView {
        let body: SummaryBody = serde_json::from_value(row.body.clone()).unwrap_or_else(|error| {
            tracing::error!(%error, round = row.round, "a stored review summary cannot be read");
            SummaryBody {
                subtasks: Vec::new(),
                checks: Vec::new(),
                known_issues: String::new(),
                verdict: None,
                recommendation: String::new(),
            }
        });
        ReviewSummaryView {
            id: row.id,
            orchestration_id: row.orchestration_id,
            round: row.round,
            plan_version: row.plan_version,
            body,
            changed_files: row.changed_files.clone(),
            branch_commit: row.branch_commit.clone(),
            state: row.state,
            feedback: row.feedback.clone(),
            created_at: row.created_at,
            decided_at: row.decided_at,
            last_event_id: row.last_event_id,
        }
    }

    /// The view of a `user_message` inbox row; the other notices are Briareu's own words to
    /// the leader and are not views.
    pub(crate) fn message_view(row: &InboxRow) -> Option<LeaderMessageView> {
        if row.kind != "user_message" {
            return None;
        }
        Some(LeaderMessageView {
            id: row.id,
            orchestration_id: row.orchestration_id,
            seq: row.seq,
            text: row
                .body
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            created_at: row.created_at,
            delivered_at: row.delivered_at,
            settled_at: row.settled_at,
            last_event_id: row.last_event_id,
        })
    }

    /// The detail of the orchestration at `cursor`.
    pub(crate) fn detail(&self, repo_present: bool, cursor: u64) -> OrchestrationDetail {
        let manual = !is_leader_mode(&self.orchestration);
        OrchestrationDetail {
            cursor,
            summary: self.summary(repo_present),
            tasks: if manual {
                self.tasks.iter().map(task_view).collect()
            } else {
                Vec::new()
            },
            workers: self.worker_views(),
            subtasks: self.subtask_views(),
            plans: self
                .plans
                .iter()
                .map(|plan| self.plan_view(plan, false))
                .collect(),
            questions: self
                .questions
                .iter()
                .map(|q| self.question_view(q))
                .collect(),
            checks: self.checks.iter().map(|c| self.check_view(c)).collect(),
            summaries: self.summaries.iter().map(Self::summary_view).collect(),
            leader_messages: self.inbox.iter().filter_map(Self::message_view).collect(),
            applies: self.apply_views(),
            notices: self.notice_views(),
        }
    }
}

// ---- applies and notices ----------------------------------------------------------------------

/// An apply or undo of the orchestration is running (or was cut short and waits for recovery).
fn apply_in_flight(applies: &[ApplyRow]) -> bool {
    applies
        .iter()
        .any(|apply| matches!(apply.state, ApplyState::Applying | ApplyState::Undoing))
}

/// Whether Undo may revert `apply` now: the orchestrator's rule (`undo_blocker`) and nothing
/// running. Whether the repository is still there is checked when Undo is asked.
fn undoable(applies: &[ApplyRow], apply: &ApplyRow) -> bool {
    !apply_in_flight(applies) && undo_blocker(applies, apply).is_none()
}

fn apply_brief(apply: &ApplyRow) -> ApplyBrief {
    let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    ApplyBrief {
        id: apply.id,
        seq: apply.seq,
        state: apply.state,
        subtasks: count(apply.subtasks.len()),
        files: count(apply.files.len()),
        with_markers: count(
            apply
                .files
                .iter()
                .filter(|file| file.outcome == FileOutcome::ConflictMarkers)
                .count(),
        ),
        applied_at: apply.applied_at,
        undone_at: apply.undone_at,
    }
}

/// The view of an apply; `all` is every apply of its orchestration (for `undoable`).
pub(crate) fn apply_view(apply: &ApplyRow, all: &[ApplyRow]) -> ApplyView {
    ApplyView {
        id: apply.id,
        orchestration_id: apply.orchestration_id,
        seq: apply.seq,
        source: apply.source,
        worker_id: apply.worker_id,
        state: apply.state,
        mode: apply.mode,
        folder: apply.folder.clone(),
        folder_branch: apply.folder_branch.clone(),
        folder_head: apply.folder_head.clone(),
        from_commit: apply.from_commit.clone(),
        to_commit: apply.to_commit.clone(),
        included_uncommitted: apply.included_uncommitted,
        subtasks: apply.subtasks.clone(),
        files: apply.files.clone(),
        rollback: apply.rollback.clone(),
        undo: apply.undo_report.clone(),
        created_at: apply.created_at,
        applied_at: apply.applied_at,
        undone_at: apply.undone_at,
        conflicts_confirmed_at: (apply.mode == ApplyMode::ConflictMarkers)
            .then_some(apply.created_at),
        undoable: undoable(all, apply),
        last_event_id: apply.last_event_id,
    }
}

pub(crate) fn notice_view(notice: &NoticeRow) -> NoticeView {
    let body = &notice.body;
    NoticeView {
        id: notice.id,
        orchestration_id: notice.orchestration_id,
        kind: notice.kind,
        worker_id: notice.worker_id,
        apply_id: notice.apply_id,
        files: body.files.clone(),
        command: body.command.clone(),
        reach: body.reach.clone(),
        refs: body.refs.clone(),
        head: body.head.clone(),
        message: body.message.clone(),
        created_at: notice.created_at,
        dismissed_at: notice.dismissed_at,
        last_event_id: notice.last_event_id,
    }
}

/// One apply with its orchestration's others (for `undoable`); `None` when it does not exist.
pub(crate) fn apply_by_id(conn: &Connection, id: ApplyId) -> rusqlite::Result<Option<ApplyView>> {
    let tx = conn.unchecked_transaction()?;
    let Some(apply) = read::apply(&tx, id)? else {
        return Ok(None);
    };
    let all = read::applies(&tx, apply.orchestration_id)?;
    Ok(Some(apply_view(&apply, &all)))
}

/// Where a leader orchestration is (spec 7): a terminal phase, the leader `interrupted`, the
/// leader `failed`, a pending plan, then the phase.
fn stage_of(row: &OrchestrationRow, leader: &WorkerRow) -> Option<OrchestrationStage> {
    let phase = row.phase?;
    Some(match phase {
        OrchestrationPhase::Completed => OrchestrationStage::Completed,
        OrchestrationPhase::Cancelled => OrchestrationStage::Cancelled,
        _ if leader.state == WorkerState::Interrupted => OrchestrationStage::Interrupted,
        _ if leader.state == WorkerState::Failed => OrchestrationStage::LeaderStopped,
        _ if row.pending_plan_version.is_some() => OrchestrationStage::AwaitingApproval,
        OrchestrationPhase::Planning => OrchestrationStage::Planning,
        OrchestrationPhase::Running => OrchestrationStage::Running,
        OrchestrationPhase::Reviewing => OrchestrationStage::Reviewing,
        OrchestrationPhase::AwaitingReview => OrchestrationStage::AwaitingReview,
    })
}

fn leader_brief(leader: &WorkerRow) -> LeaderBrief {
    LeaderBrief {
        worker_id: leader.id,
        provider: leader.provider.clone(),
        model: leader.model.clone(),
        state: leader.state,
        usage: leader.usage,
        usage_final: leader.usage_final,
        cost_usd: leader.cost_usd,
        cost_final: leader.cost_final,
    }
}

// ---- blocking reads ---------------------------------------------------------------------------

/// What the worker views of one orchestration are made of.
struct Loaded {
    row: OrchestrationRow,
    tasks: Vec<TaskRow>,
    applies: Vec<ApplyRow>,
}

/// Per-call cache of orchestration rows, their tasks and their applies.
#[derive(Default)]
pub(crate) struct Reader {
    cache: HashMap<OrchestrationId, Loaded>,
}

impl Reader {
    fn load(
        &mut self,
        conn: &Connection,
        id: OrchestrationId,
    ) -> rusqlite::Result<Option<&Loaded>> {
        if let std::collections::hash_map::Entry::Vacant(slot) = self.cache.entry(id) {
            let Some(row) = read::orchestration(conn, id)? else {
                return Ok(None);
            };
            let tasks = read::tasks(conn, id)?;
            let applies = read::applies(conn, id)?;
            slot.insert(Loaded {
                row,
                tasks,
                applies,
            });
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
            let task = loaded.and_then(|loaded| {
                loaded
                    .tasks
                    .iter()
                    .find(|task| Some(task.id) == worker.task_id)
            });
            views.push(worker_view(
                worker,
                task,
                loaded.map(|loaded| &loaded.row),
                loaded.map_or(&[][..], |loaded| &loaded.applies),
            ));
        }
        Ok(views)
    }
}

/// The summary of one orchestration, with its rows read now.
pub(crate) fn summary_of(
    conn: &Connection,
    row: &OrchestrationRow,
) -> rusqlite::Result<OrchestrationSummary> {
    Ok(Rows::load(conn, row, false)?.summary(repo_present_blocking(Path::new(&row.repo_path))))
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
    Ok(Rows::load(conn, row, true)?
        .detail(repo_present_blocking(Path::new(&row.repo_path)), cursor))
}

/// The detail of rows already in hand (the creation answers); no plans, questions or checks
/// exist yet.
pub(crate) fn detail_from_rows(
    cursor: u64,
    row: &OrchestrationRow,
    tasks: &[TaskRow],
    workers: &[WorkerRow],
    first_commit: Option<FirstCommitRow>,
) -> OrchestrationDetail {
    Rows {
        first_commit,
        ..Rows::manual(row.clone(), tasks.to_vec(), workers.to_vec())
    }
    .detail(repo_present_blocking(Path::new(&row.repo_path)), cursor)
}

/// A plan version in full (briefs never cut); `None` when the orchestration or the version does
/// not exist.
pub(crate) fn plan_version(
    conn: &Connection,
    id: OrchestrationId,
    version: u32,
) -> rusqlite::Result<Option<PlanVersionView>> {
    let tx = conn.unchecked_transaction()?;
    let Some(row) = read::orchestration(&tx, id)? else {
        return Ok(None);
    };
    let rows = Rows::load(&tx, &row, false)?;
    Ok(rows
        .plans
        .iter()
        .find(|plan| plan.version == version)
        .map(|plan| rows.plan_view(plan, true)))
}

/// One question, with who asked it; `None` when it does not exist.
pub(crate) fn question(
    conn: &Connection,
    id: crate::id::QuestionId,
) -> rusqlite::Result<Option<QuestionView>> {
    let tx = conn.unchecked_transaction()?;
    let Some(question) = read::question(&tx, id)? else {
        return Ok(None);
    };
    let Some(row) = read::orchestration(&tx, question.orchestration_id)? else {
        return Ok(None);
    };
    let rows = Rows::load(&tx, &row, true)?;
    Ok(Some(rows.question_view(&question)))
}

/// One message to the leader; `None` when it does not exist.
pub(crate) fn leader_message(
    conn: &Connection,
    id: crate::id::InboxId,
) -> rusqlite::Result<Option<LeaderMessageView>> {
    Ok(read::inbox_row(conn, id)?.and_then(|row| Rows::message_view(&row)))
}

/// The Claude Code version of the newest `init` line any worker printed; `None` before the
/// first run (nothing is started to find out).
pub(crate) fn claude_version(conn: &Connection) -> rusqlite::Result<Option<String>> {
    use rusqlite::OptionalExtension;
    conn.prepare_cached(
        "SELECT json_extract(payload, '$.cli_version') FROM events \
             WHERE source = 'agent' AND kind = 'session_started' \
               AND json_extract(payload, '$.cli_version') IS NOT NULL \
             ORDER BY id DESC LIMIT 1",
    )?
    .query_row([], |row| row.get::<_, String>(0))
    .optional()
}
