//! The core API (spec 5): the only way a client reaches the core.
//!
//! [`Briareu`] is the handle. Clients either call [`Briareu::dispatch`] with an
//! [`ApiRequest`] (what a transport does) or the typed method of the same name (what in-process
//! callers do), and follow changes with [`Briareu::subscribe`]. Every type that crosses this
//! boundary is plain, `serde` serializable and exported to TypeScript, so a remote transport
//! can carry the same messages unchanged. Repository paths, the data directory and worktree
//! paths are values of the host that runs the core.
//!
//! The usual client flow: load a snapshot ([`Briareu::list_orchestrations`] or
//! [`Briareu::get_orchestration`]), then subscribe from its `cursor`.

mod diff;
mod dispatch;
mod error;
mod first_commit;
mod subscription;
mod types;
mod views;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use tokio::runtime::Handle;
use tokio_util::sync::CancellationToken;

pub use self::diff::{
    ApplyDiffView, ApplyFileDiff, ApplyFileView, ChangeDiff, ChangeSource, ConflictResolution,
    DiffReadFrom, GetApplyDiffParams, GetChangeDiffParams, MarkersConfirmation, MarkersView,
};
pub use self::dispatch::{ApiRequest, ApiResponse};
pub use self::error::{ApiError, ApiErrorCode, ApiErrorDetails};
pub use self::first_commit::{
    CancelFirstCommitPreviewParams, CancelledPreview, EntryKind, FirstCommitAction,
    FirstCommitBlocker, FirstCommitBrief, FirstCommitEntries, FirstCommitEntry, FirstCommitFailure,
    FirstCommitOffer, FirstCommitOutcome, FirstCommitPreview, FirstCommitStage, FlagKind,
    FlaggedEntry, GetFirstCommitEntriesParams, IdentityDefaults, MakeFirstCommitParams,
    PreviewFirstCommitParams, ProtectedFolder,
};
pub use self::subscription::Subscription;
pub use self::types::*;
use crate::adapter::AgentAdapter;
pub use crate::adapter::ConfigSource;
use crate::adapter::claude_code::ClaudeCodeAdapter;
pub use crate::diff::{
    CodeChange, CodeDiff, CodeDiffBody, CodeHunk, CodeLine, CodeLineKind, CodeVersion,
    CodeVersionKind, DiffUnavailableReason, FolderRef, LineEnding, ModeChange, TooLargeReason,
};
use crate::git::Git;
pub use crate::id::{
    ApplyId, CheckId, InboxId, NoticeId, OrchestrationId, QuestionId, SummaryId, TaskId, WorkerId,
};
pub use crate::log::{
    AppliedFile, AppliedSubtask, ApplyChange, BranchFile, ChangedFile, ChangedFileStatus,
    EntryBody, FileOutcome, GitReach, HeadChange, LastStep, OrchestratorRecord, PlannedFile,
    RefChange, RefChangeKind, RollbackReason, RollbackReport, RunnerRecord, SubagentRefusal,
    UndoLeft, UndoLeftReason, UndoReport, WorkerHint,
};
use crate::orchestrator::apply::ApplyResult;
use crate::orchestrator::first_commit::MakeFirstCommit;
pub use crate::orchestrator::{
    CleanupError, CleanupReport, ConcurrencyLimits, DiffChange, DiffSubtask, FieldError, Limits,
    NewOrchestration, NewTask, PlanDiff, PlanField, PlanInput, PlanSubtaskInput, SummaryBody,
    SummarySubtask, SummaryVerdict,
};
use crate::orchestrator::{
    NewLeaderOrchestration as CoreNewLeaderOrchestration, Orchestrator, OrchestratorConfig,
    OrchestratorError,
};
pub use crate::state::{
    CancelledBy, InterruptReason, StateReason, WorkerFailureReason, WorkerRole, WorkerState,
};
pub use crate::store::OpenError;
use crate::store::StoreConfig;
use crate::store::read;
use crate::store::rows::FirstCommitRow;
pub use crate::store::rows::{
    ApplyMode, ApplySource, ApplyState, CheckState, NoticeKind, OrchestrationMode, Party,
    PermissionMode as OrchestrationPermissionMode, PlanStatus, QuestionState, SummaryState,
    WorkerFailure,
};

/// Most entries or lines one page returns.
const PAGE_LIMIT_MAX: u32 = 1000;

/// How the core is set up. Start from [`CoreConfig::new`] and change what you need.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct CoreConfig {
    /// The directory of the database, the lock and the worktrees. Created if missing.
    pub data_dir: PathBuf,
    /// The agent CLI to launch (`claude`); tests pass the fake agent.
    pub claude_program: String,
    /// From the polite stop signal to the forced kill of a worker (rule 17).
    pub kill_grace: Duration,
    /// How long a worker's pipes get to close after it exited.
    pub pipe_drain: Duration,
    /// A worker output line longer than this is stored cut and flagged.
    pub max_line_bytes: usize,
    /// Upper bound of one git call.
    pub git_timeout: Duration,
    /// How long the writer collects changes into one commit and one stream batch.
    pub batch_window: Duration,
    /// Capacity of the batch broadcast; a subscription that falls further behind catches up.
    pub broadcast_capacity: usize,
    /// How often the repository watcher looks while an orchestration has active workers.
    pub watcher_interval: Duration,
    /// Where workers' private temporary folders go (`TMPDIR`). Must be absolute; the default is
    /// `<home>/.config/briareu/tmp`. The core never reads the environment: the CLI and the
    /// desktop app read `BRIAREU_TMP_ROOT` and set this.
    pub temp_root: PathBuf,
    /// The user's Claude Code folder, whose `agents/` holds the user's subagents: the CLI and the
    /// desktop app set it from `CLAUDE_CONFIG_DIR`, else `<home>/.claude`; the core never reads
    /// the environment. `None` reads no user agents, so the guard refuses them as unknown.
    pub claude_config_dir: Option<PathBuf>,
}

impl CoreConfig {
    /// The defaults of the spec for `data_dir`.
    pub fn new(data_dir: impl Into<PathBuf>) -> Self {
        let orchestrator = OrchestratorConfig::new(data_dir);
        Self {
            data_dir: orchestrator.data_dir,
            claude_program: orchestrator.agent_program,
            kill_grace: orchestrator.timing.kill_grace,
            pipe_drain: orchestrator.timing.pipe_drain,
            max_line_bytes: orchestrator.timing.max_line_bytes,
            git_timeout: orchestrator.timing.git_timeout,
            batch_window: orchestrator.store.batch_window,
            broadcast_capacity: orchestrator.store.broadcast_capacity,
            watcher_interval: orchestrator.watcher_interval,
            temp_root: orchestrator.temp_root,
            claude_config_dir: orchestrator.claude_config_dir,
        }
    }

    fn orchestrator_config(&self) -> OrchestratorConfig {
        let mut config = OrchestratorConfig::new(self.data_dir.clone());
        config.agent_program.clone_from(&self.claude_program);
        config.timing.kill_grace = self.kill_grace;
        config.timing.pipe_drain = self.pipe_drain;
        config.timing.max_line_bytes = self.max_line_bytes;
        config.timing.git_timeout = self.git_timeout;
        config.store = StoreConfig {
            batch_window: self.batch_window,
            broadcast_capacity: self.broadcast_capacity.max(1),
            ..StoreConfig::default()
        };
        config.watcher_interval = self.watcher_interval;
        config.temp_root.clone_from(&self.temp_root);
        config.claude_config_dir.clone_from(&self.claude_config_dir);
        config
    }
}

/// The handle to a running core. It owns the data directory until [`Briareu::shutdown`].
#[derive(Debug)]
pub struct Briareu {
    orchestrator: Orchestrator,
    runtime: Handle,
    agent_program: String,
    git: Git,
    next_subscription: AtomicU64,
    /// Fires when shutdown begins, ending every subscription.
    closing: CancellationToken,
}

impl Briareu {
    /// Opens the data directory (taking its lock), recovers what a crash left behind and
    /// starts the core. Workers and subscriptions run on `runtime`; the core creates none.
    pub async fn open(config: CoreConfig, runtime: Handle) -> Result<Self, OpenError> {
        let agent_program = config.claude_program.clone();
        let orchestrator = Orchestrator::open(config.orchestrator_config(), runtime.clone())
            .await
            .map_err(|error| match error {
                OrchestratorError::Open(open) => open,
                other => OpenError::Io {
                    context: "starting the core",
                    source: std::io::Error::other(other.to_string()),
                },
            })?;
        Ok(Self {
            orchestrator,
            runtime,
            agent_program,
            git: Git::default(),
            next_subscription: AtomicU64::new(1),
            closing: CancellationToken::new(),
        })
    }

    /// Stops every worker (they end `interrupted`), ends the subscriptions, flushes the log
    /// and releases the data directory.
    pub async fn shutdown(self) {
        self.closing.cancel();
        self.orchestrator.shutdown().await;
    }

    /// Version, host and tool information.
    pub async fn app_info(&self) -> Result<AppInfo, ApiError> {
        let data_dir = self.orchestrator.data_dir().to_path_buf();
        let worktrees_dir = data_dir.join("worktrees");
        let program = self.agent_program.clone();
        let claude_found = self
            .runtime
            .spawn_blocking(move || program_exists(&program))
            .await
            .map_err(ApiError::internal)?;
        let git_version = self.git.version().await.ok();
        let sandbox = match self.orchestrator.sandbox_override() {
            Some(support) => support,
            None => self
                .runtime
                .spawn_blocking(crate::orchestrator::sandbox::SandboxSupport::detect)
                .await
                .map_err(ApiError::internal)?,
        };
        let claude_version = self
            .orchestrator
            .read(views::claude_version)
            .await
            .map_err(error::from_orchestrator)?;
        let last_leader = self
            .orchestrator
            .read(read::newest_leader)
            .await
            .map_err(error::from_orchestrator)?
            .map(|(provider, model)| LeaderChoice { provider, model });
        let agent_defaults = self
            .orchestrator
            .agent_defaults()
            .await
            .map_err(error::from_orchestrator)?
            .into();
        // The one adapter the core runs (see `Orchestrator::open`) answers for every provider.
        let adapter = ClaudeCodeAdapter::with_program(self.agent_program.clone());
        let user_config = self
            .orchestrator
            .agents()
            .into_iter()
            .map(|(provider, _)| UserConfigSupport {
                provider: provider.to_owned(),
                supported: adapter.supports_user_config(),
            })
            .collect();
        let leaders = self
            .orchestrator
            .agents()
            .into_iter()
            .map(|(provider, supports_tools)| LeaderOption {
                provider: provider.to_owned(),
                label: leader_label(provider),
                installed: claude_found,
                supports_tools,
            })
            .collect();
        Ok(AppInfo {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            host: HostInfo {
                os: std::env::consts::OS.to_owned(),
                hostname: hostname(),
                data_dir: data_dir.to_string_lossy().into_owned(),
                worktrees_dir: worktrees_dir.to_string_lossy().into_owned(),
            },
            limits: *self.orchestrator.limits(),
            tools: ToolStatus {
                git_version,
                claude_found,
                claude_version,
                sandbox: sandbox.into(),
            },
            leaders,
            last_leader,
            agent_defaults,
            user_config,
        })
    }

    /// Stores the configuration sources new orchestrations start with and returns them. Only a
    /// preference: orchestrations already created keep theirs (rule 18). Writes no stream
    /// message.
    ///
    /// Errors: `internal`.
    pub async fn set_agent_defaults(
        &self,
        defaults: AgentDefaults,
    ) -> Result<AgentDefaults, ApiError> {
        self.orchestrator
            .set_agent_defaults(defaults.into())
            .await
            .map(Into::into)
            .map_err(error::from_orchestrator)
    }

    /// Checks a repository the way [`Briareu::create_orchestration`] will (rules 2 and 4).
    pub async fn preflight_repository(&self, path: &str) -> Result<RepoPreflight, ApiError> {
        if path.trim().is_empty() {
            return Err(ApiError::invalid_field("path", "must not be empty"));
        }
        let preflight = self
            .orchestrator
            .preflight_repository(Path::new(path.trim()))
            .await
            .map_err(error::from_orchestrator)?;
        Ok(RepoPreflight {
            repo_root: preflight.repo_root.to_string_lossy().into_owned(),
            head_commit: preflight.head_commit,
            head_ref: preflight.head_ref,
            dirty_count: preflight.dirty_count,
            dirty_paths: preflight.dirty_paths,
            user_config: preflight.user_config.into(),
        })
    }

    /// Validates, records and starts an orchestration. The workers are `queued` in the answer.
    pub async fn create_orchestration(
        &self,
        input: NewOrchestration,
    ) -> Result<OrchestrationDetail, ApiError> {
        let created = self
            .orchestrator
            .create(input)
            .await
            .map_err(error::from_orchestrator)?;
        let first_commit = self.first_commit_of(created.orchestration.id).await?;
        // The rows were read right after the creation was acknowledged and before the first
        // worker could start, so every worker is `queued`. The cursor is the newest entry
        // among them (reading the end of the log could include later ones).
        let cursor = created
            .workers
            .iter()
            .map(|worker| worker.last_event_id)
            .fold(created.orchestration.last_event_id, u64::max);
        self.runtime
            .spawn_blocking(move || {
                views::detail_from_rows(
                    cursor,
                    &created.orchestration,
                    &created.tasks,
                    &created.workers,
                    first_commit,
                )
            })
            .await
            .map_err(ApiError::internal)
    }

    /// Every orchestration, newest first, with the cursor they were read at.
    pub async fn list_orchestrations(&self) -> Result<OrchestrationList, ApiError> {
        self.orchestrator
            .read(views::list)
            .await
            .map_err(error::from_orchestrator)
    }

    /// One orchestration with its tasks and workers, with the cursor it was read at.
    pub async fn get_orchestration(
        &self,
        id: OrchestrationId,
    ) -> Result<OrchestrationDetail, ApiError> {
        self.orchestrator
            .read(move |conn| views::detail(conn, id))
            .await
            .map_err(error::from_orchestrator)?
            .ok_or_else(|| ApiError::not_found(format!("orchestration {id} not found")))
    }

    /// A page of a worker's log (`limit` 1 to 1000); long strings are cut and flagged.
    pub async fn get_worker_log(
        &self,
        worker_id: WorkerId,
        after_seq: u64,
        limit: u32,
    ) -> Result<LogPage, ApiError> {
        check_limit(limit)?;
        let found = self
            .orchestrator
            .read(move |conn| {
                if read::worker(conn, worker_id)?.is_none() {
                    return Ok(None);
                }
                read::worker_log_page(conn, worker_id, after_seq, limit + 1).map(Some)
            })
            .await
            .map_err(error::from_orchestrator)?;
        let mut entries = found.ok_or_else(|| worker_not_found(worker_id))?;
        let more = entries.len() > limit as usize;
        entries.truncate(limit as usize);
        let last_seq = entries.last().map_or(after_seq, |entry| entry.seq);
        Ok(LogPage {
            entries: entries
                .into_iter()
                .map(|entry| views::entry_view(entry, false))
                .collect(),
            last_seq,
            more,
        })
    }

    /// One log entry in full, never cut.
    pub async fn get_log_entry(
        &self,
        worker_id: WorkerId,
        seq: u64,
    ) -> Result<LogEntryView, ApiError> {
        let (worker, entry) = self
            .orchestrator
            .read(move |conn| {
                Ok((
                    read::worker(conn, worker_id)?.is_some(),
                    read::worker_entry(conn, worker_id, seq)?,
                ))
            })
            .await
            .map_err(error::from_orchestrator)?;
        if !worker {
            return Err(worker_not_found(worker_id));
        }
        entry
            .map(|entry| views::entry_view(entry, true))
            .ok_or_else(|| ApiError::not_found(format!("worker {worker_id} has no entry {seq}")))
    }

    /// A page of a worker's raw stdout lines (`limit` 1 to 1000); long text is cut.
    pub async fn get_raw_lines(
        &self,
        worker_id: WorkerId,
        after_line_seq: u64,
        limit: u32,
    ) -> Result<RawLinePage, ApiError> {
        check_limit(limit)?;
        let found = self
            .orchestrator
            .read(move |conn| {
                if read::worker(conn, worker_id)?.is_none() {
                    return Ok(None);
                }
                read::raw_lines_page(conn, worker_id, after_line_seq, limit + 1).map(Some)
            })
            .await
            .map_err(error::from_orchestrator)?;
        let mut lines = found.ok_or_else(|| worker_not_found(worker_id))?;
        let more = lines.len() > limit as usize;
        lines.truncate(limit as usize);
        Ok(RawLinePage {
            lines: lines
                .into_iter()
                .map(|line| views::raw_line_view(line, false))
                .collect(),
            more,
        })
    }

    /// One raw line in full, never cut.
    pub async fn get_raw_line(
        &self,
        worker_id: WorkerId,
        line_seq: u64,
    ) -> Result<RawLineView, ApiError> {
        let (worker, line) = self
            .orchestrator
            .read(move |conn| {
                Ok((
                    read::worker(conn, worker_id)?.is_some(),
                    read::raw_line(conn, worker_id, line_seq)?,
                ))
            })
            .await
            .map_err(error::from_orchestrator)?;
        if !worker {
            return Err(worker_not_found(worker_id));
        }
        line.map(|line| views::raw_line_view(line, true))
            .ok_or_else(|| {
                ApiError::not_found(format!("worker {worker_id} has no raw line {line_seq}"))
            })
    }

    /// One worker's view (a leader's included): `not_found` for an unknown id.
    pub async fn get_worker(&self, worker_id: WorkerId) -> Result<WorkerView, ApiError> {
        let found = self
            .orchestrator
            .read(move |conn| {
                let Some(row) = read::worker(conn, worker_id)? else {
                    return Ok(None);
                };
                Ok(views::Reader::default()
                    .worker_views(conn, std::slice::from_ref(&row))?
                    .pop())
            })
            .await
            .map_err(error::from_orchestrator)?;
        found.ok_or_else(|| worker_not_found(worker_id))
    }

    /// Cancels a worker (rule 17). A queued worker never starts. `conflict` for a worker that
    /// already ended, `not_found` for an unknown one.
    pub async fn cancel_worker(&self, worker_id: WorkerId) -> Result<WorkerView, ApiError> {
        let row = self
            .orchestrator
            .cancel(worker_id)
            .await
            .map_err(error::from_orchestrator)?;
        self.orchestrator
            .read(move |conn| {
                Ok(views::Reader::default()
                    .worker_views(conn, std::slice::from_ref(&row))?
                    .remove(0))
            })
            .await
            .map_err(error::from_orchestrator)
    }

    // ---- leader orchestrations (phase 2a, spec 7) ---------------------------------------------

    /// Validates, records and starts an orchestration with a leader. The leader is `starting`
    /// in the answer; it has no subtasks until a plan is approved.
    ///
    /// Errors: `invalid_input`, the repository errors, `dirty_tree_unconfirmed`,
    /// `leader_unavailable` (the provider cannot lead or is not installed).
    pub async fn create_leader_orchestration(
        &self,
        input: NewLeaderOrchestration,
    ) -> Result<OrchestrationDetail, ApiError> {
        let limits = self.orchestrator.limits();
        let provider = input.leader.provider.trim().to_owned();
        if provider.is_empty() {
            return Err(ApiError::invalid_field(
                "leader.provider",
                "must not be empty",
            ));
        }
        let leader_model = match input.leader.model.as_deref() {
            Some(model) => Some(check_text("leader.model", model, limits.model_max)?),
            None => None,
        };
        let created = self
            .orchestrator
            .create_leader_orchestration(CoreNewLeaderOrchestration {
                goal: input.goal,
                repo_path: input.repo_path,
                leader_provider: Some(provider),
                leader_model,
                model: input.model,
                concurrency: input.concurrency,
                allowed_commands: input.allowed_commands,
                bypass_permissions: input.bypass_permissions,
                confirm_dirty: input.confirm_dirty,
                allow_git_remotes: input.allow_git_remotes,
                leader_config: input.leader_config,
                workers_config: input.workers_config,
            })
            .await
            .map_err(error::from_orchestrator)?;
        let first_commit = self.first_commit_of(created.orchestration.id).await?;
        // Read right after the creation was acknowledged, before the leader could start.
        let cursor = created
            .orchestration
            .last_event_id
            .max(created.leader.last_event_id);
        self.runtime
            .spawn_blocking(move || {
                views::detail_from_rows(
                    cursor,
                    &created.orchestration,
                    &[],
                    &[created.leader],
                    first_commit,
                )
            })
            .await
            .map_err(ApiError::internal)
    }

    /// A plan version with its briefs in full. `not_found` for an unknown orchestration or
    /// version.
    pub async fn get_plan_version(
        &self,
        orchestration_id: OrchestrationId,
        version: u32,
    ) -> Result<PlanVersionView, ApiError> {
        self.orchestrator
            .read(move |conn| views::plan_version(conn, orchestration_id, version))
            .await
            .map_err(error::from_orchestrator)?
            .ok_or_else(|| {
                ApiError::not_found(format!(
                    "orchestration {orchestration_id} has no plan version {version}"
                ))
            })
    }

    /// Approves a pending plan version (rules 11, 12), with the user's own plan when `edited`
    /// is given: the edit becomes a new version approved in the same step.
    ///
    /// Errors: `not_found`, `conflict` (the version is not pending), `invalid_input` (the
    /// edited plan breaks the plan rules; one field error per problem).
    pub async fn approve_plan(
        &self,
        orchestration_id: OrchestrationId,
        version: u32,
        edited: Option<PlanInput>,
    ) -> Result<OrchestrationDetail, ApiError> {
        self.orchestrator
            .approve_plan(orchestration_id, version, edited)
            .await
            .map_err(error::from_orchestrator)?;
        self.get_orchestration(orchestration_id).await
    }

    /// Rejects a pending plan version with feedback for the leader (rule 12).
    ///
    /// Errors: `not_found`, `conflict`, `invalid_input` (empty or too long feedback).
    pub async fn reject_plan(
        &self,
        orchestration_id: OrchestrationId,
        version: u32,
        feedback: String,
    ) -> Result<OrchestrationDetail, ApiError> {
        let feedback = check_text(
            "feedback",
            &feedback,
            self.orchestrator.limits().feedback_max,
        )?;
        self.orchestrator
            .reject_plan(orchestration_id, version, feedback)
            .await
            .map_err(error::from_orchestrator)?;
        self.get_orchestration(orchestration_id).await
    }

    /// Answers a question addressed to the user (rule 28).
    ///
    /// Errors: `not_found`, `conflict` (closed, answered, or addressed to the leader),
    /// `invalid_input`.
    pub async fn answer_question(
        &self,
        question_id: QuestionId,
        answer: String,
    ) -> Result<QuestionView, ApiError> {
        let answer = check_text("answer", &answer, self.orchestrator.limits().answer_max)?;
        let question = self
            .orchestrator
            .read(move |conn| read::question(conn, question_id))
            .await
            .map_err(error::from_orchestrator)?
            .ok_or_else(|| ApiError::not_found(format!("question {question_id} not found")))?;
        self.orchestrator
            .answer_question(question.orchestration_id, question.reference, answer)
            .await
            .map_err(error::from_orchestrator)?;
        self.orchestrator
            .read(move |conn| views::question(conn, question_id))
            .await
            .map_err(error::from_orchestrator)?
            .ok_or_else(|| ApiError::not_found(format!("question {question_id} not found")))
    }

    /// Sends the leader a free-text message (rule 28a). It waits while the leader is stopped.
    ///
    /// Errors: `not_found`, `conflict` (completed, cancelled, or a manual orchestration),
    /// `invalid_input`.
    pub async fn send_leader_message(
        &self,
        orchestration_id: OrchestrationId,
        text: String,
    ) -> Result<LeaderMessageView, ApiError> {
        let text = check_text("text", &text, self.orchestrator.limits().message_max)?;
        let id = self
            .orchestrator
            .send_leader_message(orchestration_id, text)
            .await
            .map_err(error::from_orchestrator)?;
        self.orchestrator
            .read(move |conn| views::leader_message(conn, id))
            .await
            .map_err(error::from_orchestrator)?
            .ok_or_else(|| ApiError::internal(format!("message {id} was not stored")))
    }

    /// Approves the leader's summary (rules 33, 35): the orchestration is completed and its
    /// worktrees and worker branches are cleaned up in the background; the orchestration
    /// branch stays.
    ///
    /// Errors: `not_found`, `conflict` (not waiting for a review, or the summary is stale).
    pub async fn approve_result(
        &self,
        orchestration_id: OrchestrationId,
        summary_id: SummaryId,
    ) -> Result<OrchestrationDetail, ApiError> {
        self.orchestrator
            .approve_result(orchestration_id, summary_id)
            .await
            .map_err(error::from_orchestrator)?;
        self.get_orchestration(orchestration_id).await
    }

    /// Asks the leader for changes after its summary (rules 33, 34).
    ///
    /// Errors: `not_found`, `conflict`, `invalid_input` (empty or too long feedback).
    pub async fn request_changes(
        &self,
        orchestration_id: OrchestrationId,
        summary_id: SummaryId,
        feedback: String,
    ) -> Result<OrchestrationDetail, ApiError> {
        let feedback = check_text(
            "feedback",
            &feedback,
            self.orchestrator.limits().feedback_max,
        )?;
        self.orchestrator
            .request_changes(orchestration_id, summary_id, feedback)
            .await
            .map_err(error::from_orchestrator)?;
        self.get_orchestration(orchestration_id).await
    }

    /// Starts a failed or interrupted leader again with its session (rules 37, 38).
    ///
    /// Errors: `not_found`, `conflict` (the leader is not stopped, or the orchestration is
    /// over), `repo_not_found`, `orchestration_branch_missing`, `orchestration_branch_changed`.
    pub async fn restart_leader(
        &self,
        orchestration_id: OrchestrationId,
    ) -> Result<OrchestrationDetail, ApiError> {
        self.orchestrator
            .restart_leader(orchestration_id)
            .await
            .map_err(error::from_orchestrator)?;
        self.get_orchestration(orchestration_id).await
    }

    /// Cancels a leader orchestration (rule 36): the leader and every worker stop; branches and
    /// worktrees stay.
    ///
    /// Errors: `not_found`, `conflict` (already completed or cancelled, or a manual
    /// orchestration).
    pub async fn cancel_orchestration(
        &self,
        orchestration_id: OrchestrationId,
    ) -> Result<OrchestrationDetail, ApiError> {
        self.orchestrator
            .cancel_orchestration(orchestration_id)
            .await
            .map_err(error::from_orchestrator)?;
        self.get_orchestration(orchestration_id).await
    }

    // ---- apply to the user's folder ------------------------------------------------------------

    /// What an apply would do now (rule 6): the files it writes, the conflicts and the `token`
    /// that confirms it. In a manual orchestration `worker_id` names the result to apply; in a
    /// leader orchestration it is refused and the pending accepted subtasks are the work. Writes
    /// nothing.
    ///
    /// Errors: `not_found`, `invalid_input` (`worker_id` missing or not allowed),
    /// `apply_blocked` (nothing to apply, the repository is gone or in the middle of an
    /// operation, ...), `git_timeout`.
    pub async fn preview_apply(
        &self,
        orchestration_id: OrchestrationId,
        worker_id: Option<WorkerId>,
    ) -> Result<ApplyPreview, ApiError> {
        self.orchestrator
            .preview_apply(orchestration_id, worker_id)
            .await
            .map(ApplyPreview::from)
            .map_err(error::from_orchestrator)
    }

    /// Puts the pending work into the user's folder as uncommitted changes (rules 3 to 10).
    /// `token` is the one the preview gave: when the folder or the work changed since, nothing
    /// is written and the outcome is `changed` with the new preview. With conflicts and no
    /// `conflict_markers` nothing is written either (`conflicts`); with the counts of this
    /// preview's two groups the conflicting files get markers (rules 52 to 56).
    ///
    /// Errors: as `preview_apply`, plus `apply_failed` (the write failed and was rolled back)
    /// and `invalid_input` (the confirmation's counts do not match the preview).
    pub async fn apply(
        &self,
        orchestration_id: OrchestrationId,
        worker_id: Option<WorkerId>,
        token: String,
        conflict_markers: Option<MarkersConfirmation>,
    ) -> Result<ApplyOutcome, ApiError> {
        let result = self
            .orchestrator
            .apply_with_confirmation(
                orchestration_id,
                worker_id,
                &token,
                conflict_markers.map(Into::into),
            )
            .await
            .map_err(error::from_orchestrator)?;
        match result {
            ApplyResult::Applied(row) => Ok(ApplyOutcome::Applied {
                apply: self.apply_view(row.id).await?,
            }),
            ApplyResult::RolledBack(row) => {
                let apply = self.apply_view(row.id).await?;
                let message = apply.rollback.as_ref().map_or_else(
                    || "the apply failed and was rolled back".to_owned(),
                    |report| format!("the apply was rolled back: {}", report.message),
                );
                Err(ApiError {
                    details: Some(ApiErrorDetails::ApplyFailed {
                        apply: Box::new(apply),
                    }),
                    ..ApiError::new(ApiErrorCode::ApplyFailed, message)
                })
            }
            ApplyResult::Changed(preview) => Ok(ApplyOutcome::Changed {
                preview: (*preview).into(),
            }),
            ApplyResult::Conflicts(preview) => Ok(ApplyOutcome::Conflicts {
                preview: (*preview).into(),
            }),
        }
    }

    /// One file of the apply preview with `token`, as it was when the preview was computed
    /// (rules 25, 26, 41): what the apply writes, or the two changes of a conflict and what the
    /// markers mode would write. Writes nothing and does not lock the repository.
    ///
    /// Errors: `preview_expired` (no cached preview has this token), `not_found` (the path is
    /// not in the preview).
    pub async fn get_apply_diff(
        &self,
        orchestration_id: OrchestrationId,
        worker_id: Option<WorkerId>,
        token: String,
        path: String,
        whole_file: Option<ApplyDiffView>,
    ) -> Result<ApplyFileDiff, ApiError> {
        self.orchestrator
            .get_apply_diff(
                orchestration_id,
                worker_id,
                &token,
                &path,
                whole_file.map(Into::into),
            )
            .await
            .map(ApplyFileDiff::from)
            .map_err(error::from_diff)
    }

    /// One file of a worker's result or of the orchestration branch, read when asked from the
    /// worker's worktree or the commit recorded for its result (rules 28 to 30, 42 to 45).
    /// Writes nothing.
    ///
    /// Errors: `not_found` (the orchestration, worker, summary or path), `conflict` (the worker
    /// has not ended), `git_timeout`.
    pub async fn get_change_diff(
        &self,
        orchestration_id: OrchestrationId,
        source: ChangeSource,
        path: String,
        whole_file: bool,
    ) -> Result<ChangeDiff, ApiError> {
        self.orchestrator
            .get_change_diff(orchestration_id, source.into(), &path, whole_file)
            .await
            .map(ChangeDiff::from)
            .map_err(error::from_diff)
    }

    /// Undoes the latest apply (rules 12 to 14): every path that still holds what the apply
    /// wrote goes back, the others are left and listed in `undo`.
    ///
    /// Errors: `not_found`, `apply_blocked` (`not_last_apply`, `already_undone`,
    /// `apply_in_progress`, the repository is gone).
    pub async fn undo_apply(
        &self,
        orchestration_id: OrchestrationId,
        apply_id: ApplyId,
    ) -> Result<ApplyView, ApiError> {
        let row = self
            .orchestrator
            .undo_apply(orchestration_id, apply_id)
            .await
            .map_err(error::from_orchestrator)?;
        self.apply_view(row.id).await
    }

    /// Dismisses a notice: it leaves Needs you and stays on record. Dismissing a dismissed
    /// notice changes nothing.
    ///
    /// Errors: `not_found` (no such notice in this orchestration).
    pub async fn dismiss_notice(
        &self,
        orchestration_id: OrchestrationId,
        notice_id: NoticeId,
    ) -> Result<NoticeView, ApiError> {
        self.orchestrator
            .dismiss_notice(orchestration_id, notice_id)
            .await
            .map(|row| views::notice_view(&row))
            .map_err(error::from_orchestrator)
    }

    /// The first commit an orchestration shows, as the creation claimed it (rule 76).
    async fn first_commit_of(
        &self,
        id: OrchestrationId,
    ) -> Result<Option<FirstCommitRow>, ApiError> {
        self.orchestrator
            .read(move |conn| read::first_commit_of(conn, id))
            .await
            .map_err(error::from_orchestrator)
    }

    // ---- first commit (spec 17.8) -------------------------------------------------------------

    /// What the first commit of `folder` would hold: the files, what is flagged, the identity git
    /// would use and the `token` that confirms it. Writes nothing in the folder or its `.git`. A
    /// new preview of a folder cancels the one running.
    ///
    /// Errors: `repo_not_found`, `first_commit_blocked` (the repository has commits, the folder
    /// is inside another repository, is protected or is bare), `first_commit_failed` (stage
    /// `read`), `cancelled`, `git_unavailable`, `git_timeout`.
    pub async fn preview_first_commit(&self, folder: &str) -> Result<FirstCommitPreview, ApiError> {
        let folder = check_folder(folder)?;
        self.orchestrator
            .preview_first_commit(Path::new(&folder))
            .await
            .map(FirstCommitPreview::from)
            .map_err(error::from_first_commit)
    }

    /// The entries of one folder of the preview with `token` (`dir` `""` is the top), or with
    /// `recursive` every file under it, folders left out. Answered from the preview, without
    /// asking git again.
    ///
    /// Errors: `preview_expired` (no preview of the folder has this token), `not_found` (the
    /// preview has no folder `dir`).
    pub async fn get_first_commit_entries(
        &self,
        folder: &str,
        token: &str,
        dir: &str,
        recursive: bool,
    ) -> Result<FirstCommitEntries, ApiError> {
        let folder = check_folder(folder)?;
        let entries = self
            .orchestrator
            .first_commit_entries(Path::new(&folder), token, dir, recursive)
            .await
            .map_err(error::from_first_commit)?;
        Ok(FirstCommitEntries {
            dir: dir.to_owned(),
            entries: entries.into_iter().map(Into::into).collect(),
        })
    }

    /// Cancels the preview of `folder` running now. The cancelled call answers `cancelled`.
    pub async fn cancel_first_commit_preview(
        &self,
        folder: &str,
    ) -> Result<CancelledPreview, ApiError> {
        let folder = check_folder(folder)?;
        let cancelled = self
            .orchestrator
            .cancel_first_commit_preview(Path::new(&folder))
            .await;
        Ok(CancelledPreview { cancelled })
    }

    /// Makes the first commit the user confirmed (the only commit Briareu makes on a user's
    /// branch), after `git init` when the folder is not a repository. `token` is the one the
    /// preview gave: when the folder changed since, nothing is done and the outcome is `changed`
    /// with the new preview. The name and the email are used for this commit only and are never
    /// stored.
    ///
    /// Errors: `invalid_input` (fields `name`, `email`, `files_checked`), `repo_not_found`,
    /// `first_commit_blocked`, `first_commit_failed` (no commit was made), `git_unavailable`,
    /// `git_timeout`.
    pub async fn make_first_commit(
        &self,
        params: MakeFirstCommitParams,
    ) -> Result<FirstCommitOutcome, ApiError> {
        let folder = check_folder(&params.folder)?;
        self.orchestrator
            .make_first_commit(MakeFirstCommit {
                folder: PathBuf::from(folder),
                token: params.token,
                name: params.name,
                email: params.email,
                files_checked: params.files_checked,
            })
            .await
            .map(FirstCommitOutcome::from)
            .map_err(error::from_first_commit)
    }

    /// The view of an apply, read after the orchestrator acknowledged its change.
    async fn apply_view(&self, id: ApplyId) -> Result<ApplyView, ApiError> {
        self.orchestrator
            .read(move |conn| views::apply_by_id(conn, id))
            .await
            .map_err(error::from_orchestrator)?
            .ok_or_else(|| ApiError::internal(format!("apply {id} was not stored")))
    }

    /// Follows the log from a cursor (spec 5.3): everything after `request.from` first, then
    /// `CaughtUp`, then live batches, without gaps or duplicates.
    ///
    /// Errors: `invalid_input` when `from` is ahead of the log, `not_found` for an unknown
    /// scope id, `shutting_down`.
    pub async fn subscribe(&self, request: SubscribeRequest) -> Result<Subscription, ApiError> {
        if self.closing.is_cancelled() {
            return Err(ApiError::new(
                ApiErrorCode::ShuttingDown,
                "the core is shutting down",
            ));
        }
        // Subscribed before anything is read: the receiver is the buffer for the catch-up.
        let events = self
            .orchestrator
            .subscribe()
            .map_err(error::from_orchestrator)?;
        let db_path = self
            .orchestrator
            .db_path()
            .map_err(error::from_orchestrator)?;
        let scope = request.entries;
        let (end, scope_known) = self
            .orchestrator
            .read(move |conn| {
                let known = match scope {
                    EntryScope::None | EntryScope::All => true,
                    EntryScope::Orchestration { id } => read::orchestration(conn, id)?.is_some(),
                    EntryScope::Worker { id } => read::worker(conn, id)?.is_some(),
                };
                Ok((read::max_event_id(conn)?, known))
            })
            .await
            .map_err(error::from_orchestrator)?;
        if !scope_known {
            return Err(ApiError::not_found(
                "the scope of the subscription does not exist",
            ));
        }
        if request.from > end {
            return Err(ApiError::invalid_field(
                "from",
                format!("the cursor is ahead of the log (newest entry: {end})"),
            ));
        }
        let id = SubscriptionId(self.next_subscription.fetch_add(1, Ordering::Relaxed));
        Ok(subscription::start(
            id,
            request,
            events,
            db_path,
            &self.runtime,
            self.closing.clone(),
        ))
    }
}

/// The folder of a first commit call: trimmed and not empty.
fn check_folder(folder: &str) -> Result<String, ApiError> {
    let folder = folder.trim();
    if folder.is_empty() {
        return Err(ApiError::invalid_field("folder", "must not be empty"));
    }
    Ok(folder.to_owned())
}

/// A text the user typed: trimmed, not empty and at most `max` characters.
fn check_text(field: &str, text: &str, max: usize) -> Result<String, ApiError> {
    let text = text.trim();
    if text.is_empty() {
        return Err(ApiError::invalid_field(field, "must not be empty"));
    }
    if text.chars().count() > max {
        return Err(ApiError::invalid_field(
            field,
            format!("must be at most {max} characters"),
        ));
    }
    Ok(text.to_owned())
}

/// The name the UI shows for an agent provider.
fn leader_label(provider: &str) -> String {
    match provider {
        "claude_code" => "Claude Code".to_owned(),
        other => other.to_owned(),
    }
}

fn check_limit(limit: u32) -> Result<(), ApiError> {
    if (1..=PAGE_LIMIT_MAX).contains(&limit) {
        Ok(())
    } else {
        Err(ApiError::invalid_field(
            "limit",
            format!("must be between 1 and {PAGE_LIMIT_MAX}"),
        ))
    }
}

fn worker_not_found(id: WorkerId) -> ApiError {
    ApiError::not_found(format!("worker {id} not found"))
}

/// The host name, without unsafe code: the `gethostname` call on Unix, the environment
/// elsewhere, `unknown` when nothing answers.
fn hostname() -> String {
    #[cfg(unix)]
    if let Ok(name) = nix::unistd::gethostname()
        && let Ok(name) = name.into_string()
        && !name.is_empty()
    {
        return name;
    }
    ["HOSTNAME", "COMPUTERNAME"]
        .iter()
        .find_map(|key| std::env::var(key).ok().filter(|value| !value.is_empty()))
        .unwrap_or_else(|| "unknown".to_owned())
}

/// Whether `program` is an existing executable file: as a path when it has a directory part,
/// else somewhere on `PATH`. Nothing is run.
fn program_exists(program: &str) -> bool {
    fn is_executable(path: &Path) -> bool {
        let Ok(meta) = std::fs::metadata(path) else {
            return false;
        };
        if !meta.is_file() {
            return false;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            meta.permissions().mode() & 0o111 != 0
        }
        #[cfg(not(unix))]
        {
            true
        }
    }

    if program.is_empty() {
        return false;
    }
    let path = Path::new(program);
    if path.components().count() > 1 {
        return is_executable(path);
    }
    let Some(paths) = std::env::var_os("PATH") else {
        return false;
    };
    let extensions: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".EXE;.CMD;.BAT".to_owned())
            .split(';')
            .map(str::to_owned)
            .collect()
    } else {
        Vec::new()
    };
    std::env::split_paths(&paths).any(|dir| {
        is_executable(&dir.join(program))
            || extensions
                .iter()
                .any(|ext| is_executable(&dir.join(format!("{program}{ext}"))))
    })
}
