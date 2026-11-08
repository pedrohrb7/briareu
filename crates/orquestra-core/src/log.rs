//! The log vocabulary the store persists: runner records, log entries and the small JSON
//! values kept on worker rows (spec 3.4 and 5.2).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::event::AgentEvent;
use crate::id::{OrchestrationId, WorkerId};
use crate::state::{StateReason, WorkerState};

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
    /// Files changed in the worktree, computed after the worker ended.
    ChangedFiles { files: Vec<ChangedFile> },
    /// Git could not compute the changed files.
    ChangedFilesError { message: String },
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
        AgentEvent::Usage { .. } => "usage",
        AgentEvent::PermissionDenied { .. } => "permission_denied",
        AgentEvent::Error { .. } => "error",
        AgentEvent::Completed(_) => "completed",
    }
}

/// What a log entry says: an agent event or a runner record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(tag = "source", rename_all = "snake_case")]
pub enum EntryBody {
    Agent { event: AgentEvent },
    Runner { record: RunnerRecord },
}

impl EntryBody {
    /// The `source` column value.
    pub(crate) const fn source(&self) -> &'static str {
        match self {
            Self::Agent { .. } => "agent",
            Self::Runner { .. } => "runner",
        }
    }

    /// The `kind` column value.
    pub(crate) const fn kind(&self) -> &'static str {
        match self {
            Self::Agent { event } => agent_kind(event),
            Self::Runner { record } => record.kind(),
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
    }
}

/// One file the worker changed in its worktree (rule 16).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ChangedFile {
    pub path: String,
    pub status: ChangedFileStatus,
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
            RunnerRecord::ChangedFiles { files: vec![] },
            RunnerRecord::ChangedFilesError {
                message: "m".into(),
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
            AgentEvent::Message { text: "hi".into() },
            AgentEvent::Command {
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
            event: AgentEvent::Message { text: "hi".into() },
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
                status: ChangedFileStatus::TypeChanged
            })
            .unwrap(),
            json!({ "path": "a", "status": "type_changed" })
        );
    }
}
