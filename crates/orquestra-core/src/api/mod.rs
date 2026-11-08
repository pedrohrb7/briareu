//! The core API (spec 5): the only way a client reaches the core.
//!
//! [`Orquestra`] is the handle. Clients either call [`Orquestra::dispatch`] with an
//! [`ApiRequest`] (what a transport does) or the typed method of the same name (what in-process
//! callers do), and follow changes with [`Orquestra::subscribe`]. Every type that crosses this
//! boundary is plain, `serde` serializable and exported to TypeScript, so a remote transport
//! can carry the same messages unchanged. Repository paths, the data directory and worktree
//! paths are values of the host that runs the core.
//!
//! The usual client flow: load a snapshot ([`Orquestra::list_orchestrations`] or
//! [`Orquestra::get_orchestration`]), then subscribe from its `cursor`.

mod dispatch;
mod error;
mod subscription;
mod types;
mod views;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use tokio::runtime::Handle;
use tokio_util::sync::CancellationToken;

pub use self::dispatch::{ApiRequest, ApiResponse};
pub use self::error::{ApiError, ApiErrorCode, ApiErrorDetails};
pub use self::subscription::Subscription;
pub use self::types::*;
use crate::git::Git;
pub use crate::id::{OrchestrationId, TaskId, WorkerId};
pub use crate::log::{
    ChangedFile, ChangedFileStatus, EntryBody, LastStep, RunnerRecord, WorkerHint,
};
pub use crate::orchestrator::{ConcurrencyLimits, FieldError, Limits, NewOrchestration, NewTask};
use crate::orchestrator::{Orchestrator, OrchestratorConfig, OrchestratorError};
pub use crate::state::{
    CancelledBy, InterruptReason, StateReason, WorkerFailureReason, WorkerRole, WorkerState,
};
pub use crate::store::OpenError;
use crate::store::StoreConfig;
use crate::store::read;
pub use crate::store::rows::{PermissionMode as OrchestrationPermissionMode, WorkerFailure};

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
        config
    }
}

/// The handle to a running core. It owns the data directory until [`Orquestra::shutdown`].
#[derive(Debug)]
pub struct Orquestra {
    orchestrator: Orchestrator,
    runtime: Handle,
    agent_program: String,
    git: Git,
    next_subscription: AtomicU64,
    /// Fires when shutdown begins, ending every subscription.
    closing: CancellationToken,
}

impl Orquestra {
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
            },
        })
    }

    /// Checks a repository the way [`Orquestra::create_orchestration`] will (rules 2 and 4).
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
