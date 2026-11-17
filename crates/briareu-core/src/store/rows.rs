//! Row structs: one field per column, as read back from SQLite, plus the inputs the writer
//! accepts to create rows and to patch their columns. The API maps rows to views.
//!
//! The leader tables (migration 0002) are new in phase 2a. Their JSON columns whose types come
//! with the conductor (plan bodies, notices, check results, summaries) are kept as
//! `serde_json::Value` until those types exist.
#![cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "phase 2a step 3: the conductor (step 9) is the first user of the leader rows"
    )
)]

use crate::adapter::ConfigSource;
use crate::event::{LoadedConfig, PermissionDenial, TokenUsage};
use crate::id::{
    ApplyId, CheckId, FirstCommitId, InboxId, NoticeId, OrchestrationId, QuestionId, SummaryId,
    TaskId, WorkerId,
};
use crate::log::{
    AppliedFile, AppliedSubtask, BranchFile, ChangedFile, LastStep, NoticeBody, RollbackReport,
    UndoReport, WorkerHint,
};
use crate::state::{CancelledBy, WorkerFailureReason, WorkerRole, WorkerState};

text_enum! {
    /// How much a worker may do without asking (rule 9). Named `OrchestrationPermissionMode`
    /// in TypeScript because `adapter::PermissionMode` (which also has `plan`) owns the plain
    /// name; an orchestration can only choose between these two.
    #[derive(ts_rs::TS)]
    #[ts(export, rename = "OrchestrationPermissionMode")]
    pub enum PermissionMode {
        AcceptEdits => "accept_edits",
        BypassPermissions => "bypass_permissions",
    }
}

text_enum! {
    /// Whether an orchestration is hand-planned (phase 1) or run by a leader (phase 2a).
    #[derive(ts_rs::TS)]
    #[ts(export)]
    pub enum OrchestrationMode {
        Manual => "manual",
        Leader => "leader",
    }
}

text_enum! {
    /// Where a leader orchestration is (spec 3.2). `NULL` in manual mode.
    pub enum OrchestrationPhase {
        Planning => "planning",
        Running => "running",
        Reviewing => "reviewing",
        AwaitingReview => "awaiting_review",
        Completed => "completed",
        Cancelled => "cancelled",
    }
}

impl OrchestrationPhase {
    /// `completed` and `cancelled` end a leader orchestration and set its `finished_at`.
    pub(crate) const fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Cancelled)
    }
}

text_enum! {
    /// The two sides of a conversation: who wrote a plan, who a question is addressed to, who
    /// answered it.
    #[derive(ts_rs::TS)]
    #[ts(export)]
    pub enum Party {
        Leader => "leader",
        User => "user",
    }
}

text_enum! {
    /// Where a plan version is in its life.
    #[derive(ts_rs::TS)]
    #[ts(export)]
    pub enum PlanStatus {
        Pending => "pending",
        Approved => "approved",
        Rejected => "rejected",
        Edited => "edited",
        Superseded => "superseded",
    }
}

text_enum! {
    /// Whether a question still waits for an answer.
    #[derive(ts_rs::TS)]
    #[ts(export)]
    pub enum QuestionState {
        Open => "open",
        Answered => "answered",
        Closed => "closed",
    }
}

text_enum! {
    /// Where a check run is.
    #[derive(ts_rs::TS)]
    #[ts(export)]
    pub enum CheckState {
        Running => "running",
        Finished => "finished",
        Cancelled => "cancelled",
        Interrupted => "interrupted",
    }
}

text_enum! {
    /// Where a review summary is.
    #[derive(ts_rs::TS)]
    #[ts(export)]
    pub enum SummaryState {
        Pending => "pending",
        Approved => "approved",
        ChangesRequested => "changes_requested",
    }
}

text_enum! {
    /// What an apply carries to the folder.
    #[derive(ts_rs::TS)]
    #[ts(export)]
    pub enum ApplySource {
        /// The accepted work of a leader orchestration.
        Orchestration => "orchestration",
        /// One worker of a manual orchestration.
        Worker => "worker",
    }
}

text_enum! {
    /// How conflicts were treated (rule 9).
    #[derive(ts_rs::TS)]
    #[ts(export)]
    pub enum ApplyMode {
        Clean => "clean",
        ConflictMarkers => "conflict_markers",
    }
}

text_enum! {
    /// Where an apply is. At most one apply of an orchestration is `applying` or `undoing`.
    #[derive(ts_rs::TS)]
    #[ts(export)]
    pub enum ApplyState {
        Applying => "applying",
        Applied => "applied",
        RolledBack => "rolled_back",
        Undoing => "undoing",
        Undone => "undone",
    }
}

text_enum! {
    /// What a notice in Needs you is about.
    #[derive(ts_rs::TS)]
    #[ts(export)]
    pub enum NoticeKind {
        ConflictMarkers => "conflict_markers",
        GitRemoteCommand => "git_remote_command",
        RepositoryChanged => "repository_changed",
        RepositoryUnchecked => "repository_unchecked",
    }
}

/// The leader-only columns of an orchestration (`mode = 'leader'`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LeaderSetup {
    pub(crate) leader_provider: String,
    /// `None` = the CLI default.
    pub(crate) leader_model: Option<String>,
    pub(crate) orchestration_branch: String,
    pub(crate) orchestration_worktree: String,
    /// The commit the orchestration branch starts at (the base commit).
    pub(crate) orchestration_tip: String,
}

/// A row of `orchestrations`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct OrchestrationRow {
    pub(crate) id: OrchestrationId,
    pub(crate) short_id: String,
    pub(crate) goal: String,
    pub(crate) repo_path: String,
    pub(crate) base_commit: String,
    pub(crate) base_ref: Option<String>,
    pub(crate) dirty_at_start: bool,
    pub(crate) provider: String,
    pub(crate) model: Option<String>,
    pub(crate) concurrency: u8,
    pub(crate) permission_mode: PermissionMode,
    pub(crate) allowed_commands: Vec<String>,
    pub(crate) created_at: u64,
    pub(crate) finished_at: Option<u64>,
    pub(crate) last_event_id: u64,
    pub(crate) mode: OrchestrationMode,
    /// `None` in manual mode.
    pub(crate) phase: Option<OrchestrationPhase>,
    pub(crate) leader_provider: Option<String>,
    pub(crate) leader_model: Option<String>,
    pub(crate) orchestration_branch: Option<String>,
    pub(crate) orchestration_worktree: Option<String>,
    pub(crate) orchestration_tip: Option<String>,
    /// The approved plan version.
    pub(crate) current_plan_version: Option<u32>,
    /// The plan version waiting for the user.
    pub(crate) pending_plan_version: Option<u32>,
    /// JSON `CleanupReport` (rule 35).
    pub(crate) cleanup: Option<serde_json::Value>,
    pub(crate) merged_at: Option<u64>,
    pub(crate) merge_commit: Option<String>,
    /// The user let agents use git remotes (rule 2c); fixed at creation.
    pub(crate) allow_git_remotes: bool,
    /// The configuration the workers load (rule 4); fixed at creation.
    pub(crate) workers_config: ConfigSource,
    /// The leader's configuration; `None` in manual mode. Fixed at creation.
    pub(crate) leader_config: Option<ConfigSource>,
}

/// A row of `tasks`. Also the input for creating one.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TaskRow {
    pub(crate) id: TaskId,
    pub(crate) orchestration_id: OrchestrationId,
    /// `s3` in leader mode, `None` in manual mode.
    pub(crate) reference: Option<String>,
    pub(crate) position: u32,
    pub(crate) title: String,
    /// Fixed at creation.
    pub(crate) slug: String,
    pub(crate) brief: String,
    pub(crate) provider: String,
    pub(crate) model: Option<String>,
    pub(crate) depends_on: Vec<TaskId>,
    pub(crate) added_in_version: Option<u32>,
    pub(crate) changed_in_version: Option<u32>,
    /// `None` while the subtask is in the current plan.
    pub(crate) removed_in_version: Option<u32>,
    pub(crate) accepted_worker_id: Option<WorkerId>,
    pub(crate) accepted_at: Option<u64>,
    /// The merge commit; `None` when nothing was merged.
    pub(crate) accept_commit: Option<String>,
    /// JSON `{ worker_id, files[] }` of the last refused acceptance.
    pub(crate) conflict: Option<serde_json::Value>,
    /// Set by the writer; ignored on insert.
    pub(crate) last_event_id: u64,
}

impl TaskRow {
    /// A phase 1 subtask: written by the user, no ref, no dependencies, no plan versions.
    ///
    /// It takes the provider and model of the orchestration, as every phase 1 worker does.
    pub(crate) fn manual(
        id: TaskId,
        orchestration: &OrchestrationInsert,
        position: u32,
        title: String,
        slug: String,
        brief: String,
    ) -> Self {
        Self {
            id,
            orchestration_id: orchestration.id,
            reference: None,
            position,
            title,
            slug,
            brief,
            provider: orchestration.provider.clone(),
            model: orchestration.model.clone(),
            depends_on: Vec::new(),
            added_in_version: None,
            changed_in_version: None,
            removed_in_version: None,
            accepted_worker_id: None,
            accepted_at: None,
            accept_commit: None,
            conflict: None,
            last_event_id: 0,
        }
    }
}

/// Optional column updates for one task. `None` leaves the column as it is. The columns that can
/// be cleared again (`Option<Option<_>>`) set `NULL` with `Some(None)`.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct TaskPatch {
    pub(crate) position: Option<u32>,
    pub(crate) title: Option<String>,
    pub(crate) brief: Option<String>,
    pub(crate) provider: Option<String>,
    pub(crate) model: Option<Option<String>>,
    pub(crate) depends_on: Option<Vec<TaskId>>,
    pub(crate) changed_in_version: Option<u32>,
    pub(crate) removed_in_version: Option<Option<u32>>,
    pub(crate) accepted_worker_id: Option<WorkerId>,
    pub(crate) accepted_at: Option<u64>,
    pub(crate) accept_commit: Option<String>,
    pub(crate) conflict: Option<Option<serde_json::Value>>,
}

/// Why a worker failed, with the message shown next to it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, ts_rs::TS)]
#[ts(export)]
pub struct WorkerFailure {
    pub reason: WorkerFailureReason,
    pub message: Option<String>,
}

/// A row of `workers`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WorkerRow {
    pub(crate) id: WorkerId,
    pub(crate) orchestration_id: OrchestrationId,
    /// `None` for the leader.
    pub(crate) task_id: Option<TaskId>,
    pub(crate) provider: String,
    pub(crate) model: Option<String>,
    pub(crate) state: WorkerState,
    pub(crate) failure: Option<WorkerFailure>,
    pub(crate) branch: String,
    pub(crate) worktree_path: String,
    pub(crate) pid: Option<u32>,
    pub(crate) session_id: Option<String>,
    pub(crate) exit_code: Option<i32>,
    pub(crate) exit_signal: Option<i32>,
    pub(crate) started_at: Option<u64>,
    pub(crate) ended_at: Option<u64>,
    pub(crate) cancel_requested_at: Option<u64>,
    pub(crate) usage: TokenUsage,
    pub(crate) usage_final: bool,
    /// `None` = unknown.
    pub(crate) cost_usd: Option<f64>,
    pub(crate) cost_final: bool,
    pub(crate) last_step: Option<LastStep>,
    pub(crate) denials: Vec<PermissionDenial>,
    /// `None` until computed after the worker ended.
    pub(crate) changed_files: Option<Vec<ChangedFile>>,
    pub(crate) hints: Vec<WorkerHint>,
    pub(crate) created_at: u64,
    pub(crate) last_event_id: u64,
    pub(crate) role: WorkerRole,
    /// Workers: the attempt number for the task. Leader: how many times it was launched.
    pub(crate) attempt: u32,
    /// The commit the worktree was created from.
    pub(crate) base_commit: Option<String>,
    pub(crate) cancel_by: Option<CancelledBy>,
    /// The leader's reason for cancelling (rule 22).
    pub(crate) cancel_message: Option<String>,
    pub(crate) waiting_question_id: Option<QuestionId>,
    pub(crate) waiting_since: Option<u64>,
    /// The commit Briareu made from changes the worker left uncommitted (rule 17).
    pub(crate) leftover_commit: Option<String>,
    /// The worktree `HEAD` after the worker's changes were recorded; `None` before schema v6 or
    /// when git could not tell.
    pub(crate) result_commit: Option<String>,
    /// The worktree held changes beyond `result_commit` (a manual worker's untracked or
    /// modified files).
    pub(crate) result_uncommitted: bool,
    /// What the agent reported loading (the newest report); `None` until it reports one.
    pub(crate) loaded: Option<LoadedConfig>,
}

/// A raw stdout line as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RawLine {
    pub(crate) worker_id: WorkerId,
    pub(crate) line_seq: u64,
    pub(crate) received_at: u64,
    /// The exact bytes, without the trailing newline.
    pub(crate) bytes: Vec<u8>,
    pub(crate) truncated: bool,
}

/// Columns of a new orchestration. `finished_at` and `last_event_id` are set by the writer.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct OrchestrationInsert {
    pub(crate) id: OrchestrationId,
    pub(crate) short_id: String,
    pub(crate) goal: String,
    pub(crate) repo_path: String,
    pub(crate) base_commit: String,
    pub(crate) base_ref: Option<String>,
    pub(crate) dirty_at_start: bool,
    pub(crate) provider: String,
    pub(crate) model: Option<String>,
    pub(crate) concurrency: u8,
    pub(crate) permission_mode: PermissionMode,
    pub(crate) allowed_commands: Vec<String>,
    /// Rule 2c: agents may use git remotes. Stored once, never updated.
    pub(crate) allow_git_remotes: bool,
    /// Rule 4: the configuration the workers load. Stored once, never updated.
    pub(crate) workers_config: ConfigSource,
    /// The leader's configuration; `Some` exactly for a leader orchestration. Never updated.
    pub(crate) leader_config: Option<ConfigSource>,
    pub(crate) created_at: u64,
    /// `Some` makes it a leader orchestration (`mode = 'leader'`, `phase = 'planning'`).
    pub(crate) leader: Option<LeaderSetup>,
}

/// Columns of a new worker. A worker starts `queued` and the leader `starting`; the writer adds
/// the first `state_changed` entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WorkerInsert {
    pub(crate) id: WorkerId,
    pub(crate) orchestration_id: OrchestrationId,
    /// `None` exactly for the leader.
    pub(crate) task_id: Option<TaskId>,
    pub(crate) role: WorkerRole,
    pub(crate) provider: String,
    pub(crate) model: Option<String>,
    pub(crate) branch: String,
    pub(crate) worktree_path: String,
    pub(crate) created_at: u64,
    /// Per task for workers (1 for the first run); 1 for the leader's first launch.
    pub(crate) attempt: u32,
    /// The commit the worktree is created from.
    pub(crate) base_commit: Option<String>,
}

/// Optional column updates for one worker. `None` leaves the column as it is; `Some` replaces
/// it (a list or struct replaces the whole stored value).
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct WorkerPatch {
    pub(crate) model: Option<String>,
    pub(crate) pid: Option<u32>,
    pub(crate) session_id: Option<String>,
    pub(crate) exit_code: Option<i32>,
    pub(crate) exit_signal: Option<i32>,
    pub(crate) started_at: Option<u64>,
    pub(crate) ended_at: Option<u64>,
    pub(crate) cancel_requested_at: Option<u64>,
    pub(crate) usage: Option<TokenUsage>,
    pub(crate) usage_final: Option<bool>,
    pub(crate) cost_usd: Option<f64>,
    pub(crate) cost_final: Option<bool>,
    pub(crate) last_step: Option<LastStep>,
    pub(crate) denials: Option<Vec<PermissionDenial>>,
    pub(crate) changed_files: Option<Vec<ChangedFile>>,
    pub(crate) hints: Option<Vec<WorkerHint>>,
    pub(crate) failure: Option<WorkerFailure>,
    pub(crate) attempt: Option<u32>,
    pub(crate) base_commit: Option<String>,
    pub(crate) cancel_by: Option<CancelledBy>,
    pub(crate) cancel_message: Option<String>,
    /// `Some(None)` clears the column.
    pub(crate) waiting_question_id: Option<Option<QuestionId>>,
    /// `Some(None)` clears the column.
    pub(crate) waiting_since: Option<Option<u64>>,
    pub(crate) leftover_commit: Option<String>,
    pub(crate) result_commit: Option<String>,
    pub(crate) result_uncommitted: Option<bool>,
    /// The newest `ConfigLoaded` report; replaces the stored one.
    pub(crate) loaded: Option<LoadedConfig>,
}

impl WorkerPatch {
    /// A patch that changes nothing.
    pub(crate) fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// Optional column updates for one orchestration. `finished_at` is not here: the writer sets it
/// when `phase` becomes `completed` or `cancelled`.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct OrchestrationPatch {
    pub(crate) phase: Option<OrchestrationPhase>,
    pub(crate) orchestration_tip: Option<String>,
    pub(crate) current_plan_version: Option<u32>,
    /// `Some(None)` clears the column.
    pub(crate) pending_plan_version: Option<Option<u32>>,
    pub(crate) cleanup: Option<serde_json::Value>,
    pub(crate) merged_at: Option<u64>,
    pub(crate) merge_commit: Option<String>,
}

/// A row of `plan_versions`. Also the input for creating one.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlanVersionRow {
    pub(crate) orchestration_id: OrchestrationId,
    /// 1-based per orchestration.
    pub(crate) version: u32,
    pub(crate) author: Party,
    /// The approved version it changes; `None` for the first plan.
    pub(crate) based_on: Option<u32>,
    /// The proposal a user edit started from.
    pub(crate) edits_version: Option<u32>,
    pub(crate) rationale: String,
    /// JSON `PlanBody`.
    pub(crate) plan: serde_json::Value,
    pub(crate) status: PlanStatus,
    pub(crate) feedback: Option<String>,
    pub(crate) created_at: u64,
    pub(crate) decided_at: Option<u64>,
    /// Set by the writer; ignored on insert.
    pub(crate) last_event_id: u64,
}

/// Optional column updates for one plan version.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct PlanVersionPatch {
    pub(crate) status: Option<PlanStatus>,
    pub(crate) feedback: Option<String>,
    pub(crate) decided_at: Option<u64>,
}

/// A row of `questions`. Also the input for creating one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct QuestionRow {
    pub(crate) id: QuestionId,
    pub(crate) orchestration_id: OrchestrationId,
    /// `q4`.
    pub(crate) reference: String,
    /// The leader row or a worker.
    pub(crate) asked_by_worker_id: WorkerId,
    pub(crate) addressed_to: Party,
    pub(crate) forwards_question_id: Option<QuestionId>,
    pub(crate) question: String,
    /// Why it is asked (rule 28).
    pub(crate) context: Option<String>,
    /// The answer the leader proposes (a question to the user only).
    pub(crate) suggestion: Option<String>,
    /// The MCP tool call this question blocks, `_meta["claudecode/toolUseId"]`.
    pub(crate) tool_use_id: Option<String>,
    pub(crate) state: QuestionState,
    pub(crate) answer: Option<String>,
    pub(crate) answered_by: Option<Party>,
    /// `worker_ended`, `removed_by_replan` or `orchestration_ended`.
    pub(crate) close_reason: Option<String>,
    pub(crate) created_at: u64,
    pub(crate) answered_at: Option<u64>,
    /// Set by the writer; ignored on insert.
    pub(crate) last_event_id: u64,
}

/// Optional column updates for one question.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct QuestionPatch {
    pub(crate) state: Option<QuestionState>,
    pub(crate) answer: Option<String>,
    pub(crate) answered_by: Option<Party>,
    pub(crate) close_reason: Option<String>,
    pub(crate) answered_at: Option<u64>,
}

/// A row of `leader_inbox`: something Briareu tells the leader. Also the input for creating one.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct InboxRow {
    pub(crate) id: InboxId,
    pub(crate) orchestration_id: OrchestrationId,
    /// Delivery order, from 1.
    pub(crate) seq: u32,
    /// The `LeaderNotice` kind.
    pub(crate) kind: String,
    /// JSON `LeaderNotice`.
    pub(crate) body: serde_json::Value,
    pub(crate) created_at: u64,
    /// Written to the leader's stdin.
    pub(crate) delivered_at: Option<u64>,
    /// The leader launch that received it.
    pub(crate) delivered_run: Option<u32>,
    /// A `result` line followed the delivery.
    pub(crate) settled_at: Option<u64>,
    /// Set by the writer; ignored on insert.
    pub(crate) last_event_id: u64,
}

/// Optional column updates for one inbox row.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct InboxPatch {
    pub(crate) delivered_at: Option<u64>,
    pub(crate) delivered_run: Option<u32>,
    pub(crate) settled_at: Option<u64>,
}

/// A row of `checks`. Also the input for creating one.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CheckRow {
    pub(crate) id: CheckId,
    pub(crate) orchestration_id: OrchestrationId,
    /// `c2`.
    pub(crate) reference: String,
    pub(crate) commands: Vec<String>,
    pub(crate) state: CheckState,
    /// JSON `CheckCommandResult[]`.
    pub(crate) results: serde_json::Value,
    pub(crate) requested_at: u64,
    pub(crate) ended_at: Option<u64>,
    /// Set by the writer; ignored on insert.
    pub(crate) last_event_id: u64,
}

/// Optional column updates for one check.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct CheckPatch {
    pub(crate) state: Option<CheckState>,
    pub(crate) results: Option<serde_json::Value>,
    pub(crate) ended_at: Option<u64>,
}

/// A row of `review_summaries`. Also the input for creating one.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SummaryRow {
    pub(crate) id: SummaryId,
    pub(crate) orchestration_id: OrchestrationId,
    /// 1, 2, ... (rule 34).
    pub(crate) round: u32,
    pub(crate) plan_version: u32,
    /// JSON `SummaryBody` (rule 32).
    pub(crate) body: serde_json::Value,
    /// Orchestration branch against the base.
    pub(crate) changed_files: Vec<BranchFile>,
    /// The tip the summary describes.
    pub(crate) branch_commit: String,
    pub(crate) state: SummaryState,
    pub(crate) feedback: Option<String>,
    pub(crate) created_at: u64,
    pub(crate) decided_at: Option<u64>,
    /// Set by the writer; ignored on insert.
    pub(crate) last_event_id: u64,
}

/// Optional column updates for one review summary.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SummaryPatch {
    pub(crate) state: Option<SummaryState>,
    pub(crate) feedback: Option<String>,
    pub(crate) decided_at: Option<u64>,
}

/// A row of `applies`. Also the input for creating one (in `applying`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ApplyRow {
    pub(crate) id: ApplyId,
    pub(crate) orchestration_id: OrchestrationId,
    /// 1-based per orchestration.
    pub(crate) seq: u32,
    pub(crate) source: ApplySource,
    /// The worker of a manual apply.
    pub(crate) worker_id: Option<WorkerId>,
    /// `repo_path` at apply time.
    pub(crate) folder: String,
    /// The folder's `HEAD` before the apply; `None` when unborn.
    pub(crate) folder_head: Option<String>,
    /// `None` when detached.
    pub(crate) folder_branch: Option<String>,
    pub(crate) from_commit: String,
    /// `None` for a manual worktree snapshot without a branch commit.
    pub(crate) to_commit: Option<String>,
    /// Manual: worktree files beyond the branch tip.
    pub(crate) included_uncommitted: bool,
    pub(crate) mode: ApplyMode,
    pub(crate) state: ApplyState,
    pub(crate) subtasks: Vec<AppliedSubtask>,
    pub(crate) files: Vec<AppliedFile>,
    pub(crate) rollback: Option<RollbackReport>,
    pub(crate) undo_report: Option<UndoReport>,
    pub(crate) snapshot_dir: String,
    pub(crate) snapshot_pruned: bool,
    pub(crate) created_at: u64,
    pub(crate) applied_at: Option<u64>,
    pub(crate) undone_at: Option<u64>,
    /// Set by the writer; ignored on insert.
    pub(crate) last_event_id: u64,
}

/// Optional column updates for one apply. Everything else is fixed when the row is inserted.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct ApplyPatch {
    pub(crate) state: Option<ApplyState>,
    /// The files with their outcomes; replaces the stored list.
    pub(crate) files: Option<Vec<AppliedFile>>,
    pub(crate) rollback: Option<RollbackReport>,
    pub(crate) undo_report: Option<UndoReport>,
    pub(crate) snapshot_pruned: Option<bool>,
    pub(crate) applied_at: Option<u64>,
    pub(crate) undone_at: Option<u64>,
}

/// A row of `notices`. Also the input for creating one.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct NoticeRow {
    pub(crate) id: NoticeId,
    pub(crate) orchestration_id: OrchestrationId,
    /// The row whose log has the entry.
    pub(crate) worker_id: WorkerId,
    pub(crate) kind: NoticeKind,
    pub(crate) apply_id: Option<ApplyId>,
    pub(crate) body: NoticeBody,
    pub(crate) created_at: u64,
    pub(crate) dismissed_at: Option<u64>,
    /// Set by the writer; ignored on insert.
    pub(crate) last_event_id: u64,
}

/// Optional column updates for one notice.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct NoticePatch {
    pub(crate) dismissed_at: Option<u64>,
}

/// A row of `first_commits`: a first commit Briareu made at the user's request. Also the input
/// for inserting one. Never holds the identity the commit was made with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FirstCommitRow {
    pub(crate) id: FirstCommitId,
    /// The canonical top folder.
    pub(crate) folder: String,
    pub(crate) commit_id: String,
    pub(crate) branch: String,
    pub(crate) files: u32,
    pub(crate) made_at: u64,
    /// The first orchestration that shows the note; `None` until claimed. Ignored on insert.
    pub(crate) orchestration_id: Option<OrchestrationId>,
    /// Ignored on insert.
    pub(crate) claimed_at: Option<u64>,
}

/// The user's choices for new orchestrations (`preferences` key `agent_defaults`): which
/// configuration the leader and the workers of a new orchestration start with. Read back, a
/// missing or unreadable value is [`AgentDefaults::default`], Isolated for both.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct AgentDefaults {
    pub(crate) leader: ConfigSource,
    pub(crate) workers: ConfigSource,
}

/// The `preferences` key of [`AgentDefaults`].
pub(crate) const AGENT_DEFAULTS_KEY: &str = "agent_defaults";

/// The stored text of a [`ConfigSource`] (`orchestrations.workers_config` and `leader_config`).
pub(crate) const fn source_text(source: ConfigSource) -> &'static str {
    match source {
        ConfigSource::Isolated => "isolated",
        ConfigSource::Mine => "mine",
    }
}
