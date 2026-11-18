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

use super::diff::{ConflictResolution, MarkersConfirmation};
use super::first_commit::FirstCommitBrief;
use crate::adapter::ConfigSource;
use crate::apply as engine;
use crate::event::{LoadedConfig, TokenUsage};
use crate::id::{
    ApplyId, CheckId, InboxId, NoticeId, OrchestrationId, QuestionId, SummaryId, TaskId, WorkerId,
};
use crate::log::{
    AppliedFile, AppliedSubtask, BranchFile, ChangedFile, EntryBody, GitReach, HeadChange,
    LastStep, PlannedFile, RefChange, RollbackReport, UndoReport, WorkerHint,
};
use crate::orchestrator::apply::{ApplyPreviewData, Blocker};
use crate::orchestrator::sandbox;
use crate::orchestrator::{CleanupReport, Limits, PlanDiff, PlanInput, SummaryBody};
use crate::state::{CancelledBy, WorkerRole, WorkerState};
use crate::store::rows::AgentDefaults as StoredAgentDefaults;
use crate::store::rows::{
    ApplyMode, ApplySource, ApplyState, CheckState, NoticeKind, OrchestrationMode, Party,
    PermissionMode, PlanStatus, QuestionState, SummaryState, WorkerFailure,
};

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
    /// The agent CLIs that can lead an orchestration, installed or not.
    pub leaders: Vec<LeaderOption>,
    /// The leader of the newest leader orchestration, to prefill the form (rule 3); `None`
    /// before the first one.
    pub last_leader: Option<LeaderChoice>,
    /// The sources new orchestrations start with, per role (Settings, Agents); Isolated for
    /// both until the user stores a choice.
    pub agent_defaults: AgentDefaults,
    /// Whether each known provider can load the user's configuration (rule 6), one entry per
    /// provider of `leaders`.
    pub user_config: Vec<UserConfigSupport>,
}

/// The configuration a new orchestration starts with, per role (agent configuration rule 5).
/// Only a preference: an orchestration keeps the sources it was created with (rule 18).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AgentDefaults {
    pub leader: ConfigSource,
    pub workers: ConfigSource,
}

impl From<StoredAgentDefaults> for AgentDefaults {
    fn from(stored: StoredAgentDefaults) -> Self {
        Self {
            leader: stored.leader,
            workers: stored.workers,
        }
    }
}

impl From<AgentDefaults> for StoredAgentDefaults {
    fn from(defaults: AgentDefaults) -> Self {
        Self {
            leader: defaults.leader,
            workers: defaults.workers,
        }
    }
}

/// Whether one agent CLI can load the user's configuration (`ConfigSource::Mine`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct UserConfigSupport {
    pub provider: String,
    pub supported: bool,
}

/// The configuration source of each role of an orchestration, fixed at creation (rule 18).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ConfigSources {
    /// `None` in manual mode, which has no leader.
    pub leader: Option<ConfigSource>,
    pub workers: ConfigSource,
}

/// One agent CLI the user may pick as leader.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct LeaderOption {
    pub provider: String,
    /// For people.
    pub label: String,
    /// The program was found on the host.
    pub installed: bool,
    /// The adapter can attach the MCP tools a leader needs.
    pub supports_tools: bool,
}

/// A leader provider and model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct LeaderChoice {
    pub provider: String,
    /// The CLI's default when absent.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub model: Option<String>,
}

/// Everything the user enters to start an orchestration with a leader (rule 2). Fields with a
/// default may be left out of the JSON.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct NewLeaderOrchestration {
    pub goal: String,
    pub repo_path: String,
    pub leader: LeaderChoice,
    /// 1 to 8; the limits' default (4) when absent.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub concurrency: Option<u8>,
    /// The workers' model; the CLI's default when absent.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub model: Option<String>,
    #[serde(default)]
    pub allowed_commands: Vec<String>,
    #[serde(default)]
    pub bypass_permissions: bool,
    #[serde(default)]
    pub confirm_dirty: bool,
    /// Agents may use git remotes in this orchestration (rule 2c); off by default.
    #[serde(default)]
    pub allow_git_remotes: bool,
    /// Whether the leader loads the user's configuration; Isolated when left out (rule 19).
    #[serde(default)]
    pub leader_config: ConfigSource,
    /// Whether the workers load it; Isolated when left out (rule 19).
    #[serde(default)]
    pub workers_config: ConfigSource,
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
    /// The Claude Code version from the newest `init` line any worker printed; `None` before the
    /// first run. Nothing is started to find out.
    pub claude_version: Option<String>,
    /// Whether the OS sandbox that confines workers which skip permission prompts can run here.
    pub sandbox: SandboxSupport,
}

/// Whether Claude Code's sandbox can run on this machine (decision 1 of the apply feature).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SandboxSupport {
    Available,
    /// Linux without some of the packages the sandbox needs.
    Missing {
        packages: Vec<String>,
    },
    /// A platform the sandbox does not cover (native Windows).
    UnsupportedPlatform,
}

impl From<sandbox::SandboxSupport> for SandboxSupport {
    fn from(support: sandbox::SandboxSupport) -> Self {
        match support {
            sandbox::SandboxSupport::Available => Self::Available,
            sandbox::SandboxSupport::Missing { packages } => Self::Missing { packages },
            sandbox::SandboxSupport::UnsupportedPlatform => Self::UnsupportedPlatform,
        }
    }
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
    /// What an agent that loads the user's configuration would not read here.
    pub user_config: UserConfigNotes,
}

/// What Mine leaves out for one repository: the facts behind the Mine warning (rule 10).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct UserConfigNotes {
    /// Instruction files git does not track that the worktrees lack, relative to the
    /// repository root (absolute above it); the first 20.
    pub left_out: Vec<String>,
    /// How many more there are beyond `left_out`.
    pub left_out_more: usize,
    /// Whether the repository's `.claude/settings.local.json` loads.
    pub local_settings_load: bool,
    /// The user and project agents whose definition asks for its own worktree, which an
    /// orchestration refuses.
    pub isolated_agents: Vec<String>,
    /// How many more there are beyond `isolated_agents`.
    pub isolated_agents_more: usize,
}

impl From<crate::orchestrator::UserConfigNotes> for UserConfigNotes {
    fn from(notes: crate::orchestrator::UserConfigNotes) -> Self {
        Self {
            left_out: notes.left_out,
            left_out_more: notes.left_out_more,
            local_settings_load: notes.local_settings_load,
            isolated_agents: notes.isolated_agents,
            isolated_agents_more: notes.isolated_agents_more,
        }
    }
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
    /// Blocked in a question to the leader.
    pub waiting: u32,
    pub succeeded: u32,
    pub failed: u32,
    pub cancelled: u32,
    pub interrupted: u32,
}

impl WorkerCounts {
    /// Counts one subtask worker; the leader is not counted (spec 7). `idle` and `dormant` are
    /// leader states and never reach here from a worker, but count sensibly if they did.
    pub(crate) fn add(&mut self, state: WorkerState) {
        let slot = match state {
            WorkerState::Queued => &mut self.queued,
            WorkerState::Starting => &mut self.starting,
            WorkerState::Running | WorkerState::Idle => &mut self.running,
            WorkerState::Waiting => &mut self.waiting,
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
    /// The subtask workers by state. The leader is not counted.
    pub worker_counts: WorkerCounts,
    /// Usage and cost of every process of the orchestration, the leader included.
    pub totals: Totals,
    pub last_event_id: u64,
    pub mode: OrchestrationMode,
    /// Where a leader orchestration is; `None` in manual mode.
    pub stage: Option<OrchestrationStage>,
    /// `None` in manual mode.
    pub leader: Option<LeaderBrief>,
    /// What waits for the user. Empty in manual mode and once the orchestration ended.
    pub needs_user: NeedsUser,
    /// The branch the leader's work accumulates on; `None` in manual mode.
    pub orchestration_branch: Option<String>,
    /// The orchestration's own worktree while it exists (the clean-up after the approval removes
    /// it); `None` in manual mode.
    pub orchestration_worktree: Option<String>,
    /// Set once the orchestration branch was merged into the user's branch (rule 39). History:
    /// Briareu no longer merges, so only orchestrations merged before Apply have one.
    pub merge: Option<MergeRecord>,
    /// Agents may use git remotes in this orchestration (rule 2c); fixed at creation.
    pub allow_git_remotes: bool,
    /// What Apply to my folder has to offer and what it did last.
    pub apply: ApplyStatus,
    /// The configuration each role loads, fixed at creation.
    pub config: ConfigSources,
    /// What the clean-up after the approval did; `None` until it ended (rule 35).
    pub cleanup: Option<CleanupReport>,
    /// The first commit Briareu made at the user's request that this orchestration shows (rule
    /// 76): the newest one, in this folder, that the base commit contains. `None` otherwise,
    /// and for every orchestration after the first one that shows it.
    pub first_commit: Option<FirstCommitBrief>,
}

/// Where a leader orchestration is, derived in this order of precedence: a terminal phase, the
/// leader `interrupted`, the leader `failed`, a pending plan, the phase.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum OrchestrationStage {
    Planning,
    AwaitingApproval,
    Running,
    Reviewing,
    AwaitingReview,
    Completed,
    Cancelled,
    /// The leader failed; the user can restart it.
    LeaderStopped,
    /// The app closed or crashed while the leader worked; the user can resume it.
    Interrupted,
}

/// The leader's row as the header shows it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct LeaderBrief {
    pub worker_id: WorkerId,
    pub provider: String,
    /// From the session when known, else the requested one.
    pub model: Option<String>,
    pub state: WorkerState,
    pub usage: TokenUsage,
    pub usage_final: bool,
    pub cost_usd: Option<f64>,
    pub cost_final: bool,
}

/// What the leader needs from the user to go on. It changes exactly when a new item needs the
/// user (a plan, a question, a summary, a stopped leader), so a client can notify on a change.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct NeedsUser {
    /// The plan version waiting for approval.
    pub plan_version: Option<u32>,
    /// The refs of the open questions addressed to the user, oldest first.
    pub questions: Vec<String>,
    /// The summary waiting for a decision.
    pub review: Option<SummaryId>,
    /// The leader process is gone and the user can bring it back.
    pub leader_action: Option<LeaderAction>,
    /// How many notices nobody dismissed yet (conflict markers, git remote commands, repository
    /// changes and checks that could not finish). Also counted in manual mode and after the
    /// orchestration ended: a notice stays until the user dismisses it.
    pub notices: u32,
}

/// How the user brings a stopped leader back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum LeaderAction {
    /// The leader failed (rule 37).
    Restart,
    /// The app closed or crashed while the leader worked (rule 38).
    Resume,
}

/// When and where the orchestration branch was merged into the user's branch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct MergeRecord {
    pub commit: String,
    pub at: u64,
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
    pub role: WorkerRole,
    /// `None` for the leader.
    pub task_id: Option<TaskId>,
    /// The position of the subtask; `None` for the leader.
    pub position: Option<u32>,
    /// The subtask's title; `Leader` for the leader.
    pub title: String,
    pub provider: String,
    /// From the session when known, else the requested one.
    pub model: Option<String>,
    pub state: WorkerState,
    pub failure: Option<WorkerFailure>,
    /// The stored hints, then the two computed from the configuration source (see
    /// [`WorkerHint::UsedYourConfiguration`] and [`WorkerHint::BriareuToolDenied`]).
    pub hints: Vec<WorkerHint>,
    /// The source of this worker's role: the leader's for the leader, else the workers'.
    pub config_source: ConfigSource,
    /// What the agent reported loading (the newest report); `None` until it reports one.
    pub loaded: Option<LoadedConfig>,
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
    /// The attempt number of the subtask (1 for the first run); for the leader, how many times
    /// it was launched.
    pub attempt: u32,
    /// The commit the worktree was created from.
    pub base_commit: Option<String>,
    /// Who cancelled the worker and why.
    pub cancellation: Option<Cancellation>,
    /// The question the worker is blocked in.
    pub waiting: Option<Waiting>,
    /// The commit Briareu made from changes the worker left uncommitted (rule 17).
    pub leftover_commit: Option<String>,
    /// The apply that carries this worker's result into the user's folder, while it is applied
    /// (manual mode); `None` after an undo and in leader mode.
    pub applied_by: Option<ApplyId>,
    /// The worktree exists on disk right now (a stat on every read): the clean-up removes it.
    pub worktree_exists: bool,
}

/// Who cancelled a worker, and the reason the leader gave (rule 22).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Cancellation {
    pub by: CancelledBy,
    pub message: Option<String>,
}

/// The question a worker waits on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Waiting {
    pub question_id: QuestionId,
    pub since: u64,
}

/// An orchestration with its tasks and workers, read at `cursor`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct OrchestrationDetail {
    pub cursor: u64,
    pub summary: OrchestrationSummary,
    /// The hand-written subtasks of a manual orchestration; empty in leader mode, where
    /// `subtasks` holds them.
    pub tasks: Vec<TaskView>,
    /// Every worker, the leader's row included (`role`).
    pub workers: Vec<WorkerView>,
    /// The subtasks of a leader orchestration, removed ones included (`status`).
    pub subtasks: Vec<SubtaskView>,
    /// Every plan version, oldest first.
    pub plans: Vec<PlanVersionView>,
    pub questions: Vec<QuestionView>,
    pub checks: Vec<CheckView>,
    pub summaries: Vec<ReviewSummaryView>,
    /// The messages the user sent the leader, oldest first.
    pub leader_messages: Vec<LeaderMessageView>,
    /// Every apply and undo to the user's folder, in order (`seq`), the newest last.
    pub applies: Vec<ApplyView>,
    /// The notices nobody dismissed and the last 50 that were, oldest first.
    pub notices: Vec<NoticeView>,
}

// ---- apply to the user's folder -----------------------------------------------------------------

/// What an apply or undo has done and may still do, for the header and the Apply button.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ApplyStatus {
    /// Leader mode: accepted subtasks that no apply in state `applied` carries yet (a rerun
    /// accepted after an apply counts again).
    pub pending_subtasks: u32,
    /// Manual mode: succeeded workers whose result no apply in state `applied` carries.
    pub pending_results: u32,
    /// An apply or undo is running now (or was cut short and waits for recovery).
    pub in_flight: bool,
    /// The newest apply, whatever its state; `None` before the first.
    pub last: Option<ApplyBrief>,
    /// The apply Undo would revert now; `None` when there is none or something blocks it.
    pub undoable_apply_id: Option<ApplyId>,
}

/// The newest apply in short.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ApplyBrief {
    pub id: ApplyId,
    pub seq: u32,
    pub state: ApplyState,
    /// How many subtasks it carried.
    pub subtasks: u32,
    /// How many paths it touched.
    pub files: u32,
    /// How many of them hold conflict markers.
    pub with_markers: u32,
    pub applied_at: Option<u64>,
    pub undone_at: Option<u64>,
}

/// One apply (and its undo) as the header, the dialog and the activity show it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ApplyView {
    pub id: ApplyId,
    pub orchestration_id: OrchestrationId,
    /// 1-based per orchestration.
    pub seq: u32,
    pub source: ApplySource,
    /// The worker of a manual apply.
    pub worker_id: Option<WorkerId>,
    pub state: ApplyState,
    pub mode: ApplyMode,
    /// The user's folder at apply time.
    pub folder: String,
    /// The folder's branch before the apply; `None` when detached.
    pub folder_branch: Option<String>,
    /// The folder's `HEAD` before the apply; `None` when unborn.
    pub folder_head: Option<String>,
    pub from_commit: String,
    pub to_commit: Option<String>,
    /// Manual: the worktree held files beyond the branch tip and they were included.
    pub included_uncommitted: bool,
    pub subtasks: Vec<AppliedSubtask>,
    pub files: Vec<AppliedFile>,
    /// Why and how a failed apply was rolled back.
    pub rollback: Option<RollbackReport>,
    /// What Undo did.
    pub undo: Option<UndoReport>,
    pub created_at: u64,
    pub applied_at: Option<u64>,
    pub undone_at: Option<u64>,
    /// When the user confirmed conflict markers for this apply (rule 56): the time the core
    /// received the confirmation. `None` for an apply that needed none.
    pub conflicts_confirmed_at: Option<u64>,
    /// Undo can revert this apply now: it is the latest one that reached the folder and nothing
    /// is running. Whether the repository is still there is checked when Undo is asked.
    pub undoable: bool,
    pub last_event_id: u64,
}

/// An item that stays in Needs you until the user dismisses it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct NoticeView {
    pub id: NoticeId,
    pub orchestration_id: OrchestrationId,
    pub kind: NoticeKind,
    /// The worker (or the leader) whose log has the entry.
    pub worker_id: WorkerId,
    pub apply_id: Option<ApplyId>,
    /// The files that hold conflict markers (`conflict_markers`).
    pub files: Vec<String>,
    /// The command that ran (`git_remote_command`).
    pub command: Option<String>,
    pub reach: Option<GitReach>,
    /// The refs of the user's repository that changed while a worker ran (`repository_changed`).
    pub refs: Vec<RefChange>,
    /// The change of the user's `HEAD`, when there was one (`repository_changed`).
    pub head: Option<HeadChange>,
    /// Why the repository check could not finish (`repository_unchecked`).
    pub message: Option<String>,
    pub created_at: u64,
    pub dismissed_at: Option<u64>,
    pub last_event_id: u64,
}

/// What an apply would do now, with the token that confirms it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ApplyPreview {
    /// Opaque; send it back to `apply`. It changes when anything the preview depends on does.
    pub token: String,
    pub source: ApplySource,
    /// The user's folder.
    pub folder: String,
    /// The folder's checked-out branch; `None` when detached.
    pub folder_branch: Option<String>,
    /// The folder's `HEAD`; `None` when unborn.
    pub folder_head: Option<String>,
    /// The branch the orchestration started on; `None` for a detached start.
    pub start_branch: Option<String>,
    /// The folder is on another branch than the one the orchestration started on.
    pub branch_differs: bool,
    /// Manual: the worker's worktree holds files beyond its branch tip, and they are included.
    pub included_uncommitted: bool,
    pub subtasks: Vec<AppliedSubtask>,
    /// The paths the apply writes (conflicts excluded).
    pub files: Vec<PlannedFile>,
    /// Paths where the folder already has the agent's version.
    pub unchanged: Vec<String>,
    pub conflicts: Vec<ApplyConflict>,
    /// Unix milliseconds the preview was computed at; its diffs show the folder as of then
    /// (rule 41).
    pub as_of: u64,
}

/// One path that cannot be applied as it is, with what each side did (rule 9).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ApplyConflict {
    pub path: String,
    pub old_path: Option<String>,
    pub kind: ConflictKind,
    pub yours: SideChange,
    pub agent: SideChange,
    /// What the conflict-markers mode does with this path (rule 53).
    pub resolution: ConflictResolution,
    /// Where the agents' version of a path that keeps yours can be read (rule 53), when the
    /// agents' side is not a deletion.
    pub agent_version: Option<String>,
}

/// Why a path cannot be applied as it is (rule 8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum ConflictKind {
    SameLines,
    BothAdded,
    DeletedByYou,
    DeletedByAgent,
    RenamedByYou,
    RenamedByAgent,
    Binary,
    Mode,
    Submodule,
    FileDirectory,
    IgnoredFile,
    SymlinkInPath,
    CaseClash,
    OutsideSparse,
}

/// What one side did to a path in a conflict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum SideAction {
    Modified,
    Deleted,
    Renamed,
    Added,
    IgnoredFile,
    Directory,
    File,
    SymlinkDir,
    CaseVariant,
    Sparse,
    None,
}

/// What one side did, with the new name for a rename.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SideChange {
    pub action: SideAction,
    pub to: Option<String>,
}

impl From<engine::ConflictKind> for ConflictKind {
    fn from(kind: engine::ConflictKind) -> Self {
        use engine::ConflictKind as K;
        match kind {
            K::SameLines => Self::SameLines,
            K::BothAdded => Self::BothAdded,
            K::DeletedByYou => Self::DeletedByYou,
            K::DeletedByAgent => Self::DeletedByAgent,
            K::RenamedByYou => Self::RenamedByYou,
            K::RenamedByAgent => Self::RenamedByAgent,
            K::Binary => Self::Binary,
            K::Mode => Self::Mode,
            K::Submodule => Self::Submodule,
            K::FileDirectory => Self::FileDirectory,
            K::IgnoredFile => Self::IgnoredFile,
            K::SymlinkInPath => Self::SymlinkInPath,
            K::CaseClash => Self::CaseClash,
            K::OutsideSparse => Self::OutsideSparse,
        }
    }
}

impl From<engine::SideAction> for SideAction {
    fn from(action: engine::SideAction) -> Self {
        use engine::SideAction as A;
        match action {
            A::Modified => Self::Modified,
            A::Deleted => Self::Deleted,
            A::Renamed => Self::Renamed,
            A::Added => Self::Added,
            A::IgnoredFile => Self::IgnoredFile,
            A::Directory => Self::Directory,
            A::File => Self::File,
            A::SymlinkDir => Self::SymlinkDir,
            A::CaseVariant => Self::CaseVariant,
            A::Sparse => Self::Sparse,
            A::None => Self::None,
        }
    }
}

impl From<engine::ApplyConflict> for ApplyConflict {
    fn from(conflict: engine::ApplyConflict) -> Self {
        let side = |side: engine::SideChange| SideChange {
            action: side.action.into(),
            to: side.to,
        };
        Self {
            path: conflict.path,
            old_path: conflict.old_path,
            kind: conflict.kind.into(),
            yours: side(conflict.yours),
            agent: side(conflict.agent),
            resolution: conflict.resolution.into(),
            agent_version: conflict.agent_version,
        }
    }
}

impl From<ApplyPreviewData> for ApplyPreview {
    fn from(data: ApplyPreviewData) -> Self {
        let ApplyPreviewData {
            preview,
            source,
            folder,
            start_branch,
            branch_differs,
            subtasks,
            as_of,
        } = data;
        Self {
            token: preview.token,
            source,
            folder,
            folder_branch: preview.folder_branch,
            folder_head: preview.folder_head,
            start_branch,
            branch_differs,
            included_uncommitted: preview.included_uncommitted,
            subtasks,
            files: preview.files,
            unchanged: preview.unchanged,
            conflicts: preview.conflicts.into_iter().map(Into::into).collect(),
            as_of,
        }
    }
}

/// How an `apply` call ended. Nothing was written unless `applied`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum ApplyOutcome {
    /// The work is in the folder (with conflict markers where the confirmation asked for them).
    Applied { apply: ApplyView },
    /// The token is stale: the folder or the work changed since the preview. Confirm this one.
    Changed { preview: ApplyPreview },
    /// There are conflicts and no `conflict_markers` confirmation came. Review the conflicts
    /// and confirm them with the counts of this preview, or cancel.
    Conflicts { preview: ApplyPreview },
}

/// Why an apply or undo cannot start; nothing changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ApplyBlocker {
    RepoMissing,
    NotARepository,
    BareRepository,
    /// A merge, rebase, cherry-pick, revert or bisect is in progress in the folder.
    OperationInProgress {
        operation: String,
    },
    NothingToApply,
    /// Another apply or undo is running in this repository.
    ApplyInProgress,
    /// The result cannot be applied (manual mode): not succeeded, or already applied.
    NotApplicable {
        reason: String,
    },
    /// The accepted work is no longer available (its branch or worktree was removed).
    ResultUnavailable,
    UnsafePath {
        path: String,
    },
    /// Only the latest apply can be undone.
    NotLastApply,
    AlreadyUndone,
}

impl From<&Blocker> for ApplyBlocker {
    fn from(blocker: &Blocker) -> Self {
        match blocker {
            Blocker::RepoMissing => Self::RepoMissing,
            Blocker::NotARepository => Self::NotARepository,
            Blocker::BareRepository => Self::BareRepository,
            Blocker::OperationInProgress { operation } => Self::OperationInProgress {
                operation: operation.clone(),
            },
            Blocker::NothingToApply => Self::NothingToApply,
            Blocker::ApplyInProgress => Self::ApplyInProgress,
            Blocker::NotApplicable { reason } => Self::NotApplicable {
                reason: reason.clone(),
            },
            Blocker::ResultUnavailable => Self::ResultUnavailable,
            Blocker::UnsafePath { path } => Self::UnsafePath { path: path.clone() },
            Blocker::NotLastApply => Self::NotLastApply,
            Blocker::AlreadyUndone => Self::AlreadyUndone,
        }
    }
}

// ---- leader orchestration rows ----------------------------------------------------------------

/// Where a subtask stands. `planned` waits for its dependencies, `ready` can start, `active` has
/// a worker running (or queued or waiting), `accepted` is merged into the orchestration branch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum SubtaskStatus {
    Planned,
    Ready,
    Active,
    Succeeded,
    Accepted,
    Conflict,
    Failed,
    Cancelled,
    Interrupted,
    /// A replan took it out of the plan.
    Removed,
}

/// A subtask named by id and ref.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SubtaskLink {
    pub id: TaskId,
    #[serde(rename = "ref")]
    pub reference: String,
}

/// The attempt that was merged into the orchestration branch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AcceptedView {
    pub worker_id: WorkerId,
    pub at: u64,
    /// The merge commit; `None` when the attempt changed nothing.
    pub commit: Option<String>,
}

/// The last refused acceptance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ConflictView {
    pub worker_id: WorkerId,
    pub files: Vec<String>,
}

/// A subtask of a leader orchestration. It follows its workers: it is sent again whenever one
/// of them (or the plan) changes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SubtaskView {
    pub id: TaskId,
    #[serde(rename = "ref")]
    pub reference: String,
    pub position: u32,
    pub title: String,
    pub slug: String,
    /// Cut at 16 KiB in lists and streams; `get_plan_version` has it in full.
    pub brief: String,
    pub brief_truncated: bool,
    pub provider: String,
    pub model: Option<String>,
    pub depends_on: Vec<SubtaskLink>,
    pub status: SubtaskStatus,
    /// The dependencies that are not accepted yet, by ref.
    pub blocked_by: Vec<String>,
    /// The pending plan version that changes, removes or reruns this subtask: it does not start
    /// and its result is not accepted until the user decides (rule 25).
    pub held_by_version: Option<u32>,
    pub latest_worker_id: Option<WorkerId>,
    /// How many workers ran for the subtask.
    pub attempts: u32,
    pub accepted: Option<AcceptedView>,
    pub conflict: Option<ConflictView>,
    pub last_event_id: u64,
}

/// One subtask of a plan version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PlanSubtaskView {
    #[serde(rename = "ref")]
    pub reference: String,
    pub title: String,
    pub brief: String,
    pub brief_truncated: bool,
    pub provider: String,
    pub model: Option<String>,
    /// Refs.
    pub depends_on: Vec<String>,
    /// The version asks to run the subtask again.
    pub rerun: bool,
}

/// A plan version.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PlanVersionView {
    pub orchestration_id: OrchestrationId,
    pub version: u32,
    pub author: Party,
    /// The approved version this one changes; `None` for the first plan.
    pub based_on: Option<u32>,
    /// The proposal a user edit started from.
    pub edits_version: Option<u32>,
    pub rationale: String,
    pub status: PlanStatus,
    pub feedback: Option<String>,
    pub created_at: u64,
    pub decided_at: Option<u64>,
    pub subtasks: Vec<PlanSubtaskView>,
    /// Against `based_on`; `None` for the first plan.
    pub diff: Option<PlanDiff>,
    pub last_event_id: u64,
}

/// Who asked a question.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct QuestionAsker {
    pub worker_id: WorkerId,
    pub role: WorkerRole,
    /// The ref of the worker's subtask; `None` for the leader.
    pub subtask_ref: Option<String>,
    pub subtask_title: Option<String>,
}

/// A question to the user or to the leader (rule 28).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct QuestionView {
    pub id: QuestionId,
    pub orchestration_id: OrchestrationId,
    /// `q4`.
    #[serde(rename = "ref")]
    pub reference: String,
    pub asked_by: QuestionAsker,
    pub addressed_to: Party,
    /// The worker question this one forwards to the user.
    pub forwards_question_id: Option<QuestionId>,
    pub question: String,
    /// Why it is asked.
    pub context: Option<String>,
    /// The answer the leader proposes.
    pub suggestion: Option<String>,
    pub state: QuestionState,
    pub answer: Option<String>,
    pub answered_by: Option<Party>,
    /// `worker_ended`, `removed_by_replan`, `orchestration_ended` or `call_cancelled`.
    pub close_reason: Option<String>,
    pub created_at: u64,
    pub answered_at: Option<u64>,
    pub last_event_id: u64,
}

/// A message the user sent the leader (rule 28a).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct LeaderMessageView {
    pub id: InboxId,
    pub orchestration_id: OrchestrationId,
    /// The order the leader receives its messages in.
    pub seq: u32,
    pub text: String,
    pub created_at: u64,
    /// Written to the leader's input; `None` while the leader is stopped.
    pub delivered_at: Option<u64>,
    /// The leader finished a turn after receiving it.
    pub settled_at: Option<u64>,
    pub last_event_id: u64,
}

/// How one check command ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CheckCommandView {
    pub command: String,
    pub exit_code: Option<i32>,
    pub signal: Option<i32>,
    pub duration_ms: u64,
    pub timed_out: bool,
    /// The last 4 KiB of the output.
    pub output: String,
    /// `output` is shorter than what the command printed.
    pub output_truncated: bool,
    /// The `seq` of the leader's log entry with the full output (`get_log_entry`).
    pub output_seq: Option<u64>,
}

/// A run of check commands (rule 31).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CheckView {
    pub id: CheckId,
    pub orchestration_id: OrchestrationId,
    /// `c2`.
    #[serde(rename = "ref")]
    pub reference: String,
    pub commands: Vec<String>,
    pub state: CheckState,
    /// One per command that ended.
    pub results: Vec<CheckCommandView>,
    pub requested_at: u64,
    pub ended_at: Option<u64>,
    pub last_event_id: u64,
}

/// The leader's summary of a finished orchestration, waiting for the user (rule 32).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ReviewSummaryView {
    pub id: SummaryId,
    pub orchestration_id: OrchestrationId,
    /// 1, 2, ... (rule 34).
    pub round: u32,
    pub plan_version: u32,
    pub body: SummaryBody,
    /// The orchestration branch against the base commit.
    pub changed_files: Vec<BranchFile>,
    /// The tip the summary describes.
    pub branch_commit: String,
    pub state: SummaryState,
    pub feedback: Option<String>,
    pub created_at: u64,
    pub decided_at: Option<u64>,
    pub last_event_id: u64,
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

/// Parameters of the methods that act on one orchestration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct OrchestrationParams {
    pub orchestration_id: OrchestrationId,
}

/// Parameters of `get_plan_version`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct GetPlanVersionParams {
    pub orchestration_id: OrchestrationId,
    pub version: u32,
}

/// Parameters of `approve_plan`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ApprovePlanParams {
    pub orchestration_id: OrchestrationId,
    pub version: u32,
    /// The user's own version of the plan; it becomes a new version approved in the same step.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub edited: Option<PlanInput>,
}

/// Parameters of `reject_plan`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RejectPlanParams {
    pub orchestration_id: OrchestrationId,
    pub version: u32,
    pub feedback: String,
}

/// Parameters of `answer_question`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AnswerQuestionParams {
    pub question_id: QuestionId,
    pub answer: String,
}

/// Parameters of `send_leader_message`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SendLeaderMessageParams {
    pub orchestration_id: OrchestrationId,
    pub text: String,
}

/// Parameters of `approve_result`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ApproveResultParams {
    pub orchestration_id: OrchestrationId,
    pub summary_id: SummaryId,
}

/// Parameters of `request_changes`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RequestChangesParams {
    pub orchestration_id: OrchestrationId,
    pub summary_id: SummaryId,
    pub feedback: String,
}

/// Parameters of `preview_apply`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PreviewApplyParams {
    pub orchestration_id: OrchestrationId,
    /// Required in a manual orchestration (the result to apply), refused in a leader one.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub worker_id: Option<WorkerId>,
}

/// Parameters of `apply`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ApplyParams {
    pub orchestration_id: OrchestrationId,
    /// As in `preview_apply`.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub worker_id: Option<WorkerId>,
    /// The `token` of the preview the user confirmed.
    pub token: String,
    /// The user's confirmation of conflict markers (rules 9, 52 to 56): the counts of the
    /// preview they reviewed. Without it conflicts stop the apply (`conflicts`); with counts
    /// that differ from the preview's groups the call fails with `invalid_input`.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub conflict_markers: Option<MarkersConfirmation>,
}

/// Parameters of `undo_apply`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct UndoApplyParams {
    pub orchestration_id: OrchestrationId,
    pub apply_id: ApplyId,
}

/// Parameters of `dismiss_notice`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DismissNoticeParams {
    pub orchestration_id: OrchestrationId,
    pub notice_id: NoticeId,
}

// ---- subscription -----------------------------------------------------------------------------

/// Which log entries and detail rows a subscription wants. Summary changes (workers and
/// orchestrations) are always sent whatever the scope.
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
#[allow(
    clippy::large_enum_variant,
    reason = "a stream message is built once and moved to the client; boxing the batch would change every client's match"
)]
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
    // The detail rows of the leader tables. Like entries they are sent only for the
    // orchestrations in the entry scope (`Orchestration` or `All`); summaries and workers are
    // not scoped.
    /// Subtasks whose row, worker or plan changed.
    pub subtasks: Vec<SubtaskView>,
    pub plans: Vec<PlanVersionView>,
    pub questions: Vec<QuestionView>,
    pub checks: Vec<CheckView>,
    pub summaries: Vec<ReviewSummaryView>,
    pub leader_messages: Vec<LeaderMessageView>,
    // The rows of the apply feature, also of manual orchestrations.
    /// Every apply of an orchestration with an apply that changed (`undoable` of the older ones
    /// follows the newest).
    pub applies: Vec<ApplyView>,
    pub notices: Vec<NoticeView>,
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
