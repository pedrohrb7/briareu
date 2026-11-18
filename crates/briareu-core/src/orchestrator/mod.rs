//! The orchestrator: creates orchestrations, runs their workers under a concurrency limit,
//! cancels them, watches the repository, recovers after a crash and shuts down (spec 4.5, 4.7).
//!
//! It is the engine the public API (phase 1 step 8) wraps. Everything it does to the data goes
//! through the store's writer; it never writes SQLite itself.
//!
//! # Moving parts
//!
//! - [`Orchestrator::open`] opens the [`Store`] (which takes the data directory lock), runs
//!   [`recovery`] and returns the orchestrator.
//! - [`Orchestrator::create`] validates, resolves the repository, writes the rows and starts a
//!   dispatcher task (and a repository watcher) for the new orchestration.
//! - The dispatcher ([`dispatch`]) walks the workers in written order, takes a semaphore permit
//!   for each and spawns [`run_worker`](crate::runner::run_worker) with the permit inside the
//!   task, so the permit is released when the worker ends.
//! - [`Orchestrator::cancel`] and [`Orchestrator::shutdown`] stop workers through their
//!   [`StopSignal`](crate::runner::StopSignal)s; workers that never started are settled
//!   directly.
//!
//! # Queued workers and the claim
//!
//! A queued worker can be started by the dispatcher or settled (cancelled, interrupted,
//! failed because the repository vanished) by somebody else. [`registry::WorkerSlot`] decides
//! in memory which one happens, so exactly one side writes the worker's next transition. The
//! runner additionally backs off cleanly when the writer refuses its `queued -> starting`
//! transition, so even a decision that is lost anyway can never spawn a process.
//!
//! # Ownership
//!
//! Every task has an owner: workers belong to their dispatcher's `JoinSet`, the dispatcher and
//! watcher handles to the registry, and [`Orchestrator::shutdown`] joins them with a bound.
//! Dropping the orchestrator without `shutdown` stops the work (best effort, without blocking)
//! and lets the store close once the dispatchers finished settling their workers.

pub(crate) mod agent_defs;
pub(crate) mod apply;
pub(crate) mod diff;
mod dispatch;
pub(crate) mod first_commit;
pub(crate) mod guard;
mod leader;
mod recovery;
mod registry;
pub(crate) mod repo_check;
pub(crate) mod sandbox;
#[cfg(test)]
mod tests;
mod validate;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use tokio::runtime::Handle;
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tracing::Instrument;
use ts_rs::TS;

pub(crate) use self::dispatch::repo_present_blocking;
pub(crate) use self::first_commit::FirstCommitOffer;
pub use self::leader::plan::{
    DiffChange, DiffSubtask, PlanDiff, PlanField, PlanInput, PlanSubtaskInput,
};
pub(crate) use self::leader::plan::{PlanBody, diff as plan_diff, held_refs};
pub(crate) use self::leader::prompts::CheckCommandResult;
pub use self::leader::review::{
    CleanupError, CleanupReport, SummaryBody, SummarySubtask, SummaryVerdict,
};
pub(crate) use self::leader::{LeaderError, NewLeaderOrchestration};
pub(crate) use self::recovery::RecoveryReport;
use self::registry::{OrchestrationEntry, Registry, WorkerSlot};
use crate::adapter::AgentAdapter;
use crate::adapter::claude_code::ClaudeCodeAdapter;
use crate::git::{Git, GitError};
use crate::id::{ApplyId, NoticeId, OrchestrationId, TaskId, WorkerId};
use crate::log::RunnerRecord;
use crate::runner::Timing;
use crate::slug;
use crate::state::{InterruptReason, StateReason, StopReason, WorkerRole, WorkerState};
use crate::store::rows::{
    AGENT_DEFAULTS_KEY, AgentDefaults, OrchestrationInsert, OrchestrationRow, PermissionMode,
    TaskRow, WorkerInsert, WorkerPatch, WorkerRow,
};
use crate::store::writer::{WriteError, WriteMsg};
use crate::store::{CommittedBatch, OpenError, Store, StoreConfig, read, unix_millis};

/// The provider column value: phase 1 runs Claude Code only.
const PROVIDER: &str = "claude_code";

/// How many dirty paths a preflight reports (spec 5.2).
const DIRTY_PATH_LIMIT: usize = 50;

/// Added to the kill grace and the pipe draining when shutdown waits for the dispatchers.
const SHUTDOWN_MARGIN: Duration = Duration::from_secs(10);

/// Bounds of the concurrency setting (rule 8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ConcurrencyLimits {
    pub min: u8,
    pub max: u8,
    pub default: u8,
}

/// The input limits of spec 5.2 and 5.4.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Limits {
    pub concurrency: ConcurrencyLimits,
    pub title_max: usize,
    pub brief_max: usize,
    pub goal_max: usize,
    pub tasks_max: usize,
    pub allowed_commands_max: usize,
    pub allowed_command_max: usize,
    /// The longest message to the leader, in characters.
    pub message_max: usize,
    /// The longest feedback (plan rejection, requested changes), in characters.
    pub feedback_max: usize,
    /// The longest answer to a question, in characters.
    pub answer_max: usize,
    /// The longest subtask key of a plan.
    pub key_max: usize,
    /// The longest model name.
    pub model_max: usize,
    /// The longest rationale of a plan.
    pub rationale_max: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            concurrency: ConcurrencyLimits {
                min: 1,
                max: 8,
                default: 4,
            },
            title_max: 120,
            brief_max: 100_000,
            goal_max: 4000,
            tasks_max: 50,
            allowed_commands_max: 50,
            allowed_command_max: 200,
            message_max: crate::mcp::tools::TEXT_MAX,
            feedback_max: crate::mcp::tools::TEXT_MAX,
            answer_max: crate::mcp::tools::TEXT_MAX,
            key_max: leader::plan::KEY_MAX,
            model_max: leader::plan::MODEL_MAX,
            rationale_max: leader::plan::RATIONALE_MAX,
        }
    }
}

/// One hand-written subtask (rule 5).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct NewTask {
    pub title: String,
    /// The worker's whole prompt.
    pub brief: String,
}

/// Everything the user enters to start an orchestration (spec 5.2). Fields with a default may
/// be left out of the JSON.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct NewOrchestration {
    pub goal: String,
    pub repo_path: String,
    pub tasks: Vec<NewTask>,
    /// 1 to 8; the limits' default (4) when absent.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub concurrency: Option<u8>,
    /// The model to request; the CLI's default when absent.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub model: Option<String>,
    /// The command allowlist (rule 9a).
    #[serde(default)]
    pub allowed_commands: Vec<String>,
    /// The explicit opt-in to `bypassPermissions` (rule 9). Refused with
    /// `bypass_unavailable` when the sandbox cannot run.
    #[serde(default)]
    pub bypass_permissions: bool,
    /// Agents may use git remotes in this orchestration (rule 2c); off by default.
    #[serde(default)]
    pub allow_git_remotes: bool,
    /// The user saw the dirty working tree warning and wants to go on (rule 4).
    #[serde(default)]
    pub confirm_dirty: bool,
    /// Whether the workers load the user's configuration (rule 19: Isolated when left out).
    /// Stored once with the orchestration; the Settings default is the form's business.
    #[serde(default)]
    pub workers_config: crate::adapter::ConfigSource,
}

/// One problem with the input, next to the field it belongs to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FieldError {
    /// For example `goal`, `tasks[2].title`, `allowed_commands[0]`.
    pub field: String,
    pub message: String,
}

/// What a repository looks like right now (spec 5.2 `RepoPreflight`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct RepoPreflight {
    /// The top level of the working tree.
    pub(crate) repo_root: PathBuf,
    pub(crate) head_commit: String,
    /// The checked-out branch; `None` for a detached `HEAD`.
    pub(crate) head_ref: Option<String>,
    /// How many paths have uncommitted changes (untracked files included).
    pub(crate) dirty_count: usize,
    /// The first 50 of them.
    pub(crate) dirty_paths: Vec<String>,
    /// What Mine leaves out for this repository (rule 10, the Mine warning).
    pub(crate) user_config: UserConfigNotes,
}

/// The most paths [`UserConfigNotes::left_out`] lists; the rest is only counted.
pub(crate) const LEFT_OUT_MAX: usize = 20;

/// What an agent that loads the user's configuration ([`ConfigSource::Mine`]) would not read
/// in its worktree for one repository (spec 6, "What Mine leaves out"). Read-only and cheap.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct UserConfigNotes {
    /// Instruction files git does not track (ignored ones included) that the worktree lacks,
    /// at most [`LEFT_OUT_MAX`], relative to the repository root (absolute above it).
    /// `.claude/settings.local.json` is never listed: the main checkout's file always loads.
    pub(crate) left_out: Vec<String>,
    /// How many more there are beyond [`left_out`](Self::left_out).
    pub(crate) left_out_more: usize,
    /// Whether the repository's `.claude/settings.local.json` loads: false on Windows, for a
    /// repository at the user's home folder and for one the user does not own.
    pub(crate) local_settings_load: bool,
    /// The user and project agents whose definition sets `isolation: worktree` (refused while
    /// the orchestration runs), at most [`agent_defs::ISOLATED_MAX`]; plugin agents are not
    /// listed.
    pub(crate) isolated_agents: Vec<String>,
    /// How many more there are beyond [`isolated_agents`](Self::isolated_agents).
    pub(crate) isolated_agents_more: usize,
}

/// What the preflight reads from the machine besides git.
#[derive(Debug, Clone)]
pub(crate) struct PreflightEnv {
    /// The user's home folder; `None` when unknown.
    pub(crate) home: Option<PathBuf>,
    /// The data directory, whose `worktrees/` folder holds the agents' worktrees.
    pub(crate) data_dir: PathBuf,
    /// The user's Claude Code folder; `None` reads no user agents.
    pub(crate) claude_config_dir: Option<PathBuf>,
}

/// An orchestration as [`Orchestrator::create`] left it: re-read after the writer acknowledged,
/// before the first worker could start, so every worker is `queued`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CreatedOrchestration {
    pub(crate) orchestration: OrchestrationRow,
    pub(crate) tasks: Vec<TaskRow>,
    pub(crate) workers: Vec<WorkerRow>,
}

/// Everything the orchestrator is configured with.
#[derive(Debug, Clone)]
pub(crate) struct OrchestratorConfig {
    pub(crate) data_dir: PathBuf,
    /// The agent CLI to launch ("claude"; tests pass the fake agent).
    pub(crate) agent_program: String,
    pub(crate) timing: Timing,
    pub(crate) store: StoreConfig,
    /// How often the repository watcher looks while an orchestration has active workers.
    pub(crate) watcher_interval: Duration,
    pub(crate) limits: Limits,
    /// Where workers' private temporary folders go (spec 7.3): `<home>/.config/briareu/tmp` by
    /// default. The core never reads the environment for it; the CLI and the desktop app read
    /// `BRIAREU_TMP_ROOT` and set it.
    pub(crate) temp_root: PathBuf,
    /// Overrides the sandbox detection (tests); `None` looks at the machine at each creation.
    pub(crate) sandbox_support: Option<sandbox::SandboxSupport>,
    /// The user's home folder for the preflight of Mine (local settings do not load for a
    /// repository at the home folder); `None` reads `std::env::home_dir()`.
    pub(crate) home_dir: Option<PathBuf>,
    /// The user's Claude Code folder (`CLAUDE_CONFIG_DIR`, else `<home>/.claude`), set by the
    /// CLI and the desktop app; the core never reads the environment for it. `None` reads no
    /// user agents, so the subagent gate refuses them as unknown.
    pub(crate) claude_config_dir: Option<PathBuf>,
}

impl OrchestratorConfig {
    /// The defaults of the spec for `data_dir`.
    pub(crate) fn new(data_dir: impl Into<PathBuf>) -> Self {
        let data_dir = data_dir.into();
        Self {
            temp_root: sandbox::default_temp_root(&data_dir),
            data_dir,
            agent_program: "claude".to_owned(),
            timing: Timing::default(),
            store: StoreConfig::default(),
            watcher_interval: Duration::from_secs(5),
            limits: Limits::default(),
            sandbox_support: None,
            home_dir: None,
            claude_config_dir: None,
        }
    }
}

/// Why an orchestrator operation failed.
#[derive(Debug, thiserror::Error)]
pub(crate) enum OrchestratorError {
    /// The input broke the rules of spec 5.4; every problem is listed.
    #[error("invalid input: {}", describe(.0))]
    InvalidInput(Vec<FieldError>),
    /// `bypass_permissions` was asked and Claude Code's sandbox cannot run here (spec 8).
    #[error("skipping permission prompts is unavailable: {reason}")]
    BypassUnavailable { reason: String },
    #[error("the repository path does not exist or is not a directory: {}", .path.display())]
    RepoNotFound { path: PathBuf },
    #[error("not a git repository: {}", .path.display())]
    RepoNotGit {
        path: PathBuf,
        /// What the user can do about it (spec 17.2); `None` when nothing is offered.
        offer: Option<FirstCommitOffer>,
    },
    #[error("bare repository (no working tree): {}", .path.display())]
    RepoBare { path: PathBuf },
    #[error("the repository has no commits yet: {}", .path.display())]
    RepoNoCommits {
        path: PathBuf,
        offer: Option<FirstCommitOffer>,
    },
    /// Rule 4: the working tree is dirty and the user did not confirm.
    #[error("the working tree has {dirty_count} uncommitted change(s); confirm to go on")]
    DirtyTreeUnconfirmed {
        dirty_count: usize,
        dirty_paths: Vec<String>,
    },
    #[error("git: {0}")]
    Git(#[from] GitError),
    #[error("git did not answer within {} s", .0.as_secs())]
    GitTimeout(Duration),
    #[error("worker {0} not found")]
    WorkerNotFound(WorkerId),
    #[error("apply {0} not found")]
    ApplyNotFound(ApplyId),
    #[error("notice {0} not found")]
    NoticeNotFound(NoticeId),
    /// An apply or undo cannot start (spec 2.9); nothing changed.
    #[error("cannot apply: {0}")]
    ApplyBlocked(apply::Blocker),
    /// The apply engine failed on I/O or a task (not a git timeout or a refusal).
    #[error("the apply failed: {0}")]
    Apply(String),
    /// The worker cannot be cancelled: it already ended (or is being settled right now).
    #[error("worker {worker_id} is {} and cannot be cancelled", .state.as_str())]
    Conflict {
        worker_id: WorkerId,
        state: WorkerState,
    },
    #[error(transparent)]
    Open(#[from] OpenError),
    /// The writer refused a message.
    #[error("the store refused a write: {0}")]
    Write(#[from] WriteError),
    #[error("database error: {0}")]
    Database(#[from] rusqlite::Error),
    /// The orchestrator (or its store) is shutting down or gone.
    #[error("the orchestrator is shut down")]
    ShutDown,
    /// A decision about an orchestration with a leader was refused.
    #[error(transparent)]
    Leader(#[from] LeaderError),
    /// A background task could not be joined.
    #[error("a background task failed: {0}")]
    Task(String),
}

fn describe(errors: &[FieldError]) -> String {
    errors
        .iter()
        .map(|error| format!("{}: {}", error.field, error.message))
        .collect::<Vec<_>>()
        .join("; ")
}

/// Maps git's repository errors to the typed ones (spec 5.2).
fn repo_error(error: GitError) -> OrchestratorError {
    match error {
        GitError::NotFound(path) => OrchestratorError::RepoNotFound { path },
        GitError::NotARepository(path) => OrchestratorError::RepoNotGit { path, offer: None },
        GitError::Bare(path) => OrchestratorError::RepoBare { path },
        other => OrchestratorError::Git(other),
    }
}

/// Resolves `path` to a repository with at least one commit and reports its `HEAD` and dirty
/// state. The same checks `create` makes, exposed so the UI can warn before the user submits.
///
/// Errors: [`RepoNotFound`](OrchestratorError::RepoNotFound),
/// [`RepoNotGit`](OrchestratorError::RepoNotGit), [`RepoBare`](OrchestratorError::RepoBare),
/// [`RepoNoCommits`](OrchestratorError::RepoNoCommits) (rule 2).
pub(crate) async fn preflight_repository(
    git: &Git,
    path: &Path,
    env: &PreflightEnv,
) -> Result<RepoPreflight, OrchestratorError> {
    let repo_root = git.repo_root(path).await.map_err(repo_error)?;
    let head_commit =
        git.head_commit(&repo_root)
            .await?
            .ok_or_else(|| OrchestratorError::RepoNoCommits {
                path: repo_root.clone(),
                offer: None,
            })?;
    let head_ref = git.head_ref(&repo_root).await?;
    let (dirty_count, dirty_paths) = git.dirty_paths(&repo_root, DIRTY_PATH_LIMIT).await?;
    // Only a note for the Mine warning: a failure to compute it must not fail the preflight or
    // the creation that runs it.
    let user_config = notes_or_empty(user_config_notes(git, &repo_root, env).await, &repo_root);
    Ok(RepoPreflight {
        repo_root,
        head_commit,
        head_ref,
        dirty_count,
        dirty_paths,
        user_config,
    })
}

/// The notes, or empty ones (logged) when they could not be worked out.
fn notes_or_empty(
    notes: Result<UserConfigNotes, OrchestratorError>,
    repo_root: &Path,
) -> UserConfigNotes {
    notes.unwrap_or_else(|error| {
        tracing::warn!(%error, repo = %repo_root.display(), "could not work out what Mine leaves out");
        UserConfigNotes {
            left_out: Vec::new(),
            left_out_more: 0,
            local_settings_load: true,
            isolated_agents: Vec::new(),
            isolated_agents_more: 0,
        }
    })
}

/// The per-kind folders of the CLI's configuration: the main checkout's folder is read only
/// when the worktree has none, so an untracked entry matters only while git tracks files in
/// the same folder (rule 10).
const KIND_FOLDERS: [&str; 3] = ["skills", "agents", "commands"];

/// Computes [`UserConfigNotes`]: one `git ls-files --others` call for the files in the
/// repository, one more per kind folder that has untracked entries, and a few `stat` calls
/// for the folders above the repository.
async fn user_config_notes(
    git: &Git,
    repo_root: &Path,
    env: &PreflightEnv,
) -> Result<UserConfigNotes, OrchestratorError> {
    let always = [
        ":(glob)**/CLAUDE.md",
        ":(glob)**/CLAUDE.local.md",
        ":(glob).claude/CLAUDE.md",
        ":(glob).claude/rules/**",
    ];
    let kind_specs: Vec<String> = KIND_FOLDERS
        .iter()
        .map(|kind| format!(":(glob).claude/{kind}/**"))
        .collect();
    let mut specs: Vec<&str> = always.to_vec();
    specs.extend(kind_specs.iter().map(String::as_str));
    // Ignored matches count only where the CLI would load them: at the repository root and under
    // `.claude/`. Deeper, an ignored `CLAUDE.md` is a dependency's (`node_modules`, `vendor`), so
    // the query that lists ignored files gets only those two places and git never walks the
    // ignored trees. Untracked files that are not ignored count anywhere.
    let mut root_specs: Vec<&str> = vec![":(glob)CLAUDE.md", ":(glob)CLAUDE.local.md"];
    root_specs.extend(
        specs
            .iter()
            .filter(|spec| spec.starts_with(":(glob).claude/")),
    );
    let mut found = git.untracked_matching(repo_root, &root_specs).await?;
    for path in git.untracked_unignored_matching(repo_root, &specs).await? {
        if !found.contains(&path) {
            found.push(path);
        }
    }
    found.sort();
    let found = found.into_iter();

    let mut left_out = Vec::new();
    // Per kind folder: does git track files in it (asked once, only for kinds with a match)?
    let mut tracked_kinds: Vec<(&str, bool)> = Vec::new();
    for path in found {
        let kind = KIND_FOLDERS
            .iter()
            .find(|kind| path.starts_with(&format!(".claude/{kind}/")));
        if let Some(kind) = kind {
            let tracked = match tracked_kinds.iter().find(|(known, _)| known == kind) {
                Some((_, tracked)) => *tracked,
                None => {
                    let spec = format!(":(glob).claude/{kind}/**");
                    let tracked = !git
                        .tracked_matching(repo_root, &[spec.as_str()])
                        .await?
                        .is_empty();
                    tracked_kinds.push((kind, tracked));
                    tracked
                }
            };
            if !tracked {
                continue;
            }
        }
        left_out.push(path);
    }

    left_out.extend(above_repository(repo_root, &env.data_dir).await);
    let left_out_more = left_out.len().saturating_sub(LEFT_OUT_MAX);
    left_out.truncate(LEFT_OUT_MAX);

    let root = tokio::fs::canonicalize(repo_root)
        .await
        .unwrap_or_else(|_| repo_root.to_path_buf());
    let home = match &env.home {
        Some(home) => tokio::fs::canonicalize(home).await.ok(),
        None => None,
    };
    let owned = owned_by_user(repo_root, &env.data_dir).await;
    let (agents_root, config_dir) = (repo_root.to_path_buf(), env.claude_config_dir.clone());
    let (isolated_agents, isolated_agents_more) = tokio::task::spawn_blocking(move || {
        agent_defs::isolated_agents(&agents_root, config_dir.as_deref())
    })
    .await
    .map_err(|error| OrchestratorError::Task(error.to_string()))?;
    Ok(UserConfigNotes {
        left_out,
        left_out_more,
        local_settings_load: local_settings_load(&root, home.as_deref(), owned),
        isolated_agents,
        isolated_agents_more,
    })
}

/// Instruction files in the folders above `repo_root` that do not also sit above the
/// worktrees folder: those load in the worktree too, so they are not left out. Absolute paths,
/// nearest folder first.
async fn above_repository(repo_root: &Path, data_dir: &Path) -> Vec<String> {
    let worktrees = data_dir.join("worktrees");
    let worktrees = tokio::fs::canonicalize(data_dir)
        .await
        .map_or(worktrees, |data| data.join("worktrees"));
    let mut found = Vec::new();
    for folder in repo_root.ancestors().skip(1) {
        if worktrees.starts_with(folder) {
            continue;
        }
        for name in ["CLAUDE.md", "CLAUDE.local.md", ".claude/CLAUDE.md"] {
            let candidate = folder.join(name);
            if tokio::fs::metadata(&candidate)
                .await
                .is_ok_and(|meta| meta.is_file())
            {
                found.push(candidate.to_string_lossy().into_owned());
            }
        }
    }
    found
}

/// Whether the user owns `repo_root`. The process's uid is the owner of the data directory,
/// which this process created (the standard library has no uid call and `unsafe` is
/// forbidden). `None` when the owner cannot be read.
#[cfg(unix)]
async fn owned_by_user(repo_root: &Path, data_dir: &Path) -> Option<bool> {
    use std::os::unix::fs::MetadataExt;
    let root = tokio::fs::metadata(repo_root).await.ok()?.uid();
    let user = tokio::fs::metadata(data_dir).await.ok()?.uid();
    Some(same_owner(root, user))
}

#[cfg(not(unix))]
async fn owned_by_user(_repo_root: &Path, _data_dir: &Path) -> Option<bool> {
    None
}

/// The owner comparison: the user owns the repository root when the uids are the same.
#[cfg(unix)]
const fn same_owner(root_uid: u32, user_uid: u32) -> bool {
    root_uid == user_uid
}

/// Claude Code keeps `.claude/settings.local.json` with the worktree (so it does not load from
/// the main checkout) on Windows, for a repository at the home folder and, on Unix, for one
/// the user does not own. An unreadable owner counts as the user's own (the documented
/// default).
fn local_settings_load(root: &Path, home: Option<&Path>, owned: Option<bool>) -> bool {
    !cfg!(windows) && home != Some(root) && owned.unwrap_or(true)
}

/// State shared by the handle, the dispatchers and the watchers.
struct Inner {
    config: OrchestratorConfig,
    runtime: Handle,
    git: Git,
    adapter: Arc<dyn AgentAdapter>,
    /// `None` once shut down.
    store: Mutex<Option<Store>>,
    tx: mpsc::Sender<WriteMsg>,
    registry: Mutex<Registry>,
    shutting_down: AtomicBool,
    recovery: RecoveryReport,
    /// The MCP server of the leaders, started when the first one needs it (phase 2a, spec 4).
    mcp: tokio::sync::Mutex<Option<crate::mcp::McpServer>>,
    /// Serializes the lazy creation of conductors, so two commands never create two.
    conductor_gate: tokio::sync::Mutex<()>,
    /// What the hook endpoint knows about the running workers (spec 7.2, 7.4).
    guard: Arc<guard::Guard>,
    /// The file versions of the latest apply preview per orchestration (or manual worker),
    /// for the diffs of the apply dialog (spec 16.5). Never held across an await.
    previews: Mutex<diff::PreviewCache>,
    /// The first commit preview cache and the previews in flight (spec 17.7). Never held across
    /// an await.
    first_commits: Mutex<first_commit::State>,
    /// Replaces the engine's configuration, so tests isolate git from the machine.
    #[cfg(test)]
    first_commit_config: Mutex<Option<crate::first_commit::Config>>,
}

impl Inner {
    /// Where the private temporary folders of this data directory's workers go.
    pub(crate) fn temp_settings(&self) -> sandbox::TempSettings {
        sandbox::TempSettings::new(self.config.temp_root.clone(), &self.config.data_dir)
    }

    /// The guard of one worker launch: a token for `caller` and the settings file at
    /// `<data dir>/run/<worker id>-<attempt>.settings.json`. Starts the local server on first
    /// use; its `/hooks` routes sit next to `/mcp`.
    pub(crate) async fn guard_attachment(
        self: &Arc<Self>,
        caller: crate::mcp::auth::Caller,
        attempt: u32,
        allow_remotes: bool,
    ) -> Result<(crate::mcp::auth::RunToken, crate::adapter::GuardAttachment), OrchestratorError>
    {
        let worker_id = caller.worker_id();
        let settings_path = self
            .config
            .data_dir
            .join("run")
            .join(format!("{worker_id}-{attempt}.settings.json"));
        let (token, mcp) = self.mcp_attachment(caller, settings_path.clone()).await?;
        let base = mcp.url.strip_suffix(crate::mcp::PATH).unwrap_or(&mcp.url);
        let guard = crate::adapter::GuardAttachment {
            hook_url: format!("{base}/hooks"),
            bearer_token: mcp.bearer_token,
            settings_path,
            allow_remotes,
        };
        Ok((token, guard))
    }
}

impl Drop for Inner {
    /// Without [`Orchestrator::shutdown`], the last reference is often released by a dispatcher
    /// task, and dropping the store there would block a runtime worker thread while the writer
    /// drains and joins. Inside a runtime the store is closed on the blocking pool instead.
    fn drop(&mut self) {
        let store = self
            .store
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(store) = store {
            if Handle::try_current().is_ok() {
                // Detached: the store releases its lock when the blocking task ends.
                drop(self.runtime.spawn_blocking(move || store.shutdown()));
            } else {
                store.shutdown();
            }
        }
    }
}

impl Inner {
    fn registry(&self) -> MutexGuard<'_, Registry> {
        self.registry.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn store(&self) -> MutexGuard<'_, Option<Store>> {
        self.store.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn is_shutting_down(&self) -> bool {
        self.shutting_down.load(Ordering::Acquire)
    }

    /// Refuses `bypass_permissions` when the sandbox cannot run (spec 8): CONSTRAINTS.md lets
    /// permission-skipping modes run only confined.
    fn check_bypass(&self, bypass: bool) -> Result<(), OrchestratorError> {
        if !bypass {
            return Ok(());
        }
        let support = self
            .config
            .sandbox_support
            .clone()
            .unwrap_or_else(sandbox::SandboxSupport::detect);
        match support.refusal() {
            None => Ok(()),
            Some(reason) => Err(OrchestratorError::BypassUnavailable { reason }),
        }
    }

    fn ensure_running(&self) -> Result<(), OrchestratorError> {
        if self.is_shutting_down() {
            Err(OrchestratorError::ShutDown)
        } else {
            Ok(())
        }
    }

    async fn send(&self, msg: WriteMsg) -> Result<(), OrchestratorError> {
        self.tx
            .send(msg)
            .await
            .map_err(|_| OrchestratorError::ShutDown)
    }

    /// Runs a read query on a fresh read-only connection, on the blocking pool.
    async fn read<T: Send + 'static>(
        &self,
        query: impl FnOnce(&Connection) -> rusqlite::Result<T> + Send + 'static,
    ) -> Result<T, OrchestratorError> {
        let conn = {
            let store = self.store();
            store
                .as_ref()
                .ok_or(OrchestratorError::ShutDown)?
                .reader()?
        };
        self.runtime
            .spawn_blocking(move || query(&conn))
            .await
            .map_err(|error| OrchestratorError::Task(error.to_string()))?
            .map_err(OrchestratorError::from)
    }

    async fn worker_row(&self, id: WorkerId) -> Result<Option<WorkerRow>, OrchestratorError> {
        self.read(move |conn| read::worker(conn, id)).await
    }

    /// A state change, acknowledged after it was committed.
    async fn write_transition(
        &self,
        worker_id: WorkerId,
        to: WorkerState,
        reason: Option<StateReason>,
        message: Option<String>,
        patch: WorkerPatch,
    ) -> Result<(), OrchestratorError> {
        let (ack, answer) = oneshot::channel();
        self.send(WriteMsg::Transition {
            worker_id,
            to,
            reason,
            message,
            patch,
            ack: Some(ack),
        })
        .await?;
        answer.await.map_err(|_| OrchestratorError::ShutDown)??;
        Ok(())
    }

    /// A runner entry (with an optional row patch), acknowledged after it was committed.
    async fn write_record(
        &self,
        worker_id: WorkerId,
        record: RunnerRecord,
        patch: WorkerPatch,
    ) -> Result<(), OrchestratorError> {
        let (ack, answer) = oneshot::channel();
        self.send(WriteMsg::Record {
            worker_id,
            record,
            patch,
            ack: Some(ack),
        })
        .await?;
        answer.await.map_err(|_| OrchestratorError::ShutDown)??;
        Ok(())
    }

    /// Ends a worker that never ran, the way a stop with `reason` ends a running one. Only the
    /// caller that won [`WorkerSlot::claim_settle`] may call it.
    async fn settle_unstarted(&self, worker_id: WorkerId, reason: StopReason) {
        let class = crate::state::classify_exit(
            Some(reason),
            crate::state::ExitInfo::default(),
            None,
            false,
        );
        let now = unix_millis();
        let patch = WorkerPatch {
            ended_at: Some(now),
            cancel_requested_at: (reason == StopReason::Cancel).then_some(now),
            ..WorkerPatch::default()
        };
        if let Err(error) = self
            .write_transition(worker_id, class.state, class.reason, class.message, patch)
            .await
        {
            tracing::error!(%error, %worker_id, "could not settle a worker that never started");
        }
    }

    /// The last resort for a worker whose task vanished while its row says it is active:
    /// `interrupted(app_closed)`, valid from `starting` and `running`.
    async fn settle_unstarted_after_start(&self, worker_id: WorkerId) {
        let reason = Some(StateReason::Interrupt(InterruptReason::AppClosed));
        let patch = WorkerPatch {
            ended_at: Some(unix_millis()),
            ..WorkerPatch::default()
        };
        if let Err(error) = self
            .write_transition(worker_id, WorkerState::Interrupted, reason, None, patch)
            .await
        {
            tracing::error!(%error, %worker_id, "could not interrupt a worker whose task is gone");
        }
    }

    /// Starts shutting down: no new work, every active worker is told to stop with
    /// [`StopReason::Shutdown`], dispatchers are told to settle their queue, watchers end.
    /// Returns the dispatcher handles (`None` when shutdown had already begun). Never waits.
    fn begin_shutdown(&self) -> Option<Vec<JoinHandle<()>>> {
        if self.shutting_down.swap(true, Ordering::AcqRel) {
            return None;
        }
        let mut registry = self.registry();
        let mut dispatchers = Vec::new();
        for entry in registry.entries_mut() {
            entry.halt.cancel();
            if let Some(watcher) = entry.watcher.take() {
                watcher.abort();
            }
            dispatchers.extend(entry.dispatcher.take());
            dispatchers.extend(entry.conductor.take());
        }
        for slot in registry.slots() {
            slot.stop.stop(StopReason::Shutdown);
        }
        Some(dispatchers)
    }
}

/// The engine behind the API: orchestrations, their workers and the store they write to.
pub(crate) struct Orchestrator {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for Orchestrator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Orchestrator")
            .field("data_dir", &self.inner.config.data_dir)
            .finish_non_exhaustive()
    }
}

impl Orchestrator {
    /// Opens the data directory (taking its lock), recovers what a crash left behind (spec
    /// 4.7) and returns the orchestrator. Workers run on `runtime`; the core never creates one.
    ///
    /// A relative `data_dir` is made absolute first, so worktree paths stay valid whatever the
    /// working directory of git is.
    pub(crate) async fn open(
        config: OrchestratorConfig,
        runtime: Handle,
    ) -> Result<Self, OrchestratorError> {
        let adapter = Arc::new(ClaudeCodeAdapter::with_program(
            config.agent_program.clone(),
        ));
        Self::open_with_adapter(config, runtime, adapter).await
    }

    /// [`Orchestrator::open`] with a given adapter, so tests can swap the agent.
    async fn open_with_adapter(
        mut config: OrchestratorConfig,
        runtime: Handle,
        adapter: Arc<dyn AgentAdapter>,
    ) -> Result<Self, OrchestratorError> {
        if let Ok(absolute) = std::path::absolute(&config.data_dir) {
            config.data_dir = absolute;
        }
        let (data_dir, store_config) = (config.data_dir.clone(), config.store);
        let store = runtime
            .spawn_blocking(move || Store::open(&data_dir, store_config))
            .await
            .map_err(|error| OrchestratorError::Task(error.to_string()))??;
        let tx = store.sender();

        let guard = guard::Guard::new(tx.clone(), config.claude_config_dir.clone());
        let mut inner = Inner {
            config,
            runtime,
            git: Git::default(),
            adapter,
            store: Mutex::new(Some(store)),
            tx,
            registry: Mutex::new(Registry::default()),
            shutting_down: AtomicBool::new(false),
            recovery: RecoveryReport::default(),
            mcp: tokio::sync::Mutex::new(None),
            conductor_gate: tokio::sync::Mutex::new(()),
            guard,
            previews: Mutex::new(diff::PreviewCache::default()),
            first_commits: Mutex::new(first_commit::State::default()),
            #[cfg(test)]
            first_commit_config: Mutex::new(None),
        };
        // Configuration files of runs a crash left behind hold dead tokens (spec 3.1).
        let run_dir = inner.config.data_dir.join("run");
        if let Err(error) = crate::runner::sweep_mcp_configs(&run_dir).await {
            tracing::warn!(%error, "could not remove leftover MCP configuration files");
        }
        // Private temporary folders of workers a crash left behind. No worker runs yet, so none
        // is active.
        let temp = inner.temp_settings();
        match tokio::task::spawn_blocking(move || {
            sandbox::sweep(&temp, &std::collections::HashSet::new())
        })
        .await
        {
            Ok(report) if report != sandbox::SweepReport::default() => {
                tracing::info!(
                    workers = report.workers,
                    orchestrations = report.orchestrations,
                    "removed leftover temporary folders"
                );
            }
            Ok(_) => {}
            Err(error) => tracing::warn!(%error, "the temporary folder sweep failed"),
        }
        // If recovery fails, `inner` drops here and the store with it, releasing the lock.
        inner.recovery = recovery::recover(&inner).await?;
        let inner = Arc::new(inner);
        // A crash during the clean-up of an approved result leaves it unfinished (rule 35).
        inner.resume_cleanups().await;
        Ok(Self { inner })
    }

    /// What startup recovery did.
    #[cfg(test)]
    pub(crate) fn recovery(&self) -> &RecoveryReport {
        &self.inner.recovery
    }

    /// The agent CLIs the core can launch, with whether each can lead an orchestration.
    pub(crate) fn agents(&self) -> Vec<(&'static str, bool)> {
        vec![(PROVIDER, self.inner.adapter.supports_leader())]
    }

    /// The configured sandbox support (tests); `None` means the machine decides, through
    /// [`sandbox::SandboxSupport::detect`], which reads the file system.
    pub(crate) fn sandbox_override(&self) -> Option<sandbox::SandboxSupport> {
        self.inner.config.sandbox_support.clone()
    }

    /// The limits input is validated against.
    pub(crate) fn limits(&self) -> &Limits {
        &self.inner.config.limits
    }

    /// The directory worktrees, the database and the lock live in (absolute).
    pub(crate) fn data_dir(&self) -> &Path {
        &self.inner.config.data_dir
    }

    /// A receiver for every batch the store commits from now on.
    pub(crate) fn subscribe(
        &self,
    ) -> Result<broadcast::Receiver<Arc<CommittedBatch>>, OrchestratorError> {
        self.inner
            .store()
            .as_ref()
            .map(Store::subscribe)
            .ok_or(OrchestratorError::ShutDown)
    }

    /// Path of the database file, for readers that outlive a call (subscriptions).
    pub(crate) fn db_path(&self) -> Result<PathBuf, OrchestratorError> {
        Ok(self
            .inner
            .store()
            .as_ref()
            .ok_or(OrchestratorError::ShutDown)?
            .db_path()
            .to_path_buf())
    }

    /// Runs a read query on a fresh read-only connection, on the blocking pool.
    pub(crate) async fn read<T: Send + 'static>(
        &self,
        query: impl FnOnce(&Connection) -> rusqlite::Result<T> + Send + 'static,
    ) -> Result<T, OrchestratorError> {
        self.inner.read(query).await
    }

    /// A fresh read-only connection to the database.
    #[cfg(test)]
    pub(crate) fn reader(&self) -> Result<Connection, OrchestratorError> {
        Ok(self
            .inner
            .store()
            .as_ref()
            .ok_or(OrchestratorError::ShutDown)?
            .reader()?)
    }

    /// The configuration source a new orchestration starts with, per role (spec 6): the
    /// stored preference, Isolated for both when none (or an unreadable one) is stored.
    pub(crate) async fn agent_defaults(&self) -> Result<AgentDefaults, OrchestratorError> {
        self.inner.read(read::agent_defaults).await
    }

    /// Stores the defaults and returns them. The value is only a preference: orchestrations
    /// already created keep the sources they were created with (rule 18).
    pub(crate) async fn set_agent_defaults(
        &self,
        defaults: AgentDefaults,
    ) -> Result<AgentDefaults, OrchestratorError> {
        let inner = &self.inner;
        inner.ensure_running()?;
        let value = serde_json::to_string(&defaults)
            .map_err(|error| OrchestratorError::Task(error.to_string()))?;
        let (ack, answer) = oneshot::channel();
        inner
            .send(WriteMsg::SetPreference {
                key: AGENT_DEFAULTS_KEY.to_owned(),
                value,
                ack,
            })
            .await?;
        answer.await.map_err(|_| OrchestratorError::ShutDown)??;
        Ok(defaults)
    }

    /// [`preflight_repository`] with a timeout on git.
    pub(crate) async fn preflight_repository(
        &self,
        path: &Path,
    ) -> Result<RepoPreflight, OrchestratorError> {
        let limit = self.inner.config.timing.git_timeout;
        let env = PreflightEnv {
            home: self
                .inner
                .config
                .home_dir
                .clone()
                .or_else(std::env::home_dir),
            data_dir: self.inner.config.data_dir.clone(),
            claude_config_dir: self.inner.config.claude_config_dir.clone(),
        };
        let result = tokio::time::timeout(limit, preflight_repository(&self.inner.git, path, &env))
            .await
            .map_err(|_| OrchestratorError::GitTimeout(limit))?;
        match result {
            Err(OrchestratorError::RepoNotGit { path: found, .. }) => {
                let offer = self.first_commit_offer(path).await;
                Err(OrchestratorError::RepoNotGit { path: found, offer })
            }
            Err(OrchestratorError::RepoNoCommits { path: found, .. }) => {
                let offer = self.first_commit_offer(path).await;
                Err(OrchestratorError::RepoNoCommits { path: found, offer })
            }
            other => other,
        }
    }

    /// Makes the engine of the first commit use `config` (tests isolate git with it).
    #[cfg(test)]
    pub(crate) fn use_first_commit_config(&self, config: crate::first_commit::Config) {
        *self
            .inner
            .first_commit_config
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(config);
    }

    /// Creates an orchestration and starts running it (spec 4.5): validates, resolves the
    /// repository, records `HEAD` as the base commit, checks for uncommitted changes, writes
    /// the rows and starts the dispatcher.
    ///
    /// The goal and titles are stored trimmed, briefs exactly as written, the model trimmed,
    /// and the repository as its resolved top level.
    pub(crate) async fn create(
        &self,
        input: NewOrchestration,
    ) -> Result<CreatedOrchestration, OrchestratorError> {
        let inner = &self.inner;
        inner.ensure_running()?;
        let errors = validate::validate(&input, &inner.config.limits, inner.adapter.as_ref());
        if !errors.is_empty() {
            return Err(OrchestratorError::InvalidInput(errors));
        }
        inner.check_bypass(input.bypass_permissions)?;

        let preflight = self
            .preflight_repository(Path::new(input.repo_path.trim()))
            .await?;
        if preflight.dirty_count > 0 && !input.confirm_dirty {
            return Err(OrchestratorError::DirtyTreeUnconfirmed {
                dirty_count: preflight.dirty_count,
                dirty_paths: preflight.dirty_paths,
            });
        }

        let preflight_root = preflight.repo_root.clone();
        let id = OrchestrationId::new();
        let model = input.model.as_deref().map(|model| model.trim().to_owned());
        let titles: Vec<&str> = input.tasks.iter().map(|task| task.title.trim()).collect();
        let slugs = slug::unique_slugs(&titles);
        let created_at = unix_millis();

        let orchestration = OrchestrationInsert {
            id,
            short_id: id.short(),
            goal: input.goal.trim().to_owned(),
            repo_path: preflight.repo_root.to_string_lossy().into_owned(),
            base_commit: preflight.head_commit,
            base_ref: preflight.head_ref,
            dirty_at_start: preflight.dirty_count > 0,
            provider: PROVIDER.to_owned(),
            model: model.clone(),
            concurrency: input
                .concurrency
                .unwrap_or(inner.config.limits.concurrency.default),
            permission_mode: if input.bypass_permissions {
                PermissionMode::BypassPermissions
            } else {
                PermissionMode::AcceptEdits
            },
            allowed_commands: input.allowed_commands,
            allow_git_remotes: input.allow_git_remotes,
            workers_config: input.workers_config,
            leader_config: None,
            created_at,
            leader: None,
        };

        let mut tasks = Vec::with_capacity(input.tasks.len());
        let mut workers = Vec::with_capacity(input.tasks.len());
        for (position, ((task, title), slug)) in
            input.tasks.iter().zip(titles).zip(&slugs).enumerate()
        {
            let task_id = TaskId::new();
            tasks.push(TaskRow::manual(
                task_id,
                &orchestration,
                // Validation capped the count at `tasks_max`, far below u32::MAX.
                u32::try_from(position).unwrap_or(u32::MAX),
                title.to_owned(),
                slug.clone(),
                task.brief.clone(),
            ));
            workers.push(WorkerInsert {
                id: WorkerId::new(),
                orchestration_id: id,
                task_id: Some(task_id),
                role: WorkerRole::Worker,
                attempt: 1,
                base_commit: Some(orchestration.base_commit.clone()),
                provider: PROVIDER.to_owned(),
                model: model.clone(),
                branch: slug::branch_name(&id, slug),
                worktree_path: slug::worktree_path(&inner.config.data_dir, &id, slug)
                    .to_string_lossy()
                    .into_owned(),
                created_at,
            });
        }
        let worker_ids: Vec<WorkerId> = workers.iter().map(|worker| worker.id).collect();

        let claim = inner
            .first_commit_to_claim(&preflight_root, &orchestration.base_commit)
            .await;
        let (ack, answer) = oneshot::channel();
        let message = match claim {
            Some(claim) => WriteMsg::CreateOrchestrationClaiming {
                orchestration,
                tasks,
                workers,
                claim,
                ack,
            },
            None => WriteMsg::CreateOrchestration {
                orchestration,
                tasks,
                workers,
                ack,
            },
        };
        inner.send(message).await?;
        answer.await.map_err(|_| OrchestratorError::ShutDown)??;

        // Re-read before the dispatcher exists: every worker is still queued.
        let (orchestration, tasks, workers) = inner
            .read(move |conn| {
                Ok((
                    read::orchestration(conn, id)?,
                    read::tasks(conn, id)?,
                    read::workers_of(conn, id)?,
                ))
            })
            .await?;
        let orchestration = orchestration.ok_or_else(|| {
            OrchestratorError::Task("the orchestration vanished right after it was created".into())
        })?;

        self.start(&orchestration, &tasks, &workers, &worker_ids)
            .await?;
        Ok(CreatedOrchestration {
            orchestration,
            tasks,
            workers,
        })
    }

    /// Registers the orchestration and spawns its dispatcher and watcher.
    async fn start(
        &self,
        orchestration: &OrchestrationRow,
        tasks: &[TaskRow],
        workers: &[WorkerRow],
        worker_ids: &[WorkerId],
    ) -> Result<(), OrchestratorError> {
        let inner = &self.inner;
        let slots: Vec<Arc<WorkerSlot>> = worker_ids
            .iter()
            .map(|id| Arc::new(WorkerSlot::new(*id, orchestration.id)))
            .collect();
        let halt = CancellationToken::new();
        let done = CancellationToken::new();
        let repo_root = PathBuf::from(&orchestration.repo_path);

        let repo_lock = {
            let mut registry = inner.registry();
            // Checked under the registry lock: `begin_shutdown` flips the flag first and
            // then walks the registry, so either it sees this entry or we see the flag.
            if inner.is_shutting_down() {
                drop(registry);
                for slot in &slots {
                    inner
                        .settle_unstarted(slot.worker_id, StopReason::Shutdown)
                        .await;
                }
                return Err(OrchestratorError::ShutDown);
            }
            registry.insert_orchestration(
                orchestration.id,
                OrchestrationEntry {
                    repo_root: repo_root.clone(),
                    halt: halt.clone(),
                    done: done.clone(),
                    dispatcher: None,
                    watcher: None,
                    commands: None,
                    conductor: None,
                },
                &slots,
            )
        };

        let jobs = workers
            .iter()
            .zip(&slots)
            .filter_map(|(worker, slot)| {
                let task = tasks.iter().find(|task| Some(task.id) == worker.task_id)?;
                Some(dispatch::Job {
                    worker: worker.clone(),
                    brief: task.brief.clone(),
                    slot: Arc::clone(slot),
                })
            })
            .collect();
        let dispatcher = dispatch::Dispatcher {
            inner: Arc::clone(inner),
            orchestration: orchestration.clone(),
            jobs,
            halt: halt.clone(),
            repo_lock,
        };
        let span = tracing::info_span!("dispatcher", orchestration_id = %orchestration.id);
        let dispatcher = inner.runtime.spawn(dispatcher.run().instrument(span));
        let watcher = inner.runtime.spawn(dispatch::watch(
            Arc::clone(inner),
            orchestration.id,
            repo_root,
            halt,
            done,
        ));
        if let Some(entry) = inner.registry().entry_mut(orchestration.id) {
            entry.dispatcher = Some(dispatcher);
            entry.watcher = Some(watcher);
        }
        // else: the dispatcher already finished (an empty orchestration cannot exist, but a
        // shutdown or a store failure can end it before this point); its handle is detached.
        Ok(())
    }

    /// Cancels a worker (rule 17, spec 4.5).
    ///
    /// - Queued: it never starts. The cancel wins the claim on the worker, so the dispatcher
    ///   skips it, and `queued -> cancelled` is written right away.
    /// - Starting or running: its stop signal fires with [`StopReason::Cancel`] and the runner
    ///   does the rest; the returned row is the one before the process stopped.
    ///
    /// Errors: [`WorkerNotFound`](OrchestratorError::WorkerNotFound) for an unknown id,
    /// [`Conflict`](OrchestratorError::Conflict) for a worker that already ended.
    pub(crate) async fn cancel(&self, worker_id: WorkerId) -> Result<WorkerRow, OrchestratorError> {
        let inner = &self.inner;
        inner.ensure_running()?;
        // In a leader orchestration the conductor cancels, records who and tells the leader.
        if let Some(row) = inner.worker_row(worker_id).await?
            && row.task_id.is_some()
        {
            let orchestration_id = row.orchestration_id;
            let mode = inner
                .read(move |conn| read::orchestration(conn, orchestration_id))
                .await?
                .map(|o| o.mode);
            if mode == Some(crate::store::rows::OrchestrationMode::Leader) {
                self.user_command(
                    orchestration_id,
                    leader::UserCommand::CancelWorker { worker_id },
                )
                .await?;
                return inner
                    .worker_row(worker_id)
                    .await?
                    .ok_or(OrchestratorError::WorkerNotFound(worker_id));
            }
        }
        let slot = inner.registry().slot(worker_id);

        if let Some(slot) = &slot
            && slot.claim_settle()
        {
            slot.stop.stop(StopReason::Cancel);
            let now = unix_millis();
            let result = inner
                .write_transition(
                    worker_id,
                    WorkerState::Cancelled,
                    None,
                    None,
                    WorkerPatch {
                        ended_at: Some(now),
                        cancel_requested_at: Some(now),
                        ..WorkerPatch::default()
                    },
                )
                .await;
            inner.registry().remove_worker(worker_id);
            result?;
            return inner
                .worker_row(worker_id)
                .await?
                .ok_or(OrchestratorError::WorkerNotFound(worker_id));
        }

        let row = inner
            .worker_row(worker_id)
            .await?
            .ok_or(OrchestratorError::WorkerNotFound(worker_id))?;
        match slot {
            Some(slot) if slot.is_started() && row.state.is_active() => {
                slot.stop.stop(StopReason::Cancel);
                Ok(row)
            }
            _ => Err(OrchestratorError::Conflict {
                worker_id,
                state: row.state,
            }),
        }
    }

    /// Stops everything and releases the data directory (spec 4.5).
    ///
    /// Active workers are stopped with [`StopReason::Shutdown`] and end
    /// `interrupted(app_closed)`; queued workers that never started get the same state
    /// directly. The dispatchers are awaited, bounded by the kill grace plus the pipe draining
    /// (workers stop in parallel) plus a margin; whatever outlives the bound is aborted and
    /// its worker settled here. Then the store flushes, the writer is joined and the lock is
    /// released.
    pub(crate) async fn shutdown(self) {
        let inner = Arc::clone(&self.inner);
        // Taken before anything stops: a dispatcher that ends removes its slots.
        let slots = inner.registry().slots();
        let dispatchers = inner.begin_shutdown().unwrap_or_default();

        let timing = inner.config.timing;
        let bound = timing.kill_grace + timing.pipe_drain * 2 + SHUTDOWN_MARGIN;
        let deadline = tokio::time::Instant::now() + bound;
        for mut dispatcher in dispatchers {
            match tokio::time::timeout_at(deadline, &mut dispatcher).await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => tracing::error!(%error, "a dispatcher failed during shutdown"),
                Err(_) => {
                    tracing::warn!("a dispatcher did not stop in time; aborting it");
                    dispatcher.abort();
                }
            }
        }

        // Safety net for a dispatcher that was aborted or died: whatever is still active in
        // the database is settled here.
        let ids: Vec<WorkerId> = slots.iter().map(|slot| slot.worker_id).collect();
        let rows = inner
            .read(move |conn| {
                ids.iter()
                    .map(|id| read::worker(conn, *id))
                    .collect::<rusqlite::Result<Vec<_>>>()
            })
            .await
            .unwrap_or_default();
        for (slot, row) in slots.iter().zip(rows) {
            if !row.is_some_and(|row| row.state.is_active()) {
                continue;
            }
            if slot.claim_settle() {
                inner
                    .settle_unstarted(slot.worker_id, StopReason::Shutdown)
                    .await;
            } else {
                // Started, but its task is gone.
                inner.settle_unstarted_after_start(slot.worker_id).await;
            }
        }
        {
            let mut registry = inner.registry();
            for slot in &slots {
                registry.remove_worker(slot.worker_id);
            }
        }

        // The agents are stopped: the MCP server goes last (spec 4).
        let mcp = inner.mcp.lock().await.take();
        if let Some(mcp) = mcp {
            mcp.shutdown().await;
        }

        let store = inner.store().take();
        if let Some(store) = store
            && let Err(error) = inner.runtime.spawn_blocking(move || store.shutdown()).await
        {
            tracing::error!(%error, "closing the store failed");
        }
    }
}

impl Drop for Orchestrator {
    /// Best effort without blocking: stops the work and lets the dispatchers settle their
    /// workers in the background. The store closes (flushing, joining the writer, releasing
    /// the lock) when the last of them lets go. Prefer [`Orchestrator::shutdown`], which waits.
    fn drop(&mut self) {
        // The handles are detached on purpose: the tasks finish on their own.
        drop(self.inner.begin_shutdown());
    }
}
