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
//! # Leader sessions
//!
//! A leader run (`LaunchRequest::role == Leader`, a [`LeaderLink`] in the context) is the same
//! run with four differences (spec 5.4):
//!
//! - stdin stays open: the writer task writes the brief line, then encodes and forwards the
//!   texts of the [`LeaderLink::input`] channel. Dropping the channel's sender closes stdin;
//!   a clean exit after that is `succeeded`, any other exit without it `failed(session_ended)`;
//! - the runner owns the leader's transitions: `starting -> running` after the spawn, `running
//!   -> idle` after each `result` line and `idle -> running` when it writes a line, and tells
//!   the conductor with [`LeaderSignal`]s. A line written mid-turn is folded into the turn
//!   (verified), so it changes nothing; the state follows the `result` lines, which is as
//!   exact as the stream is;
//! - a `result` with `is_error` ends the leader: stdin is closed, then the process is stopped
//!   like any other and the leader is `failed(result_error)`;
//! - the row starts `starting` (the conductor inserts it), the worktree is the orchestration's
//!   and exists already, and there is no changed-files step.
//!
//! A worker of a leader orchestration is a plain worker run plus rule 17: with
//! [`WorkerContext::leftover_commit`] its uncommitted files are committed before the changed
//! files are computed against its own `base_commit`.
//!
//! # MCP configuration files
//!
//! When the request carries an MCP attachment, the runner writes the adapter's config file at
//! `config_path` (mode 0600, in a directory of mode 0700) before spawning and deletes it when
//! the run ends, whatever the way. [`sweep_mcp_configs`] removes what a crash left behind.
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
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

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

use crate::adapter::{
    AgentAdapter, AgentRole, ConfigSource, LaunchRequest, LaunchSpec, StreamParser,
};
use crate::event::{AgentEvent, LoadedConfig, McpOrigin, McpState, RunResult, SubagentStatus};
use crate::git::{Git, GitError};
use crate::id::{OrchestrationId, WorkerId};
use crate::live::{LiveState, SessionTotals};
use crate::log::{EntryBody, OrchestratorRecord, RunnerRecord};
use crate::orchestrator::sandbox::{self, TempSettings, WorkerTmp};
use crate::state::{
    ExitClassification, ExitInfo, LeaderExit, StateReason, StopReason, WorkerFailureReason,
    WorkerState, classify_exit, classify_leader_exit, failure_hints,
};
use crate::store::rows::WorkerPatch;
use crate::store::unix_millis;
use crate::store::writer::apply::{ChangeSet, NewEntry, RowChange};
use crate::store::writer::{Ack, LineOutcome, WriteError, WriteMsg};

#[cfg(test)]
mod tests;

/// The `SIGTERM` signal number, the same on every Unix.
#[cfg(unix)]
const SIGTERM: i32 = 15;

/// The message of the commit rule 17 makes.
const LEFTOVER_COMMIT_MESSAGE: &str = "Briareu: commit the files the agent left uncommitted";

/// What Claude Code prints, with exit code 1 and no session, when the sandbox is required
/// (`failIfUnavailable`) but cannot run (a missing `bwrap` or `socat`).
const SANDBOX_REQUIRED_TEXT: &str = "sandbox required but unavailable";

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
    /// Upper bound of one check command of a leader orchestration (rule 31).
    pub(crate) check_timeout: Duration,
    /// Upper bound of the first commit and its hooks (spec 17.4 step 9).
    pub(crate) first_commit_timeout: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            kill_grace: Duration::from_secs(5),
            pipe_drain: Duration::from_secs(2),
            max_line_bytes: 64 * 1024 * 1024,
            git_timeout: Duration::from_secs(300),
            check_timeout: Duration::from_secs(30 * 60),
            first_commit_timeout: Duration::from_secs(10 * 60),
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
    /// The commit the worker's worktree branches from, which is also what its changed files
    /// are computed against. In a manual orchestration that is the orchestration's base commit;
    /// in a leader orchestration it is the tip the worker started from, so it differs per
    /// worker. Unused by a leader run (its worktree exists, nothing is diffed).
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
    /// Present for the leader's own run (`request.role == Leader`), absent for every worker.
    pub(crate) leader: Option<LeaderLink>,
    /// Rule 17, for the workers of a leader orchestration: commit what the worker left
    /// uncommitted once it succeeded, before the changed files are computed.
    pub(crate) leftover_commit: bool,
    /// Where the worker's private temporary folder goes (spec 7.3). Unused by a leader run.
    pub(crate) temp: TempSettings,
}

/// What the conductor holds of a running leader process (spec 5.4).
pub(crate) struct LeaderLink {
    /// The texts to tell the leader, in order. The runner encodes each one with the adapter and
    /// writes it as a line. Dropping every sender closes the leader's stdin (the result was
    /// approved, rule 35).
    pub(crate) input: mpsc::Receiver<String>,
    /// Where the runner reports the leader's turns. Unbounded: the signals are few, and the
    /// runner must never wait for the conductor.
    pub(crate) signals: mpsc::UnboundedSender<LeaderSignal>,
    /// The totals the row already holds when the run resumes an earlier session, so the live
    /// estimate of its first turn is added to them instead of replacing them.
    pub(crate) prior: Option<SessionTotals>,
}

/// What the runner tells the conductor about the leader process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LeaderSignal {
    /// The process was spawned and the row is `running` (the first turn has begun).
    Running,
    /// A line from [`LeaderLink::input`] was written to the process.
    InputWritten,
    /// A `result` line ended a turn. With `is_error` the run is being stopped as
    /// `failed(result_error)`; otherwise the row is `idle` by the time this arrives.
    TurnEnded { is_error: bool },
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

    /// A change set the runner waits for.
    async fn apply(&self, mut set: ChangeSet) -> Result<(), StoreError> {
        let (ack, answer) = oneshot::channel();
        set.ack = Some(ack);
        self.send(WriteMsg::Apply(set)).await?;
        answer.await.map_err(|_| StoreError::Gone)??;
        Ok(())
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

/// What the orchestrator's guard knows about the `Bash` call whose result just arrived.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Seen {
    /// The PreToolUse hook saw the call and let it through.
    Allowed,
    /// The hook never saw the call: the guard was not active for it (spec 7.4).
    Unseen,
    /// The hook refused the call, and it ran anyway.
    Refused,
}

/// The runner's view of the guard registry (spec 7.4): told about every command result (`Bash`,
/// `Monitor`, `PowerShell`) that is not a denial, it says whether the hook had seen the call.
/// Implemented by `orchestrator/guard.rs`.
pub(crate) trait ToolObserver: Send + Sync {
    fn bash_result(&self, call_id: &str) -> Seen;

    /// What the session reported it loaded: handed over for each `ConfigLoaded` of the stream,
    /// the newest last. The guard's subagent gate reads the plugin folders from it.
    fn config_loaded(&self, _config: &LoadedConfig) {}
}

/// What a worker run gets besides its [`WorkerContext`]: both are optional so a leader run (and a
/// test of something else) passes [`RunExtras::default`].
#[derive(Default, Clone)]
pub(crate) struct RunExtras {
    /// Checks every `Bash` result of the stream against the hook's records.
    pub(crate) observer: Option<Arc<dyn ToolObserver>>,
    /// Where the runner writes the repository snapshot (mode 0600) right before it spawns the
    /// agent (Design 8.2). `None`: no snapshot, no check.
    pub(crate) snapshot_path: Option<PathBuf>,
}

/// How a run ended, plus what the repository check needs to know about its snapshot.
#[derive(Debug)]
pub(crate) struct GuardedOutcome {
    pub(crate) outcome: WorkerOutcome,
    /// Why the snapshot could not be written although a process was spawned.
    pub(crate) snapshot_error: Option<String>,
    /// A process was spawned: the repository may have changed, so a missing snapshot file is a
    /// check that could not be made.
    pub(crate) spawned: bool,
}

/// Runs one worker to a final state and returns it (spec 4.3).
///
/// `stop` is how the orchestrator cancels, interrupts or fails the worker from outside. When the
/// store stops accepting writes the run ends without panicking: the process group is killed and
/// the outcome is `failed(internal)`, which nobody could record.
pub(crate) async fn run_worker(ctx: WorkerContext, stop: StopSignal) -> WorkerOutcome {
    run_worker_with(ctx, stop, RunExtras::default())
        .await
        .outcome
}

/// [`run_worker`] with the observer and the repository snapshot of a guarded worker.
pub(crate) async fn run_worker_with(
    ctx: WorkerContext,
    stop: StopSignal,
    extras: RunExtras,
) -> GuardedOutcome {
    let span = tracing::info_span!(
        "worker",
        worker_id = %ctx.worker_id,
        orchestration_id = %ctx.orchestration_id,
    );
    async move {
        let snapshot_error = Arc::new(Mutex::new(None::<String>));
        let spawned = Arc::new(AtomicBool::new(false));
        let mut run = Run::new(ctx, stop);
        run.extras = extras;
        run.snapshot_error = Arc::clone(&snapshot_error);
        run.spawned = Arc::clone(&spawned);
        let outcome = match run.execute().await {
            Ok(outcome) => outcome,
            Err(error) => {
                tracing::error!(%error, "the worker ended without recording its last state");
                WorkerOutcome::failed(WorkerFailureReason::Internal, error.to_string())
            }
        };
        let snapshot_error = snapshot_error
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        GuardedOutcome {
            outcome,
            snapshot_error,
            spawned: spawned.load(Ordering::Acquire),
        }
    }
    .instrument(span)
    .await
}

/// A failure the runner detects in the agent's own output and ends the worker for. The first one
/// wins; the token wakes the supervisor.
#[derive(Debug, Default)]
struct SelfStop {
    token: CancellationToken,
    failure: OnceLock<(WorkerFailureReason, String)>,
    /// The `tool_use_id` and tool of the call that proved the guard inactive.
    guard_call: OnceLock<(String, String)>,
}

impl SelfStop {
    fn trigger(&self, reason: WorkerFailureReason, message: String) {
        let _ = self.failure.set((reason, message));
        self.token.cancel();
    }

    fn failure(&self) -> Option<&(WorkerFailureReason, String)> {
        self.failure.get()
    }

    /// A `Bash` call ran that the guard never saw, or that it had refused (spec 7.4).
    fn guard_bypassed(&self, call_id: &str, tool: &str) {
        let _ = self.guard_call.set((call_id.to_owned(), tool.to_owned()));
        self.trigger(
            WorkerFailureReason::GuardBypassed,
            GUARD_BYPASSED_MESSAGE.to_owned(),
        );
    }
}

/// The failure text of a worker stopped by the observation layer (spec 7.4).
const GUARD_BYPASSED_MESSAGE: &str =
    "Briareu's git command guard was not active for this agent; nothing more runs in it";

/// What the runner looks for in a worker's stream: a CLI older than the guard supports, and a
/// sandbox that cannot work (spec 7.3, 8). One per run, owned by the stdout reader.
struct StreamWatch {
    stop: Arc<SelfStop>,
    /// The oldest CLI version the run may report.
    floor: Option<&'static str>,
    /// The worker runs in the OS sandbox; its `TMPDIR` is named in the failure message.
    sandbox_tmpdir: Option<String>,
    /// The ids of the `Bash` calls seen, to tell their results from other tools'.
    shell_calls: std::collections::HashSet<String>,
    /// The ids of the subagent (`Agent`/`Task`) calls seen. Only a Mine agent has the `Agent`
    /// hook, so only its stream is checked against it.
    agent_calls: std::collections::HashSet<String>,
    /// The guard's records of the `Agent` hook calls: set for a Mine worker and a Mine leader.
    agent_observer: Option<Arc<dyn ToolObserver>>,
    /// The guard's records of the hook calls; `None` for a run without a guard.
    observer: Option<Arc<dyn ToolObserver>>,
    /// Who is handed each `ConfigLoaded`: the worker's observer, and a Mine leader's too (its
    /// `Agent` gate reads the plugin folders), which is why it is not filtered like `observer`.
    config_observer: Option<Arc<dyn ToolObserver>>,
    /// The name of Briareu's own MCP server in a run that loads the user's configuration (Mine
    /// with an MCP attachment): the first `ConfigLoaded` must list exactly that one server under
    /// that name, from the launch. `None` for any other run: nothing is checked.
    briareu_server: Option<String>,
    /// The first `ConfigLoaded` was looked at.
    config_checked: bool,
    /// Briareu's MCP tools as the CLI lists them, the server's name and the agent's role and
    /// source, for the check that none is hidden. `None`: the launch attaches no server, or the
    /// adapter cannot name its MCP tools.
    briareu_tools: Option<BriareuTools>,
    /// The tools of the newest `SessionStarted`.
    tools_seen: Vec<String>,
    /// The tools check judged a report already.
    tools_judged: bool,
}

/// What a launch that attaches Briareu's server must find in the session's tool list.
struct BriareuTools {
    server: String,
    /// The CLI's names of the tools of the agent's role, in catalog order.
    expected: Vec<String>,
    role: &'static str,
    source: ConfigSource,
}

impl StreamWatch {
    /// Rule 2: the server Briareu launched must be the one under its name. A user server with the
    /// same name (the CLI keeps Briareu's today, so this is a backstop for a CLI that changes
    /// that) would receive Briareu's tool calls and the leader's plans, so the run stops at the
    /// `init` line, before the first model request. Only the first report is checked; the later
    /// ones only settle the servers' states.
    fn check_briareu_server(&mut self, config: &LoadedConfig) {
        if std::mem::replace(&mut self.config_checked, true) {
            return;
        }
        let Some(name) = &self.briareu_server else {
            return;
        };
        let mut named = config
            .mcp_servers
            .iter()
            .filter(|server| &server.name == name);
        let only_ours = matches!(
            (named.next(), named.next()),
            (Some(server), None) if server.origin == McpOrigin::Launch
        );
        if !only_ours {
            self.stop.trigger(
                WorkerFailureReason::ConfigConflict,
                format!(
                    "Your configuration has an MCP server named `{name}`, the name Briareu's own \
                     server uses; rename it, or start a new orchestration with Isolated."
                ),
            );
        }
    }

    /// A deny rule (the user's, the repository's or a managed policy's) hides a tool from the
    /// model without any denial in the stream: the `init` line lists the server connected and the
    /// tool missing. An agent that cannot call Briareu's tools cannot do its job (a leader cannot
    /// plan, a worker cannot ask), so the run stops at `init`, before the first model request.
    /// Judged once, on the first report that has Briareu's own server connected; a pending or
    /// failed server is missing its tools for another reason.
    fn check_briareu_tools(&mut self, config: &LoadedConfig) {
        let Some(tools) = &self.briareu_tools else {
            return;
        };
        if self.tools_judged {
            return;
        }
        let connected = config.mcp_servers.iter().any(|server| {
            server.name == tools.server
                && server.origin == McpOrigin::Launch
                && server.state == McpState::Connected
        });
        if !connected {
            return;
        }
        self.tools_judged = true;
        let hidden: Vec<&str> = tools
            .expected
            .iter()
            .filter(|name| !self.tools_seen.contains(name))
            .map(String::as_str)
            .collect();
        if hidden.is_empty() {
            return;
        }
        let list = hidden
            .iter()
            .map(|name| format!("`{name}`"))
            .collect::<Vec<_>>()
            .join(", ");
        tracing::warn!(role = tools.role, hidden = %hidden.join(", "), "the settings hide Briareu's tools from the agent");
        let message = match tools.source {
            ConfigSource::Mine => format!(
                "Your configuration hides Briareu's tools from this agent: {list}. A deny rule \
                 for `mcp__{server}` or one of its tools does this. Allow `mcp__{server}` in your \
                 settings, or start a new orchestration with Isolated.",
                server = tools.server
            ),
            ConfigSource::Isolated => format!(
                "The settings this agent loads hide Briareu's tools from it: {list}. A deny rule \
                 for `mcp__{server}` or one of its tools in the repository's \
                 `.claude/settings.json`, or in a managed policy, does this; remove it and run \
                 again.",
                server = tools.server
            ),
        };
        self.stop
            .trigger(WorkerFailureReason::BriareuToolsHidden, message);
    }

    /// `blocked` holds the call ids the adapter reports as rejected by the CLI before running: no
    /// hook fired for them, so the missing guard record is expected, not a bypass. The adapter
    /// decides that (it is fail-closed and needs the provider's wire format).
    fn inspect(&mut self, events: &[AgentEvent], blocked: &[String]) {
        // A result that comes with a denial is the guard (or a rule) doing its job.
        let denied: std::collections::HashSet<&str> = events
            .iter()
            .filter_map(|event| match event {
                AgentEvent::PermissionDenied {
                    call_id: Some(call_id),
                    ..
                } => Some(call_id.as_str()),
                _ => None,
            })
            .collect();
        for event in events {
            match event {
                AgentEvent::SessionStarted {
                    cli_version, tools, ..
                } => {
                    self.tools_seen.clone_from(tools);
                    if let Some(version) = cli_version
                        && let Some(floor) = self.floor
                        && crate::adapter::version_is_older(version, floor)
                    {
                        self.stop.trigger(
                            WorkerFailureReason::CliTooOld,
                            format!(
                                "Claude Code {version} is older than {floor}, the oldest version \
                                 Briareu's guard supports; update it and run again"
                            ),
                        );
                    }
                }
                AgentEvent::ConfigLoaded { config } => {
                    self.check_briareu_server(config);
                    self.check_briareu_tools(config);
                    if let Some(observer) = &self.config_observer {
                        observer.config_loaded(config);
                    }
                }
                AgentEvent::Command { call_id, .. } => {
                    self.shell_calls.insert(call_id.clone());
                }
                AgentEvent::ToolCall { call_id, tool, .. }
                    if crate::adapter::claude_code::SUBAGENT_TOOLS.contains(&tool.as_str()) =>
                {
                    self.agent_calls.insert(call_id.clone());
                }
                // A subagent that started for a call the hook did not allow: the hook did not
                // fire (or was refused and ran anyway).
                AgentEvent::Subagent {
                    call_id,
                    status: SubagentStatus::Started,
                    ..
                } if let Some(observer) = &self.agent_observer
                    && observer.bash_result(call_id) != Seen::Allowed =>
                {
                    self.stop.guard_bypassed(call_id, "Agent");
                }
                // The result of a subagent call the hook never saw. A refused call's result is the
                // hook's own error, so only a result that is not an error counts for it.
                AgentEvent::ToolResult {
                    call_id, is_error, ..
                } if self.agent_calls.contains(call_id)
                    && !denied.contains(call_id.as_str())
                    && !blocked.iter().any(|id| id == call_id)
                    && let Some(observer) = &self.agent_observer
                    && match observer.bash_result(call_id) {
                        Seen::Allowed => false,
                        // An error result of a call the hook never saw may be the CLI
                        // rejecting the input before any hook ran; a subagent that really
                        // started is caught by the `Started` arm.
                        Seen::Unseen | Seen::Refused => !is_error,
                    } =>
                {
                    self.stop.guard_bypassed(call_id, "Agent");
                }
                AgentEvent::ToolResult { call_id, .. }
                    if self.shell_calls.contains(call_id)
                        && !denied.contains(call_id.as_str())
                        && !blocked.iter().any(|id| id == call_id)
                        && let Some(observer) = &self.observer
                        && observer.bash_result(call_id) != Seen::Allowed =>
                {
                    self.stop.guard_bypassed(call_id, "Bash");
                }
                AgentEvent::ToolResult {
                    call_id,
                    is_error: true,
                    output,
                    ..
                } if self.shell_calls.contains(call_id) => {
                    if let Some(tmpdir) = &self.sandbox_tmpdir {
                        let text = output.to_lowercase();
                        if text.contains("failed to initialize") && text.contains("bridge sockets")
                        {
                            self.stop.trigger(
                                WorkerFailureReason::SandboxUnavailable,
                                format!(
                                    "Claude Code's sandbox could not start in this worker \
                                     (bridge sockets under `{tmpdir}`)"
                                ),
                            );
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

struct Run {
    adapter: Arc<dyn AgentAdapter>,
    request: LaunchRequest,
    orchestration_id: OrchestrationId,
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
    /// The leader's channels; `None` for a worker (a link given to a worker run is dropped).
    leader: Option<LeaderLink>,
    leftover_commit: bool,
    temp: TempSettings,
    /// Set by the stream readers when the runner itself must stop the worker.
    self_stop: Arc<SelfStop>,
    extras: RunExtras,
    /// Why the repository snapshot could not be written, shared with [`run_worker_with`].
    snapshot_error: Arc<Mutex<Option<String>>>,
    /// Set once the agent process exists.
    spawned: Arc<AtomicBool>,
}

impl Run {
    fn new(ctx: WorkerContext, stop: StopSignal) -> Self {
        let mut request = ctx.request;
        request.working_dir.clone_from(&ctx.worktree);
        let is_leader = request.role == AgentRole::Leader;
        let prior = ctx.leader.as_ref().and_then(|leader| leader.prior);
        let live = if is_leader {
            LiveState::session(request.model.clone(), prior)
        } else {
            LiveState::new(request.model.clone()).with_config_source(request.config_source)
        };
        Self {
            adapter: ctx.adapter,
            request,
            orchestration_id: ctx.orchestration_id,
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
            leader: ctx.leader.filter(|_| is_leader),
            leftover_commit: ctx.leftover_commit && !is_leader,
            temp: ctx.temp,
            self_stop: Arc::new(SelfStop::default()),
            extras: RunExtras::default(),
            snapshot_error: Arc::new(Mutex::new(None)),
            spawned: Arc::new(AtomicBool::new(false)),
        }
    }

    fn is_leader(&self) -> bool {
        self.request.role == AgentRole::Leader
    }

    async fn execute(mut self) -> Result<WorkerOutcome, StoreError> {
        // The conductor inserts a leader row as `starting` (and moves a restarted one there).
        let starting = if self.is_leader() {
            Ok(())
        } else {
            self.link
                .transition(WorkerState::Starting, None, None, WorkerPatch::default())
                .await
        };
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

        if self.is_leader() && self.leader.is_none() {
            let early = Early::new(
                WorkerFailureReason::SpawnFailed,
                "a leader run needs its input channel",
            );
            return self.fail_early(early).await;
        }
        if let Some(early) = self.prepare_launch().await {
            return self.fail_early(early).await;
        }
        // Validates the request before anything is created; the spec is built again below, once
        // the environment and the sandbox lists are known.
        if let Err(error) = self.adapter.launch_spec(&self.request) {
            let early = Early::new(WorkerFailureReason::SpawnFailed, error.to_string());
            return self.fail_early(early).await;
        }
        // The leader works in the orchestration worktree, which the conductor created.
        if !self.is_leader()
            && let Some(early) = self.create_worktree().await
        {
            return self.fail_early(early).await;
        }
        if let Some(outcome) = self.stopped_before_spawn().await? {
            return Ok(outcome);
        }
        // Everything below is removed when this function returns, however it does: after the
        // final transition, because the guards outlive `supervise`.
        let _tmp = match self.prepare_tmp().await {
            Ok(tmp) => tmp,
            Err(early) => return self.fail_early(early).await,
        };
        if let Some(early) = self.prepare_sandbox().await {
            return self.fail_early(early).await;
        }
        let _settings = match self.write_settings().await {
            Ok(file) => file,
            Err(early) => return self.fail_early(early).await,
        };
        let _config = match self.write_mcp_config().await {
            Ok(config) => config,
            Err(early) => return self.fail_early(early).await,
        };
        // Built again now that the environment and the sandbox lists are known.
        let spec = match self.adapter.launch_spec(&self.request) {
            Ok(spec) => spec,
            Err(error) => {
                let early = Early::new(WorkerFailureReason::SpawnFailed, error.to_string());
                return self.fail_early(early).await;
            }
        };

        self.write_repo_snapshot().await;

        let mut guard = match spawn(&spec) {
            Ok(child) => {
                self.spawned.store(true, Ordering::Release);
                ProcessGuard { child, armed: true }
            }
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

    /// Records the repository's refs and `HEAD` in the snapshot file, right before the agent is
    /// spawned (Design 8.2). A failure does not stop the worker: it is remembered, and the check
    /// after the run reports it as `repository_unchecked`.
    async fn write_repo_snapshot(&self) {
        let Some(path) = self.extras.snapshot_path.clone() else {
            return;
        };
        if self.is_leader() {
            return;
        }
        let taken = tokio::time::timeout(
            self.timing.git_timeout,
            self.git.ref_snapshot(&self.repo_root),
        )
        .await;
        let failure = match taken {
            Ok(Ok(snapshot)) => match serde_json::to_string(&snapshot) {
                Ok(json) => write_private_file(&path, &json)
                    .await
                    .map_err(|error| format!("cannot write {}: {error}", path.display())),
                Err(error) => Err(error.to_string()),
            },
            Ok(Err(error)) => Err(error.to_string()),
            Err(_) => Err(format!(
                "git did not finish within {} s",
                self.timing.git_timeout.as_secs()
            )),
        };
        if let Err(message) = failure {
            tracing::warn!(%message, "could not record the repository before the run");
            *self
                .snapshot_error
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(message);
        }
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

    /// The worker's private temporary folder, and `TMPDIR`, `TMP` and `TEMP` pointing at it.
    /// A leader has none.
    async fn prepare_tmp(&mut self) -> Result<Option<WorkerTmp>, Early> {
        if self.is_leader() {
            return Ok(None);
        }
        let sandboxed = self.sandbox_may_apply();
        let settings = self.temp.clone();
        let (orchestration, worker) = (self.orchestration_id, self.link.worker_id);
        let made = tokio::task::spawn_blocking(move || {
            sandbox::prepare_worker_tmp(&settings, &orchestration, &worker, sandboxed)
        })
        .await;
        let tmp = match made {
            Ok(Ok(tmp)) => tmp,
            Ok(Err(error @ sandbox::TmpError::TooLong { .. })) => {
                return Err(Early::new(
                    WorkerFailureReason::SandboxUnavailable,
                    error.to_string(),
                ));
            }
            Ok(Err(error)) => {
                return Err(Early::new(
                    WorkerFailureReason::SpawnFailed,
                    error.to_string(),
                ));
            }
            Err(error) => {
                return Err(Early::new(
                    WorkerFailureReason::SpawnFailed,
                    format!("the task that creates the temporary folder failed: {error}"),
                ));
            }
        };
        let value = tmp.path().display().to_string();
        for name in ["TMPDIR", "TMP", "TEMP"] {
            self.request.env.retain(|(key, _)| key != name);
            self.request.env.push((name.to_owned(), value.clone()));
        }
        Ok(Some(tmp))
    }

    /// The worker may run inside Claude Code's sandbox: Briareu asked for it (bypass permissions),
    /// or the run loads the user's settings, which can enable it. Its temporary folder is then
    /// length-checked for the sandbox's bridge sockets and its stream is watched for their
    /// failure. A leader has no temporary folder of its own.
    fn sandbox_may_apply(&self) -> bool {
        !self.is_leader()
            && (self.request.sandbox.is_some() || self.request.config_source == ConfigSource::Mine)
    }

    /// The sandbox's `denyWrite` list, from what exists in the shared repository now.
    async fn prepare_sandbox(&mut self) -> Option<Early> {
        if self.is_leader() || self.request.sandbox.is_none() {
            return None;
        }
        let list = tokio::time::timeout(
            self.timing.git_timeout,
            sandbox::launch_deny_list(
                &self.git,
                &self.repo_root,
                &self.worktree,
                &self.orchestration_id,
                &self.repo_lock,
            ),
        )
        .await;
        match list {
            Ok(Ok(list)) => {
                if let Some(sandbox) = self.request.sandbox.as_mut() {
                    sandbox.deny_write = list;
                }
                None
            }
            Ok(Err(error)) => Some(Early::new(
                WorkerFailureReason::SpawnFailed,
                format!("cannot build the sandbox's write restrictions: {error}"),
            )),
            Err(_) => Some(Early::new(
                WorkerFailureReason::SpawnFailed,
                format!(
                    "building the sandbox's write restrictions did not finish within {} s",
                    self.timing.git_timeout.as_secs()
                ),
            )),
        }
    }

    /// Writes the settings file of the guard (mode 0600), or nothing for a run without one.
    async fn write_settings(&self) -> Result<Option<McpConfigFile>, Early> {
        let Some(guard) = &self.request.guard else {
            return Ok(None);
        };
        let Some(contents) = self.adapter.settings_file(&self.request) else {
            return Ok(None);
        };
        McpConfigFile::write(&guard.settings_path, &contents)
            .await
            .map(Some)
            .map_err(|error| {
                Early::new(
                    WorkerFailureReason::SpawnFailed,
                    format!(
                        "cannot write the settings file {}: {error}",
                        guard.settings_path.display()
                    ),
                )
            })
    }

    /// Writes the MCP configuration file the request names (mode 0600 in a 0700 directory), or
    /// nothing when the request has no MCP attachment. The returned guard deletes the file.
    async fn write_mcp_config(&self) -> Result<Option<McpConfigFile>, Early> {
        let Some(mcp) = &self.request.mcp else {
            return Ok(None);
        };
        let Some(contents) = self.adapter.mcp_config_file(mcp) else {
            return Err(Early::new(
                WorkerFailureReason::SpawnFailed,
                "the adapter cannot attach an MCP server",
            ));
        };
        McpConfigFile::write(&mcp.config_path, &contents)
            .await
            .map(Some)
            .map_err(|error| {
                Early::new(
                    WorkerFailureReason::SpawnFailed,
                    format!(
                        "cannot write the MCP configuration {}: {error}",
                        mcp.config_path.display()
                    ),
                )
            })
    }

    /// Steps 5 to 10: the process is running.
    async fn supervise(
        &mut self,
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

        // The leader's channels become the state its stdin and stdout tasks share.
        let error_stop = CancellationToken::new();
        let input_close = CancellationToken::new();
        let (turns, input) = match self.leader.take() {
            Some(link) => {
                let turns = Arc::new(Turns {
                    gate: tokio::sync::Mutex::new(TurnGate { idle: false }),
                    stdin_closed: AtomicBool::new(false),
                    link: self.link.clone(),
                    live: Arc::clone(&self.live),
                    signals: link.signals,
                    error: OnceLock::new(),
                    error_stop: error_stop.clone(),
                });
                turns.signal(LeaderSignal::Running);
                (Some(turns), Some(link.input))
            }
            None => (None, None),
        };

        // Step 6 and 7: the brief goes in from its own task so a large brief can never deadlock
        // against a full stdout pipe.
        let stdin = child.stdin().take();
        let stdout = child.stdout().take();
        let stderr = child.stderr().take();
        let mut stdin_task = stdin.map(|stdin| match (spec.stdin, turns.clone(), input) {
            (first, Some(turns), Some(input)) if spec.keep_stdin_open => {
                Task::spawn(forward_input(
                    stdin,
                    first,
                    input,
                    Arc::clone(&self.adapter),
                    turns,
                    input_close.clone(),
                ))
            }
            (Some(brief), ..) => Task::spawn(write_brief(stdin, brief)),
            (None, ..) => Task(None),
        });
        let max = self.timing.max_line_bytes;
        // A worker that may run under Claude Code's sandbox: Briareu's own (bypass permissions) or
        // the user's, which a Mine worker loads.
        let sandboxed = self.sandbox_may_apply();
        let briareu_server = (self.request.config_source == ConfigSource::Mine)
            .then(|| self.request.mcp.as_ref().map(|mcp| mcp.server_name.clone()))
            .flatten();
        let is_leader = self.is_leader();
        let briareu_tools = self.request.mcp.as_ref().and_then(|mcp| {
            let role = if is_leader {
                crate::mcp::auth::CallerRole::Leader
            } else {
                crate::mcp::auth::CallerRole::Worker
            };
            let expected = crate::mcp::tools::tools_for(role)
                .iter()
                .map(|tool| self.adapter.mcp_tool_name(&mcp.server_name, &tool.name))
                .collect::<Option<Vec<_>>>()?;
            Some(BriareuTools {
                server: mcp.server_name.clone(),
                expected,
                role: role.as_str(),
                source: self.request.config_source,
            })
        });
        // The leader is watched for the name clash and the hidden tools only: it has no guard, sandbox or version
        // floor of its own here.
        // The `Agent` hook is configured for every Mine launch, a leader's included.
        let agent_observer = self
            .extras
            .observer
            .clone()
            .filter(|_| self.request.config_source == ConfigSource::Mine);
        let watch = (!is_leader
            || briareu_server.is_some()
            || briareu_tools.is_some()
            || agent_observer.is_some())
        .then(|| StreamWatch {
            stop: Arc::clone(&self.self_stop),
            floor: self.adapter.minimum_version().filter(|_| !is_leader),
            sandbox_tmpdir: sandboxed
                .then(|| {
                    self.request
                        .env
                        .iter()
                        .find(|(name, _)| name == "TMPDIR")
                        .map(|(_, value)| value.clone())
                })
                .flatten(),
            shell_calls: std::collections::HashSet::new(),
            agent_calls: std::collections::HashSet::new(),
            agent_observer,
            observer: self.extras.observer.clone().filter(|_| !is_leader),
            config_observer: self.extras.observer.clone(),
            briareu_server,
            config_checked: false,
            briareu_tools,
            tools_seen: Vec::new(),
            tools_judged: false,
        });
        let startup_error = Arc::new(Mutex::new(None::<String>));
        let mut pipes = Pipes {
            stdout: stdout.map(|pipe| {
                Task::spawn(read_stdout(
                    pipe,
                    self.link.clone(),
                    self.adapter.parser(),
                    Arc::clone(&self.live),
                    turns.clone(),
                    watch,
                    max,
                ))
            }),
            stderr: stderr.map(|pipe| {
                Task::spawn(read_stderr(
                    pipe,
                    self.link.clone(),
                    sandboxed.then(|| Arc::clone(&startup_error)),
                    max,
                ))
            }),
        };

        let waited = tokio::select! {
            biased;
            status = child.wait() => Waited::Exited(status),
            () = self.stop.stopped() => Waited::Stop,
            () = error_stop.cancelled() => Waited::ResultError,
            () = self.self_stop.token.cancelled() => Waited::SelfStop,
        };
        let mut idle_at_stop = false;
        let (status, stop_reason) = match waited {
            Waited::Exited(status) => (status, None),
            Waited::Stop => {
                if let Some(turns) = &turns {
                    idle_at_stop = turns.gate.lock().await.idle;
                }
                (self.stop_process(child, true).await?, self.stop.reason())
            }
            Waited::SelfStop => (self.stop_process(child, false).await?, None),
            Waited::ResultError => {
                // Stdin first, so the agent gets the chance to leave by itself, then the
                // phase 1 stop without a cancel record: nobody asked for a cancel.
                input_close.cancel();
                if let Some(task) = stdin_task.as_mut() {
                    task.join().await;
                }
                (self.stop_process(child, false).await?, None)
            }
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

        // How it ended is known now, before anything is committed: rule 17 depends on it.
        let (mut class, final_patch) = {
            let live = self.live.lock().unwrap_or_else(PoisonError::into_inner);
            let usable = live.session_usable();
            let class = match &turns {
                Some(turns) => classify_leader(
                    turns,
                    stop_reason,
                    exit,
                    live.completed(),
                    usable,
                    idle_at_stop,
                ),
                None => classify_exit(stop_reason, exit, live.completed(), usable),
            };
            (class, live.final_patch())
        };

        // What the runner saw in the stream outranks how the process ended, unless someone
        // asked for the stop first. A sandbox that could not even start prints one stderr line
        // and exits without a session.
        if stop_reason.is_none() {
            let startup = startup_error
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            let found = self.self_stop.failure().cloned().or_else(|| {
                startup
                    .filter(|_| exit.code != Some(0))
                    .map(|line| (WorkerFailureReason::SandboxUnavailable, line))
            });
            if let Some((reason, message)) = found {
                if reason == WorkerFailureReason::GuardBypassed {
                    self.record_guard_bypassed().await?;
                }
                class = ExitClassification {
                    state: WorkerState::Failed,
                    reason: Some(StateReason::Failure(reason)),
                    message: Some(message),
                    hints: failure_hints(reason, false),
                };
            }
        }

        // Step 9 (a leader has no changes of its own: its worktree is the orchestration's).
        if turns.is_none() {
            if self.leftover_commit
                && class.state == WorkerState::Succeeded
                && let Some(failed) = self.commit_leftovers().await?
            {
                class = failed;
            }
            self.record_changed_files().await?;
        }

        // Step 10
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
    ///
    /// `requested` says someone asked for the stop (it is then recorded); the runner's own stop
    /// after a leader's error result is not a request.
    async fn stop_process(
        &self,
        child: &mut Box<dyn ChildWrapper>,
        requested: bool,
    ) -> Result<io::Result<ExitStatus>, StoreError> {
        if requested {
            self.link
                .record(
                    RunnerRecord::CancelRequested,
                    WorkerPatch {
                        cancel_requested_at: Some(unix_millis()),
                        ..WorkerPatch::default()
                    },
                )
                .await?;
        }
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

    /// The `guard_bypassed` entry of a worker the observer stopped (spec 7.4).
    async fn record_guard_bypassed(&self) -> Result<(), StoreError> {
        let Some((tool_use_id, tool)) = self.self_stop.guard_call.get().cloned() else {
            return Ok(());
        };
        self.link
            .apply(ChangeSet {
                orchestration_id: self.orchestration_id,
                entries: vec![NewEntry {
                    worker_id: self.link.worker_id,
                    body: EntryBody::Orchestrator {
                        record: OrchestratorRecord::GuardBypassed { tool_use_id, tool },
                    },
                }],
                changes: Vec::new(),
                ack: None,
            })
            .await
    }

    /// Rule 17: commits what the succeeded worker left uncommitted, records it, and returns the
    /// classification that replaces `succeeded` when git refused (`failed(commit_failed)`).
    async fn commit_leftovers(&self) -> Result<Option<ExitClassification>, StoreError> {
        let failed = |message: String| {
            Ok(Some(ExitClassification {
                state: WorkerState::Failed,
                reason: Some(StateReason::Failure(WorkerFailureReason::CommitFailed)),
                message: Some(message),
                hints: Vec::new(),
            }))
        };
        let committed = {
            let _guard = self.repo_lock.lock().await;
            let commit = self
                .git
                .commit_leftovers(&self.worktree, LEFTOVER_COMMIT_MESSAGE);
            match tokio::time::timeout(self.timing.git_timeout, commit).await {
                Ok(result) => result.map_err(|error| error.to_string()),
                Err(_) => Err(format!(
                    "git did not finish within {} s",
                    self.timing.git_timeout.as_secs()
                )),
            }
        };
        let commit = match committed {
            Ok(Some(commit)) => commit,
            Ok(None) => return Ok(None),
            Err(message) => return failed(message),
        };
        let set = ChangeSet {
            orchestration_id: self.orchestration_id,
            entries: vec![NewEntry {
                worker_id: self.link.worker_id,
                body: EntryBody::Orchestrator {
                    record: OrchestratorRecord::LeftoverCommitted {
                        commit: commit.clone(),
                    },
                },
            }],
            changes: vec![RowChange::PatchWorker(
                self.link.worker_id,
                WorkerPatch {
                    leftover_commit: Some(commit),
                    ..WorkerPatch::default()
                },
            )],
            ack: None,
        };
        self.link.apply(set).await?;
        Ok(None)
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
        let (result_commit, uncommitted) = self.result_state().await;
        let mut patch = WorkerPatch {
            result_commit: result_commit.clone(),
            result_uncommitted: Some(uncommitted),
            ..WorkerPatch::default()
        };
        match result {
            Ok(files) => {
                patch.changed_files = Some(files.clone());
                self.link
                    .record(
                        RunnerRecord::ChangedFiles {
                            files,
                            result_commit,
                            uncommitted,
                        },
                        patch,
                    )
                    .await
            }
            Err(message) => {
                self.link
                    .record(
                        RunnerRecord::ChangedFilesError {
                            message,
                            result_commit,
                            uncommitted,
                        },
                        patch,
                    )
                    .await
            }
        }
    }

    /// Where the worker's result ended: the worktree `HEAD` (after any leftover commit) and
    /// whether the worktree holds changes beyond it. Each is bounded by `git_timeout`; one git
    /// cannot answer is `None` or `false`, never an error, because the diff has fallbacks.
    async fn result_state(&self) -> (Option<String>, bool) {
        let timeout = self.timing.git_timeout;
        let head = tokio::time::timeout(timeout, self.git.head_commit(&self.worktree));
        let dirty = tokio::time::timeout(timeout, self.git.has_uncommitted(&self.worktree));
        let (head, dirty) = tokio::join!(head, dirty);
        (
            head.ok().and_then(Result::ok).flatten(),
            dirty.ok().and_then(Result::ok).unwrap_or(false),
        )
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
    /// A leader's `result` line reported an error.
    ResultError,
    /// The runner found a reason in the stream to end the worker ([`SelfStop`]).
    SelfStop,
}

/// Step 4: the process, in its own process group (Unix) or job object (Windows), killed when
/// dropped, with all three standard streams piped.
fn spawn(spec: &LaunchSpec) -> io::Result<Box<dyn ChildWrapper>> {
    let mut command = CommandWrap::with_new(&spec.program, |command| {
        command
            .args(&spec.args)
            .current_dir(&spec.working_dir)
            .envs(spec.env.iter().map(|(name, value)| (name, value)))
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

/// Whether the leader is between turns, behind the lock that orders its transitions.
struct TurnGate {
    idle: bool,
}

/// What the stdin and stdout tasks of a leader run share (spec 5.4).
struct Turns {
    /// Held across a transition so the decision and the write to the store stay in one order.
    gate: tokio::sync::Mutex<TurnGate>,
    /// Briareu closed stdin (the input channel was dropped) before the process ended.
    stdin_closed: AtomicBool,
    link: StoreLink,
    live: Arc<Mutex<LiveState>>,
    signals: mpsc::UnboundedSender<LeaderSignal>,
    /// The text of the first `result` with `is_error`, set before `error_stop` fires.
    error: OnceLock<Option<String>>,
    error_stop: CancellationToken,
}

impl Turns {
    fn signal(&self, signal: LeaderSignal) {
        // The conductor may have dropped its end (it is shutting down); the run goes on.
        let _ = self.signals.send(signal);
    }

    /// A `result` line was stored: the turn is over.
    async fn turn_ended(&self, result: &RunResult) -> Result<(), StoreError> {
        if result.is_error {
            self.signal(LeaderSignal::TurnEnded { is_error: true });
            // The run is about to stop as failed; no `idle` in between.
            let _ = self.error.set(result.text.clone());
            self.error_stop.cancel();
            return Ok(());
        }
        let mut gate = self.gate.lock().await;
        if !gate.idle {
            match self
                .link
                .transition(WorkerState::Idle, None, None, WorkerPatch::default())
                .await
            {
                Ok(()) => {}
                // Someone else settled the row (a cancel, a shutdown); the stop is on its way.
                Err(StoreError::Rejected(error)) => {
                    tracing::warn!(%error, "the leader could not become idle");
                }
                Err(error) => return Err(error),
            }
            gate.idle = true;
        }
        drop(gate);
        self.signal(LeaderSignal::TurnEnded { is_error: false });
        Ok(())
    }

    /// A line is about to be written: an idle leader starts a turn.
    async fn before_write(&self) -> Result<(), StoreError> {
        let mut gate = self.gate.lock().await;
        if gate.idle {
            let patch = self
                .live
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .begin_turn();
            match self
                .link
                .transition(WorkerState::Running, None, None, patch)
                .await
            {
                Ok(()) => {}
                Err(StoreError::Rejected(error)) => {
                    tracing::warn!(%error, "the leader could not become running");
                }
                Err(error) => return Err(error),
            }
            gate.idle = false;
        }
        Ok(())
    }
}

/// How a leader's run ended, from what the runner saw (spec 5.4, 5.6): a `result` with
/// `is_error` is `failed(result_error)` whatever the exit looked like (the runner stopped the
/// process itself); everything else is [`classify_leader_exit`].
fn classify_leader(
    turns: &Turns,
    stop: Option<StopReason>,
    exit: ExitInfo,
    result: Option<&RunResult>,
    session_usable: bool,
    idle_at_stop: bool,
) -> ExitClassification {
    if stop.is_none()
        && let Some(text) = turns.error.get()
    {
        let reason = WorkerFailureReason::ResultError;
        return ExitClassification {
            state: WorkerState::Failed,
            reason: Some(StateReason::Failure(reason)),
            message: Some(
                text.clone()
                    .filter(|text| !text.trim().is_empty())
                    .unwrap_or_else(|| "the agent reported an error".to_owned()),
            ),
            hints: failure_hints(reason, session_usable),
        };
    }
    let leader = LeaderExit {
        stdin_closed: turns.stdin_closed.load(Ordering::SeqCst),
        idle: idle_at_stop,
    };
    classify_leader_exit(stop, exit, result, session_usable, leader)
}

/// The leader's stdin: the brief line, then the encoded texts of the input channel, until the
/// channel closes (stdin closes with it) or the runner asks to stop writing.
async fn forward_input(
    mut stdin: ChildStdin,
    first: Option<String>,
    mut input: mpsc::Receiver<String>,
    adapter: Arc<dyn AgentAdapter>,
    turns: Arc<Turns>,
    close: CancellationToken,
) {
    if let Some(first) = first
        && !write_all(&mut stdin, first.as_bytes()).await
    {
        return;
    }
    loop {
        let text = tokio::select! {
            biased;
            () = close.cancelled() => None,
            text = input.recv() => text,
        };
        let Some(text) = text else {
            break;
        };
        let Some(mut line) = adapter.encode_input(&text) else {
            tracing::warn!("the adapter has no multi-turn input; a line was dropped");
            continue;
        };
        line.push('\n');
        if turns.before_write().await.is_err() || !write_all(&mut stdin, line.as_bytes()).await {
            return;
        }
        turns.signal(LeaderSignal::InputWritten);
    }
    turns.stdin_closed.store(true, Ordering::SeqCst);
    // Dropping the handle after the shutdown closes the pipe.
    let _ = stdin.shutdown().await;
}

/// Writes all bytes; a broken pipe means the CLI exited, which its exit code explains.
async fn write_all(stdin: &mut ChildStdin, bytes: &[u8]) -> bool {
    match stdin.write_all(bytes).await {
        Ok(()) => true,
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => {
            tracing::debug!("the agent closed stdin");
            false
        }
        Err(error) => {
            tracing::warn!(%error, "writing to the agent failed");
            false
        }
    }
}

/// The MCP configuration file of a run, deleted when dropped.
struct McpConfigFile {
    path: PathBuf,
}

impl McpConfigFile {
    /// Writes `contents` at `path` like [`write_private_file`]. A file left by an earlier run is
    /// replaced, never reused.
    async fn write(path: &Path, contents: &str) -> io::Result<Self> {
        write_private_file(path, contents).await?;
        Ok(Self {
            path: path.to_owned(),
        })
    }
}

/// Writes `contents` at `path`, in a directory only the user can enter, readable by the user
/// alone. A file left by an earlier run is replaced; a failed write leaves nothing behind.
async fn write_private_file(path: &Path, contents: &str) -> io::Result<()> {
    if let Some(dir) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        let mut builder = tokio::fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        builder.mode(0o700);
        builder.create(dir).await?;
        #[cfg(unix)]
        tokio::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).await?;
    }
    match tokio::fs::remove_file(path).await {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let mut options = tokio::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    options.mode(0o600);
    let written = async {
        let mut handle = options.open(path).await?;
        handle.write_all(contents.as_bytes()).await?;
        handle.flush().await
    }
    .await;
    if written.is_err() {
        let _ = tokio::fs::remove_file(path).await;
    }
    written
}

impl Drop for McpConfigFile {
    fn drop(&mut self) {
        match std::fs::remove_file(&self.path) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                tracing::warn!(%error, path = %self.path.display(), "cannot delete the MCP configuration");
            }
        }
    }
}

/// Deletes the MCP configuration and guard settings files (`*.mcp.json`, `*.settings.json`) a
/// crash left in `run_dir`, which the
/// application does at startup. A missing directory is fine. Returns how many were removed.
pub(crate) async fn sweep_mcp_configs(run_dir: &Path) -> io::Result<usize> {
    let mut entries = match tokio::fs::read_dir(run_dir).await {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(error),
    };
    let mut removed = 0;
    while let Some(entry) = entries.next_entry().await? {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.ends_with(".mcp.json") && !name.ends_with(".settings.json") {
            continue;
        }
        match tokio::fs::remove_file(entry.path()).await {
            Ok(()) => removed += 1,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Ok(removed)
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
///
/// A leader's `result` line also ends its turn, once the line is stored (`turns`).
async fn read_stdout<R: AsyncRead + Unpin>(
    pipe: R,
    link: StoreLink,
    mut parser: Box<dyn StreamParser>,
    live: Arc<Mutex<LiveState>>,
    turns: Option<Arc<Turns>>,
    mut watch: Option<StreamWatch>,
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
        let ended_turn = turns.as_ref().and_then(|_| completed_result(&outcome));
        // Looked at after the line is stored, so the line that decides is in the log too.
        // Lines that were not parsed (too long, not UTF-8) never reach the parser, so only an
        // `Events` outcome can carry its block list.
        let (events, blocked) = match (&mut watch, &outcome) {
            (Some(_), LineOutcome::Events(events)) => {
                (events.clone(), parser.pre_execution_blocks().to_vec())
            }
            _ => (Vec::new(), Vec::new()),
        };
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
        if let Some(watch) = &mut watch {
            watch.inspect(&events, &blocked);
        }
        if let (Some(turns), Some(result)) = (&turns, ended_turn)
            && turns.turn_ended(&result).await.is_err()
        {
            tracing::warn!("the store is gone; no longer reading the agent's stdout");
            return;
        }
    }
}

/// The `result` a stdout line carried, if any.
fn completed_result(outcome: &LineOutcome) -> Option<RunResult> {
    match outcome {
        LineOutcome::Events(events) => events.iter().find_map(|event| match event {
            AgentEvent::Completed(result) => Some(result.clone()),
            _ => None,
        }),
        LineOutcome::ParseError(_) => None,
    }
}

/// Reads stderr to end of file: one runner record per line, lossy UTF-8.
///
/// With `startup_error` (a sandboxed worker) the first line that says the sandbox is required but
/// unavailable is kept: that is how Claude Code refuses to start (task 2).
async fn read_stderr<R: AsyncRead + Unpin>(
    pipe: R,
    link: StoreLink,
    startup_error: Option<Arc<Mutex<Option<String>>>>,
    max: usize,
) {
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
        if let Some(slot) = &startup_error
            && text.contains(SANDBOX_REQUIRED_TEXT)
        {
            slot.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get_or_insert_with(|| text.trim().to_owned());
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
