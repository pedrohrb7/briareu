//! Row structs: one field per column, as read back from SQLite, plus the inputs the writer
//! accepts to create rows and to patch worker columns. Step 8 maps rows to API views.

use crate::event::{PermissionDenial, TokenUsage};
use crate::id::{OrchestrationId, TaskId, WorkerId};
use crate::log::{ChangedFile, LastStep, WorkerHint};
use crate::state::{WorkerFailureReason, WorkerState};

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
}

/// A row of `tasks`. Also the input for creating one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TaskRow {
    pub(crate) id: TaskId,
    pub(crate) orchestration_id: OrchestrationId,
    pub(crate) position: u32,
    pub(crate) title: String,
    pub(crate) slug: String,
    pub(crate) brief: String,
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
    pub(crate) task_id: TaskId,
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
    pub(crate) created_at: u64,
}

/// Columns of a new worker. It always starts `queued`; the writer adds the first entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WorkerInsert {
    pub(crate) id: WorkerId,
    pub(crate) orchestration_id: OrchestrationId,
    pub(crate) task_id: TaskId,
    pub(crate) provider: String,
    pub(crate) model: Option<String>,
    pub(crate) branch: String,
    pub(crate) worktree_path: String,
    pub(crate) created_at: u64,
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
}

impl WorkerPatch {
    /// A patch that changes nothing.
    pub(crate) fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}
