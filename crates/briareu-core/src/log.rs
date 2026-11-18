//! The log vocabulary the store persists: runner records, log entries and the small JSON
//! values kept on worker rows (spec 3.4 and 5.2).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::event::AgentEvent;
use crate::id::{
    ApplyId, CheckId, InboxId, NoticeId, OrchestrationId, QuestionId, SummaryId, TaskId, WorkerId,
};
use crate::orchestrator::FieldError;
use crate::state::{StateReason, WorkerState};
use crate::store::rows::{ApplyMode, ApplySource};

/// Something the runner or orchestrator observed about a worker process (not the agent).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RunnerRecord {
    /// Every worker state change, including the initial `queued`.
    StateChanged {
        state: WorkerState,
        reason: Option<StateReason>,
        message: Option<String>,
    },
    /// The process started.
    Spawned {
        pid: u32,
        program: String,
        args: Vec<String>,
    },
    /// One stderr line, lossy UTF-8.
    Stderr { text: String },
    /// A stdout line failed to parse or is not UTF-8; the entry has `raw_line_seq`.
    ParseError { message: String },
    /// The user asked to cancel.
    CancelRequested,
    /// The process ended.
    Exited {
        code: Option<i32>,
        signal: Option<i32>,
    },
    /// Files changed in the worktree, computed after the worker ended. `result_commit` is the
    /// worktree `HEAD` then (after any leftover commit) and `uncommitted` says it held changes
    /// beyond it; both are absent in records written before schema v6.
    ChangedFiles {
        files: Vec<ChangedFile>,
        #[serde(default)]
        result_commit: Option<String>,
        #[serde(default)]
        uncommitted: bool,
    },
    /// Git could not compute the changed files. The result fields are as in `ChangedFiles`.
    ChangedFilesError {
        message: String,
        #[serde(default)]
        result_commit: Option<String>,
        #[serde(default)]
        uncommitted: bool,
    },
    /// Restart recovery killed a leftover process group.
    OrphanTerminated { pid: u32 },
    /// Restart recovery found a process with the worker's recorded pid that it could not tie to
    /// the worker (another working directory, no permission to look, or an OS where the check
    /// is not possible), so it left it alone. The row gets the `may_still_be_running` hint
    /// together with this entry.
    OrphanUnverified { pid: u32 },
    /// A runner task failed unexpectedly.
    InternalError { message: String },
}

impl RunnerRecord {
    /// The `kind` column value (the serde tag).
    pub(crate) const fn kind(&self) -> &'static str {
        match self {
            Self::StateChanged { .. } => "state_changed",
            Self::Spawned { .. } => "spawned",
            Self::Stderr { .. } => "stderr",
            Self::ParseError { .. } => "parse_error",
            Self::CancelRequested => "cancel_requested",
            Self::Exited { .. } => "exited",
            Self::ChangedFiles { .. } => "changed_files",
            Self::ChangedFilesError { .. } => "changed_files_error",
            Self::OrphanTerminated { .. } => "orphan_terminated",
            Self::OrphanUnverified { .. } => "orphan_unverified",
            Self::InternalError { .. } => "internal_error",
        }
    }
}

/// The `kind` column value of an agent event (the serde tag).
pub(crate) const fn agent_kind(event: &AgentEvent) -> &'static str {
    match event {
        AgentEvent::SessionStarted { .. } => "session_started",
        AgentEvent::Message { .. } => "message",
        AgentEvent::ToolCall { .. } => "tool_call",
        AgentEvent::Command { .. } => "command",
        AgentEvent::ToolResult { .. } => "tool_result",
        AgentEvent::FileChanged { .. } => "file_changed",
        AgentEvent::ConfigLoaded { .. } => "config_loaded",
        AgentEvent::Subagent { .. } => "subagent",
        AgentEvent::Usage { .. } => "usage",
        AgentEvent::PermissionDenied { .. } => "permission_denied",
        AgentEvent::Error { .. } => "error",
        AgentEvent::Completed(_) => "completed",
    }
}

/// A subtask whose accepted work an apply carried (`applies.subtasks`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AppliedSubtask {
    pub task_id: TaskId,
    /// `t3`; a manual orchestration's task has none.
    #[serde(rename = "ref")]
    pub reference: Option<String>,
    pub title: String,
    /// The commit the leader accepted; `None` for a manual worker applied from its worktree.
    pub accept_commit: Option<String>,
}

text_enum! {
    /// What the agent's work does to one path.
    #[derive(TS)]
    #[ts(export)]
    pub enum ApplyChange {
        Added => "added",
        Modified => "modified",
        Deleted => "deleted",
        Renamed => "renamed",
        ModeChanged => "mode_changed",
    }
}

text_enum! {
    /// What an apply did with one path.
    #[derive(TS)]
    #[ts(export)]
    pub enum FileOutcome {
        Written => "written",
        Combined => "combined",
        ConflictMarkers => "conflict_markers",
        KeptYours => "kept_yours",
        Unchanged => "unchanged",
    }
}

/// One path of an apply as it was written (`applies.files`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AppliedFile {
    pub path: String,
    pub old_path: Option<String>,
    pub change: ApplyChange,
    pub outcome: FileOutcome,
    /// Where the agent's version of a kept path can be read (a ref and path, or a file).
    pub agent_version: Option<String>,
}

/// One path an apply is about to write, before the outcome is known.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PlannedFile {
    pub path: String,
    pub old_path: Option<String>,
    pub change: ApplyChange,
    /// The folder's version and the agent's are merged (both changed the file).
    pub combined: bool,
}

text_enum! {
    /// Why an apply was rolled back.
    #[derive(TS)]
    #[ts(export)]
    pub enum RollbackReason {
        FolderChanged => "folder_changed",
        IoError => "io_error",
        Interrupted => "interrupted",
    }
}

/// How a rolled-back apply ended (`applies.rollback`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RollbackReport {
    pub reason: RollbackReason,
    pub message: String,
    /// Paths that could not be restored (normally none).
    pub left: Vec<String>,
}

text_enum! {
    /// Why Undo left a path as it is (rule 13).
    #[derive(TS)]
    #[ts(export)]
    pub enum UndoLeftReason {
        ChangedAfter => "changed_after",
        Committed => "committed",
        Staged => "staged",
    }
}

/// A path Undo did not restore.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct UndoLeft {
    pub path: String,
    pub reason: UndoLeftReason,
}

/// What Undo did (`applies.undo_report`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct UndoReport {
    pub restored: Vec<String>,
    pub left: Vec<UndoLeft>,
}

/// What a git command reached beyond the agent's worktree (rule 2b). The classifier of
/// `git_guard` returns it; the store keeps it in records and notices.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum GitReach {
    Remote { op: String },
    OtherRepository { path: String },
    OtherBranch { name: String },
    SharedState { op: String },
}

/// The payload of a notice (`notices.body`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct NoticeBody {
    /// The files that hold conflict markers (`conflict_markers` notices).
    #[serde(default)]
    pub files: Vec<String>,
    /// The command that ran (`git_remote_command` notices).
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub reach: Option<GitReach>,
    /// The ref changes the repository check found (`repository_changed` notices).
    #[serde(default)]
    pub refs: Vec<RefChange>,
    /// The change of the user's `HEAD`, when there was one (`repository_changed` notices).
    #[serde(default)]
    pub head: Option<HeadChange>,
    /// Why the check could not finish (`repository_unchecked` notices).
    #[serde(default)]
    pub message: Option<String>,
}

/// How one ref of the user's repository differs after a worker ran (Design 8.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum RefChangeKind {
    /// Only after.
    Created,
    /// The object id differs.
    Moved,
    /// Only before.
    Deleted,
    /// Git names the ref as broken after, and did not before.
    Broken,
}

/// One ref that changed. `name` is the full ref name and the ids are in full; the side that does
/// not exist is `None`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RefChange {
    pub name: String,
    pub change: RefChangeKind,
    pub from: Option<String>,
    pub to: Option<String>,
}

/// The change of `HEAD`: a full ref name for a symbolic `HEAD` (an unborn one included) or a full
/// object id when detached.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct HeadChange {
    pub from: String,
    pub to: String,
}

/// Why the guard refused an `Agent` call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum SubagentRefusal {
    /// The call or the agent's definition asks for its own worktree.
    Worktree,
    /// No definition was found and the name is not a built-in agent, or it could not be read.
    UnknownDefinition,
}

/// A decision or event of the orchestrator itself (spec 3.4), written by the conductor with the
/// state it changes. Orchestration-level records go in the leader row's log, subtask-level ones
/// in the worker's. Additive like [`RunnerRecord`]: a new `kind` never breaks an old reader.
///
/// Free-form payloads that later steps give a type (clean-up report, check output) are kept as
/// JSON values here so the vocabulary can be stored before those types exist.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OrchestratorRecord {
    /// The phase changed.
    StageChanged {
        phase: String,
    },
    /// A line was written to the leader's stdin: what the leader was told (rule 40).
    LeaderInput {
        notice_kind: String,
        inbox_id: InboxId,
        text: String,
    },
    /// A valid `propose_plan`.
    PlanProposed {
        version: u32,
        replan: bool,
    },
    /// An invalid `propose_plan`.
    PlanRefused {
        errors: Vec<FieldError>,
    },
    /// A user edit saved together with an approval.
    PlanEdited {
        version: u32,
        from_version: u32,
    },
    PlanApproved {
        version: u32,
        feedback: Option<String>,
    },
    PlanRejected {
        version: u32,
        feedback: Option<String>,
    },
    QuestionAsked {
        question_id: QuestionId,
        #[serde(rename = "ref")]
        reference: String,
        addressed_to: String,
        forwards: Option<QuestionId>,
    },
    QuestionAnswered {
        question_id: QuestionId,
        by: String,
    },
    QuestionClosed {
        question_id: QuestionId,
        reason: String,
    },
    /// The leader finished a turn after these inbox rows were written to it (spec 5.5). Not in
    /// the spec's table: settling changes the rows, so the change needs an entry.
    InboxSettled {
        inbox_ids: Vec<InboxId>,
    },
    /// The user sent a message to the leader (rule 28a).
    MessageReceived {
        inbox_id: InboxId,
        text: String,
    },
    ResultAccepted {
        commit: Option<String>,
    },
    MergeConflict {
        files: Vec<String>,
    },
    LeftoverCommitted {
        commit: String,
    },
    CheckRequested {
        check_id: CheckId,
        commands: Vec<String>,
    },
    CheckRefused {
        commands: Vec<String>,
        reasons: Vec<String>,
    },
    /// Restart recovery found the check still running (spec 5.6). Not in the spec's table: the
    /// check row changes, so the change needs an entry.
    CheckInterrupted {
        check_id: CheckId,
    },
    /// The check was stopped because the orchestration was cancelled or approved while it ran.
    CheckCancelled {
        check_id: CheckId,
    },
    CheckCommandFinished {
        check_id: CheckId,
        index: u32,
        command: String,
        exit_code: Option<i32>,
        signal: Option<i32>,
        duration_ms: u64,
        timed_out: bool,
        /// The tail of the output, at most 1 MiB.
        output: String,
        output_truncated: bool,
    },
    SummarySubmitted {
        summary_id: SummaryId,
    },
    ReviewDecided {
        summary_id: SummaryId,
        approved: bool,
        feedback: Option<String>,
    },
    /// A tool call refused by the autonomy or state rules.
    ToolRefused {
        tool: String,
        message: String,
    },
    /// Clean-up after the approved result (rule 35); the report is a JSON object.
    CleanupFinished {
        report: serde_json::Value,
    },
    /// The merge into the user's branch (rule 39). Read-only history: only entries written
    /// before Apply replaced the merge have it, and nothing writes it any more.
    MergeIntoBase {
        branch: String,
        outcome: String,
    },
    /// A worker was queued for a subtask (spec 5.2). Not in the spec's table: inserting the
    /// worker row needs an entry of its own.
    WorkerQueued {
        #[serde(rename = "ref")]
        reference: String,
        attempt: u32,
        /// The orchestration branch tip the worker's branch starts from (rule 16).
        base_commit: String,
    },
    /// Briareu asked a worker to stop and recorded why (rules 22, 25, 36 and the user's cancel
    /// in a leader orchestration). Not in the spec's table: the worker row is patched first.
    WorkerCancelRequested {
        /// `user`, `leader`, `replan` or `orchestration`.
        by: String,
        message: Option<String>,
    },
    /// A notice about a worker was queued for the leader (rules 19, 21, 22). Written in the
    /// worker's log, because queueing the notice changes the inbox and every change needs an
    /// entry.
    LeaderNotified {
        notice_kind: String,
        inbox_id: InboxId,
    },
    /// Dispatch stopped starting workers and says why (spec 5.2: `orchestration_branch_changed`).
    DispatchHalted {
        reason: String,
        message: String,
    },
    /// An apply row was inserted in `applying`, after its snapshot was written.
    ApplyPrepared {
        apply_id: ApplyId,
        seq: u32,
        source: ApplySource,
        mode: ApplyMode,
        files: Vec<PlannedFile>,
        /// When the core received the user's conflict-markers confirmation (rule 56); `None`
        /// when the preview had no conflicts.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        conflicts_confirmed_at: Option<u64>,
    },
    /// The accepted work reached the user's folder.
    Applied {
        apply_id: ApplyId,
        seq: u32,
        folder_branch: Option<String>,
        to_commit: Option<String>,
        /// Paths written, whatever the outcome.
        changed: u32,
        combined: u32,
        with_markers: u32,
        kept_yours: u32,
        /// The `ref` of every applied subtask that has one.
        subtask_refs: Vec<String>,
    },
    /// The apply was undone by itself: nothing reached the folder.
    ApplyRolledBack {
        apply_id: ApplyId,
        reason: RollbackReason,
        message: String,
        left: Vec<String>,
    },
    UndoStarted {
        apply_id: ApplyId,
    },
    Undone {
        apply_id: ApplyId,
        restored: Vec<String>,
        left: Vec<UndoLeft>,
    },
    /// The user dismissed a notice (written in the log of the worker the notice names).
    NoticeDismissed {
        notice_id: NoticeId,
    },
    /// A git command that reaches beyond the worktree was refused (rule 2d).
    GitCommandRefused {
        tool_use_id: String,
        command: String,
        reach: GitReach,
        reason: String,
        /// The refused command is not the one the PreToolUse hook judged: a hook of the user's
        /// rewrote it and it already ran (rule 17). Absent from records written before, and
        /// from the ones of a command refused before it ran.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        rewritten: bool,
    },
    /// A command that reaches a remote ran because the orchestration allows it (rule 2b).
    GitRemoteCommand {
        tool_use_id: String,
        command: String,
        reach: GitReach,
        summary: String,
    },
    /// A worker ran a tool the guard never saw; the worker is stopped (spec 7.4).
    GuardBypassed {
        tool_use_id: String,
        tool: String,
    },
    /// An `Agent` call was refused before the subagent started (spec 4, subagents with their own
    /// worktree). Written in the log of the agent that made the call.
    SubagentRefused {
        tool_use_id: String,
        /// The `subagent_type` of the call, cut to a sensible length.
        agent: String,
        reason: SubagentRefusal,
    },
    /// The repository check after a worker found changes outside the orchestration's namespace
    /// (Design 8.2), written with its notice.
    RepositoryChanged {
        refs: Vec<RefChange>,
        head: Option<HeadChange>,
    },
    /// The repository check could not finish.
    RepositoryUnchecked {
        reason: String,
    },
}

impl OrchestratorRecord {
    /// The `kind` column value (the serde tag).
    pub(crate) const fn kind(&self) -> &'static str {
        match self {
            Self::StageChanged { .. } => "stage_changed",
            Self::LeaderInput { .. } => "leader_input",
            Self::PlanProposed { .. } => "plan_proposed",
            Self::PlanRefused { .. } => "plan_refused",
            Self::PlanEdited { .. } => "plan_edited",
            Self::PlanApproved { .. } => "plan_approved",
            Self::PlanRejected { .. } => "plan_rejected",
            Self::QuestionAsked { .. } => "question_asked",
            Self::QuestionAnswered { .. } => "question_answered",
            Self::QuestionClosed { .. } => "question_closed",
            Self::InboxSettled { .. } => "inbox_settled",
            Self::MessageReceived { .. } => "message_received",
            Self::ResultAccepted { .. } => "result_accepted",
            Self::MergeConflict { .. } => "merge_conflict",
            Self::LeftoverCommitted { .. } => "leftover_committed",
            Self::CheckRequested { .. } => "check_requested",
            Self::CheckRefused { .. } => "check_refused",
            Self::CheckInterrupted { .. } => "check_interrupted",
            Self::CheckCancelled { .. } => "check_cancelled",
            Self::CheckCommandFinished { .. } => "check_command_finished",
            Self::SummarySubmitted { .. } => "summary_submitted",
            Self::ReviewDecided { .. } => "review_decided",
            Self::ToolRefused { .. } => "tool_refused",
            Self::CleanupFinished { .. } => "cleanup_finished",
            Self::MergeIntoBase { .. } => "merge_into_base",
            Self::WorkerQueued { .. } => "worker_queued",
            Self::WorkerCancelRequested { .. } => "worker_cancel_requested",
            Self::LeaderNotified { .. } => "leader_notified",
            Self::DispatchHalted { .. } => "dispatch_halted",
            Self::ApplyPrepared { .. } => "apply_prepared",
            Self::Applied { .. } => "applied",
            Self::ApplyRolledBack { .. } => "apply_rolled_back",
            Self::UndoStarted { .. } => "undo_started",
            Self::Undone { .. } => "undone",
            Self::NoticeDismissed { .. } => "notice_dismissed",
            Self::GitCommandRefused { .. } => "git_command_refused",
            Self::GitRemoteCommand { .. } => "git_remote_command",
            Self::GuardBypassed { .. } => "guard_bypassed",
            Self::SubagentRefused { .. } => "subagent_refused",
            Self::RepositoryChanged { .. } => "repository_changed",
            Self::RepositoryUnchecked { .. } => "repository_unchecked",
        }
    }
}

/// What a log entry says: an agent event, a runner record or an orchestrator record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(tag = "source", rename_all = "snake_case")]
pub enum EntryBody {
    Agent { event: AgentEvent },
    Runner { record: RunnerRecord },
    Orchestrator { record: OrchestratorRecord },
}

impl EntryBody {
    /// The `source` column value.
    pub(crate) const fn source(&self) -> &'static str {
        match self {
            Self::Agent { .. } => "agent",
            Self::Runner { .. } => "runner",
            Self::Orchestrator { .. } => "orchestrator",
        }
    }

    /// The `kind` column value.
    pub(crate) const fn kind(&self) -> &'static str {
        match self {
            Self::Agent { event } => agent_kind(event),
            Self::Runner { record } => record.kind(),
            Self::Orchestrator { record } => record.kind(),
        }
    }
}

/// One row of the log, in the order it was committed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct LogEntry {
    /// Global cursor: commit order, never reused.
    pub(crate) id: u64,
    pub(crate) orchestration_id: OrchestrationId,
    pub(crate) worker_id: WorkerId,
    /// 1-based, per worker, gapless.
    pub(crate) seq: u64,
    /// Unix milliseconds.
    pub(crate) ts: u64,
    /// The raw stdout line this entry came from, if any.
    pub(crate) raw_line_seq: Option<u64>,
    pub(crate) body: EntryBody,
}

/// The newest thing a worker did, for the board card (rule 12). Text is cut to 200 characters
/// by whoever builds it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LastStep {
    Message { text: String },
    Command { command: String },
    ToolCall { tool: String, target: String },
}

text_enum! {
    /// How a file differs from the base commit.
    #[derive(ts_rs::TS)]
    #[ts(export)]
    pub enum ChangedFileStatus {
        Added => "added",
        Modified => "modified",
        Deleted => "deleted",
        TypeChanged => "type_changed",
        Renamed => "renamed",
    }
}

/// One file the worker changed in its worktree (rule 16).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ChangedFile {
    pub path: String,
    pub status: ChangedFileStatus,
    /// The path the file had before, `Some` only for `renamed` (Design 16.11). Rows stored
    /// before rename detection have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub old_path: Option<String>,
}

/// One file that differs on the orchestration branch, with its line counts (rule 32).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BranchFile {
    pub path: String,
    pub status: ChangedFileStatus,
    /// Lines added; `None` for a binary file, and in a summary stored before line counts.
    #[serde(default)]
    pub added: Option<u64>,
    /// Lines removed; `None` as for `added`.
    #[serde(default)]
    pub removed: Option<u64>,
    /// The path the file had before, `Some` only for `renamed` (Design 16.11).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub old_path: Option<String>,
}

/// Advice the worker panel shows next to a failure.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WorkerHint {
    /// The agent CLI is not installed.
    InstallCli,
    /// The CLI probably needs a login.
    LogIn,
    /// Recovery could not verify whether the process still runs.
    MayStillBeRunning { pid: u32 },
    /// A failed agent whose role loaded the user's configuration (Mine): the configuration may
    /// be the cause. Computed when the view is built, never stored.
    UsedYourConfiguration,
    /// A Mine agent was denied one of Briareu's own MCP tools, which the user's settings must
    /// allow. Computed when the view is built, never stored.
    BriareuToolDenied { tool: String },
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::state::{InterruptReason, WorkerFailureReason};

    #[test]
    fn runner_records_are_tagged_by_kind() {
        let record = RunnerRecord::StateChanged {
            state: WorkerState::Interrupted,
            reason: Some(StateReason::Interrupt(InterruptReason::AppClosed)),
            message: None,
        };

        assert_eq!(
            serde_json::to_value(&record).unwrap(),
            json!({ "kind": "state_changed", "state": "interrupted", "reason": "app_closed", "message": null })
        );
        assert_eq!(
            serde_json::to_value(RunnerRecord::CancelRequested).unwrap(),
            json!({ "kind": "cancel_requested" })
        );
    }

    #[test]
    fn kind_column_matches_the_serde_tag_for_every_runner_record() {
        let records = [
            RunnerRecord::StateChanged {
                state: WorkerState::Failed,
                reason: Some(StateReason::Failure(WorkerFailureReason::Internal)),
                message: Some("x".into()),
            },
            RunnerRecord::Spawned {
                pid: 1,
                program: "claude".into(),
                args: vec![],
            },
            RunnerRecord::Stderr { text: "e".into() },
            RunnerRecord::ParseError {
                message: "m".into(),
            },
            RunnerRecord::CancelRequested,
            RunnerRecord::Exited {
                code: Some(0),
                signal: None,
            },
            RunnerRecord::ChangedFiles {
                files: vec![],
                result_commit: Some("c".repeat(40)),
                uncommitted: true,
            },
            RunnerRecord::ChangedFilesError {
                message: "m".into(),
                result_commit: None,
                uncommitted: false,
            },
            RunnerRecord::OrphanTerminated { pid: 2 },
            RunnerRecord::OrphanUnverified { pid: 3 },
            RunnerRecord::InternalError {
                message: "m".into(),
            },
        ];

        for record in records {
            let value = serde_json::to_value(&record).unwrap();
            assert_eq!(value["kind"], record.kind());
            assert_eq!(
                serde_json::from_value::<RunnerRecord>(value).unwrap(),
                record
            );
        }
    }

    #[test]
    fn kind_column_matches_the_serde_tag_for_agent_events() {
        let events = [
            AgentEvent::Message {
                parent_call_id: None,
                text: "hi".into(),
            },
            AgentEvent::Command {
                parent_call_id: None,
                call_id: "c".into(),
                command: "ls".into(),
            },
            AgentEvent::Error {
                message: "e".into(),
                category: crate::event::ErrorCategory::Other,
            },
            AgentEvent::PermissionDenied {
                call_id: None,
                tool: "Bash".into(),
                summary: "s".into(),
            },
        ];

        for event in events {
            let value = serde_json::to_value(&event).unwrap();
            assert_eq!(value["kind"], agent_kind(&event));
        }
    }

    #[test]
    fn entry_body_is_tagged_by_source() {
        let body = EntryBody::Agent {
            event: AgentEvent::Message {
                parent_call_id: None,
                text: "hi".into(),
            },
        };

        assert_eq!(
            serde_json::to_value(&body).unwrap(),
            json!({ "source": "agent", "event": { "kind": "message", "text": "hi" } })
        );
        assert_eq!(body.source(), "agent");
        assert_eq!(body.kind(), "message");
    }

    #[test]
    fn small_row_values_use_snake_case_tags() {
        assert_eq!(
            serde_json::to_value(LastStep::ToolCall {
                tool: "Write".into(),
                target: "a".into()
            })
            .unwrap(),
            json!({ "kind": "tool_call", "tool": "Write", "target": "a" })
        );
        assert_eq!(
            serde_json::to_value(WorkerHint::MayStillBeRunning { pid: 7 }).unwrap(),
            json!({ "kind": "may_still_be_running", "pid": 7 })
        );
        assert_eq!(
            serde_json::to_value(ChangedFile {
                path: "a".into(),
                status: ChangedFileStatus::TypeChanged,
                old_path: None,
            })
            .unwrap(),
            json!({ "path": "a", "status": "type_changed" })
        );
    }

    #[test]
    fn a_renamed_file_round_trips_with_its_old_path_and_old_rows_read_without_it() {
        let renamed = ChangedFile {
            path: "new.rs".into(),
            status: ChangedFileStatus::Renamed,
            old_path: Some("old.rs".into()),
        };
        let value = serde_json::to_value(&renamed).unwrap();
        assert_eq!(
            value,
            json!({ "path": "new.rs", "status": "renamed", "old_path": "old.rs" })
        );
        assert_eq!(
            serde_json::from_value::<ChangedFile>(value).unwrap(),
            renamed
        );

        let old: ChangedFile =
            serde_json::from_value(json!({ "path": "a", "status": "added" })).unwrap();
        assert_eq!(old.old_path, None);
        let branch: BranchFile = serde_json::from_value(
            json!({ "path": "a", "status": "deleted", "added": 0, "removed": 2 }),
        )
        .unwrap();
        assert_eq!(branch.old_path, None);
        assert_eq!(
            serde_json::to_value(&branch).unwrap(),
            json!({ "path": "a", "status": "deleted", "added": 0, "removed": 2 })
        );
    }

    #[test]
    fn a_refused_command_says_it_was_rewritten_only_when_it_was() {
        let record = |rewritten| OrchestratorRecord::GitCommandRefused {
            tool_use_id: "toolu_1".into(),
            command: "git push origin main".into(),
            reach: GitReach::Remote { op: "push".into() },
            reason: "it reaches a remote".into(),
            rewritten,
        };

        let plain = serde_json::to_value(record(false)).unwrap();
        let rewritten = serde_json::to_value(record(true)).unwrap();

        assert!(plain.get("rewritten").is_none(), "{plain}");
        assert_eq!(rewritten["rewritten"], true);
        assert_eq!(rewritten["kind"], "git_command_refused");
        // A record written before the field existed reads as not rewritten.
        assert_eq!(
            serde_json::from_value::<OrchestratorRecord>(plain).unwrap(),
            record(false)
        );
        assert_eq!(
            serde_json::from_value::<OrchestratorRecord>(rewritten).unwrap(),
            record(true)
        );
    }
}
