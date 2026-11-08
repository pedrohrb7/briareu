//! The runner: one supervised worker run, from `queued` to a final state (spec 4.3).
//!
//! [`run_worker`] creates the worktree, spawns the agent CLI in its own process group, feeds it
//! the brief, records every stdout line raw before anything else, parses it into canonical
//! events, keeps the worker row live, stops the process when asked, and finally classifies how
//! it ended. Everything it learns goes to the store as [`WriteMsg`]s; it never reads the
//! database.
//!
//! # Stopping
//!
//! Whoever stops a worker calls [`StopSignal::stop`] with a [`StopReason`]. The runner then
//! records `cancel_requested`, sends `SIGTERM` to the process group (Unix), waits `kill_grace`
//! and kills the group. The reason decides the final state (see
//! [`classify_exit`](crate::state::classify_exit)).
//!
//! # Process groups
//!
//! The agent is the leader of a new process group (`process-wrap`'s `ProcessGroup::leader`), so
//! its children share the group. After the leader exited and was reaped, the group id is still a
//! valid `killpg` target as long as any member lives: `process-wrap` keeps it and
//! `ChildWrapper::start_kill` calls `killpg(pgid, SIGKILL)`, which fails with `ESRCH` (ignored)
//! when nobody is left. The window in which the pid could be reused by an unrelated group is the
//! few milliseconds between the leader's reaping and that call.
//!
//! # Windows
//!
//! On Windows the agent runs in a job object (`JobObject` plus `KillOnDrop`). The job offers no
//! graceful terminate: a stop kills the whole job at once and `kill_grace` is never waited, so
//! an agent cannot flush anything after a cancel. This path compiles but is not exercised by
//! the tests (spec open question 5).

use std::io;
use std::path::PathBuf;
use std::process::{ExitStatus, Stdio};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

#[cfg(windows)]
use process_wrap::tokio::JobObject;
#[cfg(unix)]
use process_wrap::tokio::ProcessGroup;
use process_wrap::tokio::{ChildWrapper, CommandWrap, KillOnDrop};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader};
use tokio::process::ChildStdin;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tracing::Instrument;

use crate::adapter::{AgentAdapter, LaunchRequest, LaunchSpec, StreamParser};
use crate::git::{Git, GitError};
use crate::id::{OrchestrationId, WorkerId};
use crate::live::LiveState;
use crate::log::RunnerRecord;
use crate::state::{
    ExitInfo, StateReason, StopReason, WorkerFailureReason, WorkerState, classify_exit,
    failure_hints,
};
use crate::store::rows::WorkerPatch;
use crate::store::unix_millis;
use crate::store::writer::{Ack, LineOutcome, WriteError, WriteMsg};

#[cfg(test)]
mod tests;

/// The `SIGTERM` signal number, the same on every Unix.
#[cfg(unix)]
const SIGTERM: i32 = 15;

/// Read buffer of the worker pipes.
const PIPE_BUFFER_BYTES: usize = 64 * 1024;

/// How long the runner waits, and how much of a line it keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Timing {
    /// From the polite stop signal to the forced kill.
    pub(crate) kill_grace: Duration,
    /// How long the pipes get to reach end of file after the agent exited, before the process
    /// group is killed (a background process may still hold them).
    pub(crate) pipe_drain: Duration,
    /// A stdout or stderr line longer than this is cut and flagged.
    pub(crate) max_line_bytes: usize,
    /// Upper bound of one git call (worktree creation, changed files).
    pub(crate) git_timeout: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            kill_grace: Duration::from_secs(5),
            pipe_drain: Duration::from_secs(2),
            max_line_bytes: 64 * 1024 * 1024,
            git_timeout: Duration::from_secs(300),
        }
    }
}

/// Everything one run needs. The orchestrator builds it from the rows it created.
pub(crate) struct WorkerContext {
    pub(crate) adapter: Arc<dyn AgentAdapter>,
    /// The launch request; its `working_dir` is replaced by `worktree`.
    pub(crate) request: LaunchRequest,
    pub(crate) worker_id: WorkerId,
    pub(crate) orchestration_id: OrchestrationId,
    /// The user's repository (the root of its working tree).
    pub(crate) repo_root: PathBuf,
    /// The commit the worktree branches from; fixed for the whole orchestration.
    pub(crate) base_commit: String,
    pub(crate) branch: String,
    pub(crate) worktree: PathBuf,
    pub(crate) git: Git,
    pub(crate) store: mpsc::Sender<WriteMsg>,
    /// Serializes git mutations of this repository (`git worktree add` contends on ref and
    /// config locks). The orchestrator owns the registry of these.
    pub(crate) repo_lock: Arc<tokio::sync::Mutex<()>>,
    pub(crate) timing: Timing,
    /// Fired once the `queued -> starting` transition was answered by the writer (committed or
    /// refused), or dropped when the run ends first. The orchestrator waits for it before it
    /// starts the next worker, so `starting` entries are committed in written order even when
    /// several workers run at once (rule 8).
    pub(crate) started: Option<oneshot::Sender<()>>,
}

/// The stop request of one worker: a cancellation token plus the reason, set once.
///
/// Clones share both. The reason is stored before the token fires, so it is always known once
/// [`StopSignal::stopped`] returns.
#[derive(Debug, Clone, Default)]
pub(crate) struct StopSignal {
    token: CancellationToken,
    reason: Arc<OnceLock<StopReason>>,
}

impl StopSignal {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Asks the worker to stop. The first reason wins; later calls only repeat the wake-up.
    /// Returns whether this call set the reason.
    pub(crate) fn stop(&self, reason: StopReason) -> bool {
        let first = self.reason.set(reason).is_ok();
        self.token.cancel();
        first
    }

    /// Why the worker was stopped, if it was.
    pub(crate) fn reason(&self) -> Option<StopReason> {
        self.reason.get().copied()
    }

    /// Completes once [`StopSignal::stop`] was called.
    pub(crate) async fn stopped(&self) {
        self.token.cancelled().await;
    }
}

/// How a run ended, for the orchestrator (the same facts are in the store).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WorkerOutcome {
    pub(crate) state: WorkerState,
    pub(crate) reason: Option<StateReason>,
    pub(crate) message: Option<String>,
}

impl WorkerOutcome {
    /// The run was refused before it began because the row had already left `queued`; `state`
    /// is where the row actually is.
    fn not_started(state: WorkerState) -> Self {
        Self {
            state,
            reason: None,
            message: Some("the worker was no longer queued, so it was not started".to_owned()),
        }
    }

    fn failed(reason: WorkerFailureReason, message: impl Into<String>) -> Self {
        Self {
            state: WorkerState::Failed,
            reason: Some(StateReason::Failure(reason)),
            message: Some(message.into()),
        }
    }
}

/// Why a write to the store did not happen.
#[derive(Debug, thiserror::Error)]
enum StoreError {
    /// The writer thread is gone (the store was dropped).
    #[error("the store no longer accepts writes")]
    Gone,
    /// The writer refused the message, for example a transition the table does not allow.
    #[error("the store refused a write: {0}")]
    Rejected(#[from] WriteError),
}

/// The writer's channel, bound to one worker.
#[derive(Clone)]
struct StoreLink {
    tx: mpsc::Sender<WriteMsg>,
    worker_id: WorkerId,
}

impl StoreLink {
    async fn send(&self, msg: WriteMsg) -> Result<(), StoreError> {
        self.tx.send(msg).await.map_err(|_| StoreError::Gone)
    }

    async fn call<T>(&self, build: impl FnOnce(Ack<T>) -> WriteMsg) -> Result<T, StoreError> {
        let (ack, answer) = oneshot::channel();
        self.send(build(ack)).await?;
        Ok(answer.await.map_err(|_| StoreError::Gone)??)
    }

    /// A state change the runner waits for.
    async fn transition(
        &self,
        to: WorkerState,
        reason: Option<StateReason>,
        message: Option<String>,
        patch: WorkerPatch,
    ) -> Result<(), StoreError> {
        self.call(|ack| WriteMsg::Transition {
            worker_id: self.worker_id,
            to,
            reason,
            message,
            patch,
            ack: Some(ack),
        })
        .await
        .map(drop)
    }

    async fn record(&self, record: RunnerRecord, patch: WorkerPatch) -> Result<(), StoreError> {
        self.send(WriteMsg::Record {
            worker_id: self.worker_id,
            record,
            patch,
            ack: None,
        })
        .await
    }
}

/// A background task that is aborted when dropped, so no reader outlives its run.
struct Task(Option<JoinHandle<()>>);

impl Task {
    fn spawn(future: impl Future<Output = ()> + Send + 'static) -> Self {
        Self(Some(tokio::spawn(future)))
    }

    /// Waits for the task to end. Safe to cancel and to call again.
    async fn join(&mut self) {
        let Some(handle) = self.0.as_mut() else {
            return;
        };
        let result = handle.await;
        self.0 = None;
        if let Err(error) = result
            && error.is_panic()
        {
            tracing::error!("a worker pipe task panicked");
        }
    }

    fn abort(&mut self) {
        if let Some(handle) = self.0.take() {
            handle.abort();
        }
    }
}

impl Drop for Task {
    fn drop(&mut self) {
        self.abort();
    }
}

/// The reader tasks of a run.
struct Pipes {
    stdout: Option<Task>,
    stderr: Option<Task>,
}

impl Pipes {
    async fn join(&mut self) {
        if let Some(task) = self.stdout.as_mut() {
            task.join().await;
        }
        if let Some(task) = self.stderr.as_mut() {
            task.join().await;
        }
    }

    fn abort(&mut self) {
        for task in [self.stdout.as_mut(), self.stderr.as_mut()]
            .into_iter()
            .flatten()
        {
            task.abort();
        }
    }
}

/// Kills the process group if the run is dropped (its task aborted or panicked) before it
/// finished cleaning up. `KillOnDrop` alone only kills the leader.
struct ProcessGuard {
    child: Box<dyn ChildWrapper>,
    armed: bool,
}

impl Drop for ProcessGuard {
    fn drop(&mut self) {
        if self.armed {
            kill_group(&mut self.child);
        }
    }
}

/// A failure before the process existed.
struct Early {
    reason: WorkerFailureReason,
    message: String,
}

impl Early {
    fn new(reason: WorkerFailureReason, message: impl Into<String>) -> Self {
        Self {
            reason,
            message: message.into(),
        }
    }
}

/// Runs one worker to a final state and returns it (spec 4.3).
///
/// `stop` is how the orchestrator cancels, interrupts or fails the worker from outside. When the
/// store stops accepting writes the run ends without panicking: the process group is killed and
/// the outcome is `failed(internal)`, which nobody could record.
pub(crate) async fn run_worker(ctx: WorkerContext, stop: StopSignal) -> WorkerOutcome {
    let span = tracing::info_span!(
        "worker",
        worker_id = %ctx.worker_id,
        orchestration_id = %ctx.orchestration_id,
    );
    async move {
        let run = Run::new(ctx, stop);
        match run.execute().await {
            Ok(outcome) => outcome,
            Err(error) => {
                tracing::error!(%error, "the worker ended without recording its last state");
                WorkerOutcome::failed(WorkerFailureReason::Internal, error.to_string())
            }
        }
    }
    .instrument(span)
    .await
}

struct Run {
    adapter: Arc<dyn AgentAdapter>,
    request: LaunchRequest,
    repo_root: PathBuf,
    base_commit: String,
    branch: String,
    worktree: PathBuf,
    git: Git,
    repo_lock: Arc<tokio::sync::Mutex<()>>,
    timing: Timing,
    link: StoreLink,
    stop: StopSignal,
    live: Arc<Mutex<LiveState>>,
    started: Option<oneshot::Sender<()>>,
}

impl Run {
    fn new(ctx: WorkerContext, stop: StopSignal) -> Self {
        let mut request = ctx.request;
        request.working_dir.clone_from(&ctx.worktree);
        let live = LiveState::new(request.model.clone());
        Self {
            adapter: ctx.adapter,
            request,
            repo_root: ctx.repo_root,
            base_commit: ctx.base_commit,
            branch: ctx.branch,
            worktree: ctx.worktree,
            git: ctx.git,
            repo_lock: ctx.repo_lock,
            timing: ctx.timing,
            link: StoreLink {
                tx: ctx.store,
                worker_id: ctx.worker_id,
            },
            stop,
            live: Arc::new(Mutex::new(live)),
            started: ctx.started,
        }
    }

    async fn execute(mut self) -> Result<WorkerOutcome, StoreError> {
        let starting = self
            .link
            .transition(WorkerState::Starting, None, None, WorkerPatch::default())
            .await;
        if let Some(started) = self.started.take() {
            // The orchestrator may have stopped waiting; that is fine.
            let _ = started.send(());
        }
        match starting {
            Ok(()) => {}
            // The writer arbitrates between `queued -> starting` and a competing change of
            // the same row (a cancel, a shutdown). When the other one won, this run never
            // started: nothing was created or spawned and nothing is left to record.
            Err(StoreError::Rejected(WriteError::InvalidTransition(refused))) => {
                tracing::debug!(%refused, "the worker was no longer queued; not starting it");
                return Ok(WorkerOutcome::not_started(refused.from));
            }
            Err(error) => return Err(error),
        }

        if let Some(early) = self.prepare_launch().await {
            return self.fail_early(early).await;
        }
        let spec = match self.adapter.launch_spec(&self.request) {
            Ok(spec) => spec,
            Err(error) => {
                let early = Early::new(WorkerFailureReason::SpawnFailed, error.to_string());
                return self.fail_early(early).await;
            }
        };
        if let Some(early) = self.create_worktree().await {
            return self.fail_early(early).await;
        }
        if let Some(outcome) = self.stopped_before_spawn().await? {
            return Ok(outcome);
        }

        let mut guard = match spawn(&spec) {
            Ok(child) => ProcessGuard { child, armed: true },
            Err(error) => {
                let reason = if error.kind() == io::ErrorKind::NotFound {
                    WorkerFailureReason::CliNotFound
                } else {
                    WorkerFailureReason::SpawnFailed
                };
                let early = Early::new(reason, format!("cannot start `{}`: {error}", spec.program));
                return self.fail_early(early).await;
            }
        };
        let result = self.supervise(&mut guard.child, spec).await;
        if result.is_err() {
            // The store is gone, so nobody can record the rest; leave nothing running.
            kill_group(&mut guard.child);
        }
        guard.armed = false;
        result
    }

    /// Step 2: the stop request and the repository, checked before anything is created.
    async fn prepare_launch(&self) -> Option<Early> {
        if self.stop.reason().is_some() {
            return None;
        }
        match self.git.repo_root(&self.repo_root).await {
            Ok(_) => None,
            Err(GitError::NotFound(_) | GitError::NotARepository(_)) => Some(Early::new(
                WorkerFailureReason::RepoMissing,
                format!(
                    "the repository is no longer available: {}",
                    self.repo_root.display()
                ),
            )),
            Err(error) => Some(Early::new(
                WorkerFailureReason::WorktreeFailed,
                format!("cannot check the repository: {error}"),
            )),
        }
    }

    /// Step 3: refuse what exists, then `git worktree add`, under the repository mutex.
    async fn create_worktree(&self) -> Option<Early> {
        if self.stop.reason().is_some() {
            return None;
        }
        let _guard = self.repo_lock.lock().await;
        // Checked before git runs: git refuses a non-empty path but has already created the
        // branch by then (step 5 addendum). A dangling symlink counts as existing.
        match tokio::fs::symlink_metadata(&self.worktree).await {
            Ok(_) => {
                return Some(Early::new(
                    WorkerFailureReason::WorktreeExists,
                    format!(
                        "the worktree path already exists: {}",
                        self.worktree.display()
                    ),
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                return Some(Early::new(
                    WorkerFailureReason::WorktreeFailed,
                    format!("cannot inspect {}: {error}", self.worktree.display()),
                ));
            }
        }
        match self.git.branch_exists(&self.repo_root, &self.branch).await {
            Ok(false) => {}
            Ok(true) => {
                return Some(Early::new(
                    WorkerFailureReason::BranchExists,
                    format!("the branch `{}` already exists", self.branch),
                ));
            }
            Err(error) => {
                return Some(Early::new(
                    WorkerFailureReason::WorktreeFailed,
                    error.to_string(),
                ));
            }
        }
        let add = self.git.add_worktree(
            &self.repo_root,
            &self.worktree,
            &self.branch,
            &self.base_commit,
        );
        match tokio::time::timeout(self.timing.git_timeout, add).await {
            Ok(Ok(())) => None,
            Ok(Err(error)) => Some(Early::new(
                WorkerFailureReason::WorktreeFailed,
                error.to_string(),
            )),
            Err(_) => Some(Early::new(
                WorkerFailureReason::WorktreeFailed,
                format!(
                    "`git worktree add` did not finish within {} s",
                    self.timing.git_timeout.as_secs()
                ),
            )),
        }
    }

    /// A stop that arrived while the worker was still starting: no process is spawned.
    async fn stopped_before_spawn(&self) -> Result<Option<WorkerOutcome>, StoreError> {
        let Some(reason) = self.stop.reason() else {
            return Ok(None);
        };
        let class = classify_exit(Some(reason), ExitInfo::default(), None, false);
        let patch = WorkerPatch {
            ended_at: Some(unix_millis()),
            cancel_requested_at: Some(unix_millis()),
            ..WorkerPatch::default()
        };
        self.link
            .transition(class.state, class.reason, class.message.clone(), patch)
            .await?;
        Ok(Some(WorkerOutcome {
            state: class.state,
            reason: class.reason,
            message: class.message,
        }))
    }

    /// Ends the worker as `failed` before any process ran.
    async fn fail_early(&self, early: Early) -> Result<WorkerOutcome, StoreError> {
        let hints = failure_hints(early.reason, false);
        let patch = WorkerPatch {
            ended_at: Some(unix_millis()),
            hints: (!hints.is_empty()).then_some(hints),
            ..WorkerPatch::default()
        };
        self.link
            .transition(
                WorkerState::Failed,
                Some(StateReason::Failure(early.reason)),
                Some(early.message.clone()),
                patch,
            )
            .await?;
        Ok(WorkerOutcome::failed(early.reason, early.message))
    }

    /// Steps 5 to 10: the process is running.
    async fn supervise(
        &self,
        child: &mut Box<dyn ChildWrapper>,
        spec: LaunchSpec,
    ) -> Result<WorkerOutcome, StoreError> {
        // Always present right after a successful spawn.
        let pid = child.id().unwrap_or_default();
        self.link
            .record(
                RunnerRecord::Spawned {
                    pid,
                    program: spec.program.clone(),
                    args: spec.args.clone(),
                },
                WorkerPatch::default(),
            )
            .await?;
        self.link
            .transition(
                WorkerState::Running,
                None,
                None,
                WorkerPatch {
                    pid: Some(pid),
                    started_at: Some(unix_millis()),
                    ..WorkerPatch::default()
                },
            )
            .await?;

        // Step 6 and 7: the brief goes in from its own task so a large brief can never deadlock
        // against a full stdout pipe.
        let stdin = child.stdin().take();
        let stdout = child.stdout().take();
        let stderr = child.stderr().take();
        let mut stdin_task = stdin.map(|stdin| match spec.stdin {
            Some(brief) => Task::spawn(write_brief(stdin, brief)),
            None => Task(None),
        });
        let max = self.timing.max_line_bytes;
        let mut pipes = Pipes {
            stdout: stdout.map(|pipe| {
                Task::spawn(read_stdout(
                    pipe,
                    self.link.clone(),
                    self.adapter.parser(),
                    Arc::clone(&self.live),
                    max,
                ))
            }),
            stderr: stderr.map(|pipe| Task::spawn(read_stderr(pipe, self.link.clone(), max))),
        };

        let waited = tokio::select! {
            biased;
            status = child.wait() => Waited::Exited(status),
            () = self.stop.stopped() => Waited::Stop,
        };
        let (status, stop_reason) = match waited {
            Waited::Exited(status) => (status, None),
            Waited::Stop => (self.stop_process(child).await?, self.stop.reason()),
        };

        // Step 8: let the pipes finish, then kill whatever the agent left behind.
        if let Some(task) = stdin_task.as_mut() {
            task.abort();
        }
        self.drain_pipes(child, &mut pipes).await;

        let status = match status {
            Ok(status) => status,
            Err(error) => return self.fail_running_internal(&error).await,
        };
        let exit = exit_info(status);
        self.link
            .record(
                RunnerRecord::Exited {
                    code: exit.code,
                    signal: exit.signal,
                },
                WorkerPatch {
                    exit_code: exit.code,
                    exit_signal: exit.signal,
                    ..WorkerPatch::default()
                },
            )
            .await?;

        // Step 9
        self.record_changed_files().await?;

        // Step 10
        let (class, final_patch) = {
            let live = self.live.lock().unwrap_or_else(PoisonError::into_inner);
            let class = classify_exit(stop_reason, exit, live.completed(), live.session_started());
            (class, live.final_patch())
        };
        let patch = WorkerPatch {
            ended_at: Some(unix_millis()),
            exit_code: exit.code,
            exit_signal: exit.signal,
            hints: (!class.hints.is_empty()).then(|| class.hints.clone()),
            ..final_patch
        };
        let transition = self
            .link
            .transition(class.state, class.reason, class.message.clone(), patch)
            .await;
        match transition {
            Ok(()) => {}
            // The orchestrator may have settled the row itself; the run still ended this way.
            Err(StoreError::Rejected(error)) => {
                tracing::error!(%error, "the final transition was refused");
            }
            Err(error) => return Err(error),
        }
        Ok(WorkerOutcome {
            state: class.state,
            reason: class.reason,
            message: class.message,
        })
    }

    /// Step 7, stop branch: polite signal, grace period, forced kill. Returns the exit status.
    async fn stop_process(
        &self,
        child: &mut Box<dyn ChildWrapper>,
    ) -> Result<io::Result<ExitStatus>, StoreError> {
        self.link
            .record(
                RunnerRecord::CancelRequested,
                WorkerPatch {
                    cancel_requested_at: Some(unix_millis()),
                    ..WorkerPatch::default()
                },
            )
            .await?;
        #[cfg(unix)]
        if let Err(error) = child.signal(SIGTERM) {
            tracing::debug!(%error, "SIGTERM to the process group failed (already gone?)");
        }
        // A job object cannot be asked to terminate: the whole job dies at once.
        #[cfg(not(unix))]
        kill_group(child);

        match tokio::time::timeout(self.timing.kill_grace, child.wait()).await {
            Ok(status) => Ok(status),
            Err(_) => {
                tracing::warn!("the agent ignored the stop request; killing its process group");
                kill_group(child);
                Ok(child.wait().await)
            }
        }
    }

    /// Step 8: wait for end of file on both pipes, kill the group, give the pipes one more
    /// chance, then abandon them.
    async fn drain_pipes(&self, child: &mut Box<dyn ChildWrapper>, pipes: &mut Pipes) {
        let drained = tokio::time::timeout(self.timing.pipe_drain, pipes.join()).await;
        // Always: a background process may keep running without holding any pipe.
        kill_group(child);
        if drained.is_err()
            && tokio::time::timeout(self.timing.pipe_drain, pipes.join())
                .await
                .is_err()
        {
            tracing::warn!("a process outside the process group still holds the worker pipes");
        }
        pipes.abort();
    }

    /// Step 9: what changed in the worktree, from git, not from the stream.
    async fn record_changed_files(&self) -> Result<(), StoreError> {
        let files = self.git.changed_files(&self.worktree, &self.base_commit);
        let result = match tokio::time::timeout(self.timing.git_timeout, files).await {
            Ok(result) => result.map_err(|error| error.to_string()),
            Err(_) => Err(format!(
                "git did not finish within {} s",
                self.timing.git_timeout.as_secs()
            )),
        };
        match result {
            Ok(files) => {
                let patch = WorkerPatch {
                    changed_files: Some(files.clone()),
                    ..WorkerPatch::default()
                };
                self.link
                    .record(RunnerRecord::ChangedFiles { files }, patch)
                    .await
            }
            Err(message) => {
                self.link
                    .record(
                        RunnerRecord::ChangedFilesError { message },
                        WorkerPatch::default(),
                    )
                    .await
            }
        }
    }

    /// Waiting for the process failed: nothing is known about how it ended.
    async fn fail_running_internal(&self, error: &io::Error) -> Result<WorkerOutcome, StoreError> {
        let message = format!("could not wait for the agent process: {error}");
        self.link
            .record(
                RunnerRecord::InternalError {
                    message: message.clone(),
                },
                WorkerPatch::default(),
            )
            .await?;
        let reason = WorkerFailureReason::Internal;
        self.link
            .transition(
                WorkerState::Failed,
                Some(StateReason::Failure(reason)),
                Some(message.clone()),
                WorkerPatch {
                    ended_at: Some(unix_millis()),
                    ..WorkerPatch::default()
                },
            )
            .await?;
        Ok(WorkerOutcome::failed(reason, message))
    }
}

enum Waited {
    Exited(io::Result<ExitStatus>),
    Stop,
}

/// Step 4: the process, in its own process group (Unix) or job object (Windows), killed when
/// dropped, with all three standard streams piped.
fn spawn(spec: &LaunchSpec) -> io::Result<Box<dyn ChildWrapper>> {
    let mut command = CommandWrap::with_new(&spec.program, |command| {
        command
            .args(&spec.args)
            .current_dir(&spec.working_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
    });
    #[cfg(unix)]
    command.wrap(ProcessGroup::leader());
    #[cfg(windows)]
    command.wrap(JobObject);
    command.wrap(KillOnDrop);
    command.spawn()
}

/// `SIGKILL` to the whole process group (terminates the job object on Windows). Fine after the
/// leader exited; an empty group is not an error worth reporting.
fn kill_group(child: &mut Box<dyn ChildWrapper>) {
    if let Err(error) = child.start_kill() {
        tracing::debug!(%error, "killing the process group failed (already gone?)");
    }
}

fn exit_info(status: ExitStatus) -> ExitInfo {
    #[cfg(unix)]
    let signal = std::os::unix::process::ExitStatusExt::signal(&status);
    #[cfg(not(unix))]
    let signal = None;
    ExitInfo {
        code: status.code(),
        signal,
    }
}

/// Step 6: writes the brief and closes stdin. A broken pipe means the CLI exited early; its
/// stderr and exit code explain why.
async fn write_brief(mut stdin: ChildStdin, brief: String) {
    match stdin.write_all(brief.as_bytes()).await {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => {
            tracing::debug!("the agent closed stdin before reading the whole brief");
        }
        Err(error) => tracing::warn!(%error, "writing the brief failed"),
    }
    // Dropping the handle after the shutdown closes the pipe.
    let _ = stdin.shutdown().await;
}

/// One line read from a pipe, without its line ending.
#[derive(Debug, PartialEq, Eq)]
struct CappedLine {
    /// The line was longer than the cap; the rest was discarded.
    truncated: bool,
}

/// Reads one line into `buf` (cleared first), keeping at most `max` bytes of it. The rest of a
/// longer line is consumed and discarded. `\n` and `\r\n` are stripped. Returns `None` at end of
/// file; a last line without a newline is returned as a line.
async fn read_capped_line<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    buf: &mut Vec<u8>,
    max: usize,
) -> io::Result<Option<CappedLine>> {
    buf.clear();
    let mut truncated = false;
    let mut any = false;
    let mut terminated = false;
    while !terminated {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            break;
        }
        any = true;
        let newline = available.iter().position(|byte| *byte == b'\n');
        let (chunk, consumed) = match newline {
            Some(index) => (&available[..index], index + 1),
            None => (available, available.len()),
        };
        terminated = newline.is_some();
        let room = max.saturating_sub(buf.len());
        let kept = chunk.len().min(room);
        buf.extend_from_slice(&chunk[..kept]);
        truncated |= kept < chunk.len();
        reader.consume(consumed);
    }
    if !any {
        return Ok(None);
    }
    if terminated && !truncated && buf.last() == Some(&b'\r') {
        buf.pop();
    }
    Ok(Some(CappedLine { truncated }))
}

/// Turns the bytes of one stdout line into what the writer stores, and the row patch for it.
fn interpret_line(
    bytes: &[u8],
    truncated: bool,
    max: usize,
    parser: &mut dyn StreamParser,
    live: &Mutex<LiveState>,
) -> (LineOutcome, WorkerPatch) {
    if truncated {
        let note = format!("line is longer than {max} bytes; only the first {max} bytes are kept");
        return (LineOutcome::ParseError(note), WorkerPatch::default());
    }
    let Ok(text) = std::str::from_utf8(bytes) else {
        return (
            LineOutcome::ParseError("line is not valid UTF-8".to_owned()),
            WorkerPatch::default(),
        );
    };
    match parser.parse_line(text) {
        Ok(events) if events.is_empty() => (LineOutcome::Events(events), WorkerPatch::default()),
        Ok(events) => {
            let patch = live
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .apply(&events);
            (LineOutcome::Events(events), patch)
        }
        Err(error) => (
            LineOutcome::ParseError(error.to_string()),
            WorkerPatch::default(),
        ),
    }
}

/// Reads stdout to end of file: every line is stored raw, then as events or a parse error.
/// Parsing happens here, not in the writer, so a slow parser cannot stall other workers.
async fn read_stdout<R: AsyncRead + Unpin>(
    pipe: R,
    link: StoreLink,
    mut parser: Box<dyn StreamParser>,
    live: Arc<Mutex<LiveState>>,
    max: usize,
) {
    let mut reader = BufReader::with_capacity(PIPE_BUFFER_BYTES, pipe);
    let mut buf = Vec::new();
    loop {
        let line = match read_capped_line(&mut reader, &mut buf, max).await {
            Ok(Some(line)) => line,
            Ok(None) => return,
            Err(error) => {
                tracing::warn!(%error, "reading the agent's stdout failed");
                return;
            }
        };
        let received_at = unix_millis();
        let (outcome, patch) = interpret_line(&buf, line.truncated, max, parser.as_mut(), &live);
        let msg = WriteMsg::Line {
            worker_id: link.worker_id,
            received_at,
            bytes: std::mem::take(&mut buf),
            truncated: line.truncated,
            outcome,
            patch,
        };
        if link.send(msg).await.is_err() {
            tracing::warn!("the store is gone; no longer reading the agent's stdout");
            return;
        }
    }
}

/// Reads stderr to end of file: one runner record per line, lossy UTF-8.
async fn read_stderr<R: AsyncRead + Unpin>(pipe: R, link: StoreLink, max: usize) {
    let mut reader = BufReader::with_capacity(PIPE_BUFFER_BYTES, pipe);
    let mut buf = Vec::new();
    loop {
        let line = match read_capped_line(&mut reader, &mut buf, max).await {
            Ok(Some(line)) => line,
            Ok(None) => break,
            Err(error) => {
                tracing::warn!(%error, "reading the agent's stderr failed");
                break;
            }
        };
        let mut text = String::from_utf8_lossy(&buf).into_owned();
        if line.truncated {
            text.push_str(" [line truncated]");
        }
        if link
            .record(RunnerRecord::Stderr { text }, WorkerPatch::default())
            .await
            .is_err()
        {
            tracing::warn!("the store is gone; no longer reading the agent's stderr");
            break;
        }
    }
}
