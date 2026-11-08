//! The request, response and view types of the core API (spec 5.2 and 5.3).
//!
//! Every type here is plain data: `serde` serializable and exported to TypeScript with
//! `ts-rs`. They are the wire messages of any transport (the Tauri bridge today, a daemon
//! protocol later), so changing a name or a shape is a breaking change for clients.
//!
//! Timestamps are Unix milliseconds in UTC. Paths of the host that runs the core (repository,
//! data directory, worktrees) are plain strings and are host-local values (spec 12).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::event::TokenUsage;
use crate::id::{OrchestrationId, TaskId, WorkerId};
use crate::log::{ChangedFile, EntryBody, LastStep, WorkerHint};
use crate::orchestrator::Limits;
use crate::state::WorkerState;
use crate::store::rows::{PermissionMode, WorkerFailure};

// ---- app info and preflight -------------------------------------------------------------------

/// What the client needs to know about the running core and its host.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AppInfo {
    /// The version of the core.
    pub version: String,
    pub host: HostInfo,
    pub limits: Limits,
    pub tools: ToolStatus,
}

/// The machine the core runs on. All paths are on that machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct HostInfo {
    /// The operating system family (`linux`, `macos`, `windows`).
    pub os: String,
    /// `unknown` when the host does not tell.
    pub hostname: String,
    pub data_dir: String,
    pub worktrees_dir: String,
}

/// Which external tools the host has.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ToolStatus {
    /// The output of `git --version`, or `None` when git cannot be run.
    pub git_version: Option<String>,
    /// Whether the configured agent program was found on `PATH` (or exists, for a path).
    /// Nothing is started to find out.
    pub claude_found: bool,
}

/// What a repository looks like right now (rule 2 and 4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RepoPreflight {
    /// The top level of the working tree.
    pub repo_root: String,
    pub head_commit: String,
    /// The checked-out branch; `None` for a detached `HEAD`.
    pub head_ref: Option<String>,
    /// How many paths have uncommitted changes (untracked files included).
    pub dirty_count: usize,
    /// The first 50 of them.
    pub dirty_paths: Vec<String>,
}

// ---- summaries and details --------------------------------------------------------------------

/// Whether an orchestration still has work to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum OrchestrationState {
    /// At least one worker is queued, starting or running.
    Running,
    /// Every worker reached a final state.
    Finished,
}

/// How many workers are in each state.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct WorkerCounts {
    pub queued: u32,
    pub starting: u32,
    pub running: u32,
    pub succeeded: u32,
    pub failed: u32,
    pub cancelled: u32,
    pub interrupted: u32,
}

impl WorkerCounts {
    pub(crate) fn add(&mut self, state: WorkerState) {
        let slot = match state {
            WorkerState::Queued => &mut self.queued,
            WorkerState::Starting => &mut self.starting,
            // The leader states have no counter of their own until the leader API (step 11): a
            // blocked worker and an idle leader count as running, a dormant leader as stopped.
            WorkerState::Running | WorkerState::Waiting | WorkerState::Idle => &mut self.running,
            WorkerState::Dormant => &mut self.interrupted,
            WorkerState::Succeeded => &mut self.succeeded,
            WorkerState::Failed => &mut self.failed,
            WorkerState::Cancelled => &mut self.cancelled,
            WorkerState::Interrupted => &mut self.interrupted,
        };
        *slot = slot.saturating_add(1);
    }
}

/// Usage and cost of all workers of an orchestration, summed (rule 13).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Totals {
    pub usage: TokenUsage,
    /// The sum of the known worker costs; `None` when no worker has a cost.
    pub cost_usd: Option<f64>,
    /// Some worker that ran has token counts the provider has not confirmed: still running, or
    /// ended without a result, so `usage` holds the live numbers.
    pub usage_is_estimate: bool,
    /// Some cost included in `cost_usd` is a live estimate, not the provider's final cost. A
    /// worker without any cost does not make the total an estimate; see `cost_partial`.
    pub cost_is_estimate: bool,
    /// Some worker that ran has no cost at all, so `cost_usd` is a lower bound.
    pub cost_partial: bool,
}

/// An orchestration as the list and the board show it.
///
/// It aggregates its workers, so it changes whenever one of them does. `last_event_id` is the
/// newest `last_event_id` of the orchestration row and of all its workers, so "newer wins" is
/// correct for summaries too.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct OrchestrationSummary {
    pub id: OrchestrationId,
    pub short_id: String,
    pub goal: String,
    /// Host-local.
    pub repo_path: String,
    /// The repository directory or its `.git` entry no longer exists. Computed on every read.
    pub repo_missing: bool,
    pub base_commit: String,
    /// The branch at start; `None` when `HEAD` was detached.
    pub base_ref: Option<String>,
    /// The user confirmed starting on a dirty working tree (rule 4).
    pub dirty_at_start: bool,
    pub state: OrchestrationState,
    pub permission_mode: PermissionMode,
    pub allowed_commands: Vec<String>,
    pub concurrency: u8,
    pub model: Option<String>,
    pub created_at: u64,
    pub finished_at: Option<u64>,
    pub worker_counts: WorkerCounts,
    pub totals: Totals,
    pub last_event_id: u64,
}

/// The orchestrations, newest first, with the cursor they were read at.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct OrchestrationList {
    /// Subscribe from here to get everything that happened after this snapshot.
    pub cursor: u64,
    pub items: Vec<OrchestrationSummary>,
}

/// One hand-written subtask.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TaskView {
    pub id: TaskId,
    /// The order the user wrote the tasks in, from 0.
    pub position: u32,
    pub title: String,
    pub slug: String,
    pub brief: String,
}

/// How the process of a worker ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ExitView {
    pub code: Option<i32>,
    pub signal: Option<i32>,
}

/// A worker as the board and the panel show it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct WorkerView {
    pub id: WorkerId,
    pub orchestration_id: OrchestrationId,
    pub task_id: TaskId,
    pub position: u32,
    pub title: String,
    pub provider: String,
    /// From the session when known, else the requested one.
    pub model: Option<String>,
    pub state: WorkerState,
    pub failure: Option<WorkerFailure>,
    pub hints: Vec<WorkerHint>,
    pub branch: String,
    /// Host-local.
    pub worktree_path: String,
    pub pid: Option<u32>,
    pub session_id: Option<String>,
    pub started_at: Option<u64>,
    pub ended_at: Option<u64>,
    pub usage: TokenUsage,
    /// The usage was replaced by the provider's totals.
    pub usage_final: bool,
    /// `None` when unknown.
    pub cost_usd: Option<f64>,
    pub cost_final: bool,
    pub last_step: Option<LastStep>,
    pub denials: Vec<crate::event::PermissionDenial>,
    /// `None` until computed after the worker ended.
    pub changed_files: Option<Vec<ChangedFile>>,
    pub exit: Option<ExitView>,
    /// The orchestration runs with `bypassPermissions` (rule 9).
    pub bypass_permissions: bool,
    pub last_event_id: u64,
}

/// An orchestration with its tasks and workers, read at `cursor`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct OrchestrationDetail {
    pub cursor: u64,
    pub summary: OrchestrationSummary,
    pub tasks: Vec<TaskView>,
    pub workers: Vec<WorkerView>,
}

// ---- log and raw lines ------------------------------------------------------------------------

/// One entry of a worker's log. In pages and streams, string fields longer than 16 KiB are cut
/// and `truncated` is set; `get_log_entry` returns the entry in full.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct LogEntryView {
    /// Global cursor: commit order, never reused.
    pub id: u64,
    pub orchestration_id: OrchestrationId,
    pub worker_id: WorkerId,
    /// 1-based, per worker, gapless.
    pub seq: u64,
    pub ts: u64,
    /// The raw stdout line this entry came from, if any.
    pub raw_line_seq: Option<u64>,
    pub body: EntryBody,
    pub truncated: bool,
}

/// A page of a worker's log.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct LogPage {
    pub entries: Vec<LogEntryView>,
    /// The `seq` of the last entry, or the `after_seq` asked for when the page is empty.
    pub last_seq: u64,
    /// More entries follow this page.
    pub more: bool,
}

/// A raw stdout line of a worker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RawLineView {
    pub worker_id: WorkerId,
    /// 1-based, per worker.
    pub line_seq: u64,
    pub received_at: u64,
    /// The stored length in bytes.
    pub byte_len: u64,
    /// Lossy UTF-8; cut to 16 KiB in pages.
    pub text: String,
    /// The stored bytes are valid UTF-8 (otherwise `text` has replacement characters).
    pub valid_utf8: bool,
    /// `text` is shorter than the line: cut for a page, or the stored line itself was cut at
    /// the runner's size guard.
    pub truncated: bool,
}

/// A page of a worker's raw lines.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RawLinePage {
    pub lines: Vec<RawLineView>,
    pub more: bool,
}

// ---- requests ---------------------------------------------------------------------------------

/// Parameters of `preflight_repository`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PreflightRepositoryParams {
    pub path: String,
}

/// Parameters of `get_orchestration`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct GetOrchestrationParams {
    pub id: OrchestrationId,
}

/// Parameters of `get_worker_log`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct GetWorkerLogParams {
    pub worker_id: WorkerId,
    /// Entries with a greater `seq`; 0 for the start.
    pub after_seq: u64,
    /// 1 to 1000.
    pub limit: u32,
}

/// Parameters of `get_log_entry`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct GetLogEntryParams {
    pub worker_id: WorkerId,
    pub seq: u64,
}

/// Parameters of `get_raw_lines`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct GetRawLinesParams {
    pub worker_id: WorkerId,
    /// Lines with a greater `line_seq`; 0 for the start.
    pub after_line_seq: u64,
    /// 1 to 1000.
    pub limit: u32,
}

/// Parameters of `get_raw_line`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct GetRawLineParams {
    pub worker_id: WorkerId,
    pub line_seq: u64,
}

/// Parameters of `cancel_worker`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CancelWorkerParams {
    pub worker_id: WorkerId,
}

// ---- subscription -----------------------------------------------------------------------------

/// Which log entries a subscription wants. Summary changes (workers and orchestrations) are
/// always sent whatever the scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(tag = "scope", rename_all = "snake_case")]
pub enum EntryScope {
    /// No entries, only summary changes.
    None,
    /// The entries of one orchestration.
    Orchestration { id: OrchestrationId },
    /// The entries of one worker.
    Worker { id: WorkerId },
    /// Every entry.
    All,
}

/// Parameters of `subscribe`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SubscribeRequest {
    /// The global cursor to continue from: everything with a greater id is sent. 0 for the
    /// whole history. Use the `cursor` of a snapshot.
    pub from: u64,
    pub entries: EntryScope,
}

/// What a subscription delivers, in order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StreamMessage {
    /// Entries in scope and the rows that changed. Applying batches in order, newer
    /// `last_event_id` wins per row, and dropping entries already seen, gives the state at
    /// `cursor`.
    Batch(LogBatch),
    /// The history up to `cursor` was delivered; live batches follow. Sent again after the
    /// subscription had to catch up because it fell behind.
    CaughtUp { cursor: u64 },
}

/// One step of a subscription.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct LogBatch {
    /// The id of the newest log entry this message accounts for (also those not in scope).
    pub cursor: u64,
    pub entries: Vec<LogEntryView>,
    /// Worker rows that changed.
    pub workers: Vec<WorkerView>,
    /// Summaries of the orchestrations that changed, including those whose only change is in
    /// one of their workers.
    pub orchestrations: Vec<OrchestrationSummary>,
}

/// Identifies one subscription for a transport that keeps several (the Tauri layer).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, TS)]
#[ts(export, type = "number")]
pub struct SubscriptionId(pub u64);

impl Serialize for SubscriptionId {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for SubscriptionId {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        u64::deserialize(deserializer).map(Self)
    }
}

impl std::fmt::Display for SubscriptionId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}
