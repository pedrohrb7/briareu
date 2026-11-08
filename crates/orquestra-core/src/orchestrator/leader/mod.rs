//! The conductor of an orchestration with a leader (phase 2a, spec 5).
//!
//! One tokio task per leader orchestration serializes every decision about it: the leader's tool
//! calls, the user's decisions (approve, reject, answer, message, cancel, restart), the runner's
//! signals about the leader process and the repository watcher's alert. Nothing else writes the
//! orchestration's rows, so an approval and a worker finishing can never race.
//!
//! # Model
//!
//! The conductor keeps an in-memory [`Model`] of its orchestration (rows of the orchestration,
//! its workers, tasks, plan versions, questions, checks and inbox). It is never edited in
//! place: every decision is one [`ChangeSet`](crate::store::writer::apply::ChangeSet) sent to the
//! store's writer, and the model is re-read from the database after the writer acknowledged, so
//! it only ever shows committed state (and picks up what the runner wrote meanwhile, such as the
//! leader's `running` and `idle` transitions).
//!
//! # Files
//!
//! - [`create`]: `create_leader_orchestration` (5.1).
//! - [`session`]: launching the leader process with a fresh token and MCP configuration, restart
//!   with `--resume`, lazy resume of a `dormant` leader, stopping it (5.4, 5.6).
//! - [`inbox`]: notices to the leader - queue, deliver in order, settle on `result`, re-send
//!   after a restart (5.5).
//! - [`plans`]: `propose_plan`, the user's approval with edits, rejection, applying an approved
//!   plan to the task rows (5.3).
//! - [`questions`]: `ask_user`, `ask_leader` (the worker waits for the answer), `answer_worker`,
//!   the user's answers, closing questions.
//! - [`tools`]: routes the MCP tool calls to the handlers and answers them.
//! - [`dispatch`]: the ready set and the worker starts (5.2), worker endings and their notices,
//!   cancelling workers.
//! - [`accept`]: `accept_result` (merge into the orchestration branch, 6.3) and `read_result`.
//! - [`plan`] and [`prompts`]: the pure parts (plan types, validation, diff; the texts).
//!
//! - [`checks`]: allowlist matching and the check runs (6.4).
//! - [`review`]: the summary, approval, requested changes, clean-up and the merge into the user's
//!   branch (6.5, 6.6).

#![cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "phase 2a step 9: the API (step 12) is the first caller of the conductor commands"
    )
)]

mod accept;
mod checks;
mod control;
mod create;
mod dispatch;
mod inbox;
pub(crate) mod plan;
mod plans;
pub(crate) mod prompts;
mod questions;
pub(crate) mod review;
mod session;
#[cfg(all(test, unix))]
mod tests;
mod tools;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;
use tracing::Instrument;

pub(crate) use self::create::NewLeaderOrchestration;
use self::plan::PlanInput;
use self::session::Session;
use super::registry::OrchestrationEntry;
use super::{FieldError, Inner, Orchestrator, OrchestratorError, describe};
use crate::id::{CheckId, InboxId, OrchestrationId, QuestionId, SummaryId, TaskId, WorkerId};
use crate::log::{EntryBody, OrchestratorRecord};
use crate::mcp::ToolCall;
use crate::runner::{LeaderSignal, WorkerOutcome};
use crate::state::{StopReason, WorkerRole, WorkerState};
use crate::store::read;
use crate::store::rows::{
    CheckRow, CheckState, InboxRow, OrchestrationPhase, OrchestrationRow, PlanVersionRow,
    QuestionRow, SummaryRow, TaskRow, WorkerRow,
};
use crate::store::writer::WriteMsg;
use crate::store::writer::apply::{ChangeSet, NewEntry, RowChange};

pub(super) type Res<T> = Result<T, OrchestratorError>;

/// Capacity of a conductor's mailbox (spec 5).
const MAILBOX_CAPACITY: usize = 256;

/// Why a decision about a leader orchestration was refused. These are the user's or the
/// leader's mistakes or a state that moved on, never a bug of the core.
#[derive(Debug, thiserror::Error)]
pub(crate) enum LeaderError {
    #[error("orchestration {0} not found")]
    NotFound(OrchestrationId),
    #[error("orchestration {0} has no leader")]
    NotLeaderOrchestration(OrchestrationId),
    /// The orchestration is completed or cancelled (rules 28a, 36).
    #[error("the orchestration is {0}; nothing more can be done in it")]
    Terminal(&'static str),
    #[error("plan version {0} is not waiting for a decision")]
    PlanNotPending(u32),
    /// A plan broke the rules of spec 5.3.
    #[error("invalid plan: {}", describe(.0))]
    InvalidPlan(Vec<FieldError>),
    #[error("invalid input: {}", describe(.0))]
    InvalidInput(Vec<FieldError>),
    #[error("question {0} not found")]
    QuestionNotFound(String),
    #[error("question {0} is not waiting for the user's answer")]
    QuestionNotOpen(String),
    /// The leader cannot be restarted now (rule 37 and the edge cases of 5.6).
    #[error("the leader cannot be restarted: {0}")]
    CannotRestart(String),
    /// The repository is gone, so the leader cannot be restarted (spec 5.6).
    #[error("the repository is no longer available")]
    RepoMissing,
    /// The orchestration branch was deleted, so the leader cannot be restarted (spec 5.6).
    #[error("the orchestration branch {0} no longer exists")]
    OrchestrationBranchMissing(String),
    /// The orchestration branch moved outside Orquestra, so the leader cannot be restarted.
    #[error("the orchestration branch {0} was changed outside Orquestra")]
    OrchestrationBranchChanged(String),
    /// The leader's CLI cannot be used (rule 3).
    #[error("the leader is unavailable: {0}")]
    Unavailable(String),
    #[error("the orchestration branch {0} already exists")]
    BranchExists(String),
    #[error("the orchestration worktree path already exists: {}", .0.display())]
    PathExists(std::path::PathBuf),
    #[error("cannot start the MCP server: {0}")]
    Mcp(String),
    /// The summary decision needs the phase `awaiting_review` (rule 33).
    #[error("the orchestration is {0}, not waiting for a review")]
    NotAwaitingReview(&'static str),
    #[error("summary {0} not found")]
    SummaryNotFound(String),
    #[error("summary {0} is not waiting for a decision")]
    SummaryNotPending(String),
    /// The merge into the user's branch is not available (rule 39); nothing changed.
    #[error("cannot merge into the user's branch: {0}")]
    MergeBlocked(review::MergeBlocker),
    /// git refused the merge; nothing changed.
    #[error("git refused the merge: {0}")]
    MergeFailed(String),
}

/// What the user asks of a conductor (spec 7 wraps these in step 12).
#[derive(Debug, Clone)]
pub(crate) enum UserCommand {
    /// Approve the pending version, optionally with the user's edited plan (rules 11, 12).
    ApprovePlan {
        version: u32,
        edited: Option<PlanInput>,
    },
    /// Reject the pending version with feedback (rule 12).
    RejectPlan { version: u32, feedback: String },
    /// Answer a question addressed to the user, by ref (rule 28).
    AnswerQuestion { question: String, answer: String },
    /// A free-text message to the leader (rule 28a).
    SendMessage { text: String },
    /// Cancel the orchestration (rule 36).
    Cancel,
    /// Start a failed or interrupted leader again (rules 37, 38).
    RestartLeader,
    /// The user cancels one worker (open question 6): the leader is told.
    CancelWorker { worker_id: WorkerId },
    /// Approve the final summary (rules 33, 35).
    ApproveResult { summary_id: SummaryId },
    /// Ask the leader for changes after its summary (rules 33, 34).
    RequestChanges {
        summary_id: SummaryId,
        feedback: String,
    },
}

/// Everything a conductor reacts to.
#[derive(Debug)]
pub(crate) enum ConductorCommand {
    /// A validated MCP tool call of the leader (or a worker).
    Tool(ToolCall),
    /// A decision of the user, answered when it was written. A message to the leader answers
    /// with the id of its inbox row.
    User(UserCommand, oneshot::Sender<Res<Option<InboxId>>>),
    /// The runner reports on the leader process of launch `run`.
    Signal { run: u32, signal: LeaderSignal },
    /// The leader process of launch `run` ended.
    LeaderEnded { run: u32, outcome: WorkerOutcome },
    /// The repository watcher found the repository gone.
    RepoGone,
    /// The `ask_leader` call of a waiting worker was cancelled (the client cancelled, the run
    /// ended or the server is shutting down), so nobody waits for the answer any more.
    AskCancelled {
        worker_id: WorkerId,
        question_id: QuestionId,
    },
    /// One command of the running check ended (spec 6.4).
    CheckCommandDone {
        check_id: CheckId,
        index: u32,
        result: prompts::CheckCommandResult,
    },
    /// The clean-up after the approval ended (rule 35).
    CleanupDone(review::CleanupReport),
    /// The leader of launch `run` had the grace period to end after the approval closed its
    /// stdin. If it still runs, it is stopped so the clean-up is never blocked.
    ApprovalGrace { run: u32 },
}

/// The conductor's in-memory copy of its orchestration, re-read after every write.
#[derive(Debug, Clone)]
pub(super) struct Model {
    pub(super) orchestration: OrchestrationRow,
    pub(super) leader: WorkerRow,
    /// The subtask workers, in creation order.
    pub(super) workers: Vec<WorkerRow>,
    pub(super) tasks: Vec<TaskRow>,
    pub(super) plans: Vec<PlanVersionRow>,
    pub(super) questions: Vec<QuestionRow>,
    pub(super) checks: Vec<CheckRow>,
    pub(super) inbox: Vec<InboxRow>,
    pub(super) summaries: Vec<SummaryRow>,
}

impl Model {
    /// Reads everything about `id`.
    pub(super) async fn load(inner: &Inner, id: OrchestrationId) -> Res<Self> {
        let rows = inner
            .read(move |conn| {
                Ok((
                    read::orchestration(conn, id)?,
                    read::workers_of(conn, id)?,
                    read::tasks(conn, id)?,
                    read::plan_versions(conn, id)?,
                    read::questions(conn, id)?,
                    read::checks(conn, id)?,
                    read::inbox(conn, id)?,
                    read::summaries(conn, id)?,
                ))
            })
            .await?;
        let (orchestration, workers, tasks, plans, questions, checks, inbox, summaries) = rows;
        let orchestration = orchestration.ok_or(LeaderError::NotFound(id))?;
        let (leaders, workers): (Vec<_>, Vec<_>) = workers
            .into_iter()
            .partition(|worker| worker.role == WorkerRole::Leader);
        let leader = leaders
            .into_iter()
            .next()
            .ok_or(LeaderError::NotLeaderOrchestration(id))?;
        Ok(Self {
            orchestration,
            leader,
            workers,
            tasks,
            plans,
            questions,
            checks,
            inbox,
            summaries,
        })
    }

    pub(super) fn phase(&self) -> OrchestrationPhase {
        self.orchestration
            .phase
            .unwrap_or(OrchestrationPhase::Planning)
    }

    pub(super) fn is_terminal(&self) -> bool {
        self.phase().is_terminal()
    }

    /// The refusal for a decision that needs a live orchestration.
    pub(super) fn ensure_open(&self) -> Result<(), LeaderError> {
        if self.is_terminal() {
            Err(LeaderError::Terminal(self.phase().as_str()))
        } else {
            Ok(())
        }
    }

    /// The task with this ref in the current plan (not removed).
    pub(super) fn task_by_ref(&self, reference: &str) -> Option<&TaskRow> {
        self.tasks
            .iter()
            .find(|t| t.removed_in_version.is_none() && t.reference.as_deref() == Some(reference))
    }

    /// The newest attempt of a task.
    pub(super) fn latest_attempt(&self, task: TaskId) -> Option<&WorkerRow> {
        self.workers
            .iter()
            .filter(|w| w.task_id == Some(task))
            .max_by_key(|w| w.attempt)
    }

    /// The task a worker runs.
    pub(super) fn task_of(&self, worker: &WorkerRow) -> Option<&TaskRow> {
        self.tasks.iter().find(|t| Some(t.id) == worker.task_id)
    }

    /// A subtask as a notice names it.
    pub(super) fn subtask_ref(task: &TaskRow) -> prompts::SubtaskRef {
        prompts::SubtaskRef {
            reference: task.reference.clone().unwrap_or_default(),
            title: task.title.clone(),
        }
    }

    /// Whether any subtask worker or check is still active.
    pub(super) fn has_active_work(&self) -> bool {
        self.workers.iter().any(|worker| worker.state.is_active())
            || self
                .checks
                .iter()
                .any(|check| check.state == CheckState::Running)
    }
}

/// The task of one leader orchestration.
pub(super) struct Conductor {
    inner: Arc<Inner>,
    id: OrchestrationId,
    /// The mailbox's own sender, for the tasks the conductor spawns.
    mailbox: mpsc::Sender<ConductorCommand>,
    rx: mpsc::Receiver<ConductorCommand>,
    halt: CancellationToken,
    repo_lock: Arc<tokio::sync::Mutex<()>>,
    model: Model,
    /// The leader process, while one runs.
    session: Option<Session>,
    /// Shutdown began: no new work, the leader is being stopped.
    halting: bool,
    /// The worker runs this conductor started; it ends when they all have.
    worker_tasks: JoinSet<WorkerOutcome>,
    /// Which worker each task of `worker_tasks` runs.
    task_workers: HashMap<tokio::task::Id, WorkerId>,
    /// The `ask_leader` calls that wait for an answer, by worker.
    asks: HashMap<WorkerId, questions::PendingAsk>,
    /// Dispatch stopped because the orchestration branch moved (reported once per change).
    branch_alert: bool,
    /// The check being run, if any (one at a time, rule 31).
    check: Option<checks::RunningCheck>,
    /// The clean-up after the approval.
    cleanup: review::CleanupState,
}

/// What a conductor does first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Start {
    /// The leader row was just inserted `starting`: launch it with the leader brief.
    LaunchLeader,
    /// Loaded lazily (after a restart): wait for a command.
    Idle,
    /// Startup recovery: the orchestration was approved but a crash left its clean-up
    /// unfinished (`cleanup` is still NULL), so the clean-up runs again.
    Cleanup,
}

/// Removes the orchestration from the registry when its conductor ends, however it ends.
struct EndGuard {
    inner: Arc<Inner>,
    id: OrchestrationId,
}

impl Drop for EndGuard {
    fn drop(&mut self) {
        let entry = self.inner.registry().remove_orchestration(self.id);
        if let Some(entry) = entry {
            // The watcher stops on `done`; its handle is detached.
            entry.done.cancel();
        }
    }
}

/// Registers a conductor for `model` and spawns its task and repository watcher. Returns its
/// mailbox.
pub(super) fn spawn_conductor(
    inner: &Arc<Inner>,
    model: Model,
    start: Start,
) -> Res<mpsc::Sender<ConductorCommand>> {
    let id = model.orchestration.id;
    let repo_root = std::path::PathBuf::from(&model.orchestration.repo_path);
    let (tx, rx) = mpsc::channel(MAILBOX_CAPACITY);
    let halt = CancellationToken::new();
    let done = CancellationToken::new();

    let repo_lock = {
        let mut registry = inner.registry();
        // Checked under the registry lock: `begin_shutdown` flips the flag first and then walks
        // the registry, so either it sees this entry or we see the flag.
        if inner.is_shutting_down() {
            registry.prune_repo_lock(&repo_root);
            return Err(OrchestratorError::ShutDown);
        }
        registry.insert_orchestration(
            id,
            OrchestrationEntry {
                repo_root: repo_root.clone(),
                halt: halt.clone(),
                done: done.clone(),
                dispatcher: None,
                watcher: None,
                commands: Some(tx.clone()),
                conductor: None,
            },
            &[],
        )
    };

    let conductor = Conductor {
        inner: Arc::clone(inner),
        id,
        mailbox: tx.clone(),
        rx,
        halt: halt.clone(),
        repo_lock,
        model,
        session: None,
        halting: false,
        worker_tasks: JoinSet::new(),
        task_workers: HashMap::new(),
        asks: HashMap::new(),
        branch_alert: false,
        check: None,
        cleanup: review::CleanupState::Idle,
    };
    let span = tracing::info_span!("conductor", orchestration_id = %id);
    let task = inner.runtime.spawn(conductor.run(start).instrument(span));
    let watcher = inner.runtime.spawn(watch_repository(
        Arc::clone(inner),
        id,
        repo_root,
        tx.clone(),
        halt,
        done,
    ));
    if let Some(entry) = inner.registry().entry_mut(id) {
        entry.conductor = Some(task);
        entry.watcher = Some(watcher);
    }
    Ok(tx)
}

/// The repository watcher of a leader orchestration (spec 5.6): like the phase 1 watcher it stops
/// the workers when the repository vanishes, and it also tells the conductor, which stops the
/// leader (`failed(repo_missing)`). It keeps watching, so the alert repeats if the repository
/// comes back and vanishes again.
async fn watch_repository(
    inner: Arc<Inner>,
    id: OrchestrationId,
    repo_root: std::path::PathBuf,
    mailbox: mpsc::Sender<ConductorCommand>,
    halt: CancellationToken,
    done: CancellationToken,
) {
    let interval: Duration = inner.config.watcher_interval;
    let mut reported = false;
    loop {
        tokio::select! {
            () = done.cancelled() => return,
            () = halt.cancelled() => return,
            () = tokio::time::sleep(interval) => {}
        }
        if super::dispatch::repo_present(&repo_root).await {
            reported = false;
            continue;
        }
        if reported {
            continue;
        }
        reported = true;
        tracing::warn!(orchestration_id = %id, repo = %repo_root.display(), "the repository is gone; stopping the leader and its workers");
        let slots = inner.registry().slots_of(id);
        for slot in slots {
            slot.stop.stop(StopReason::RepoMissing);
        }
        if mailbox.send(ConductorCommand::RepoGone).await.is_err() {
            return;
        }
    }
}

impl Conductor {
    async fn run(mut self, start: Start) {
        let _end = EndGuard {
            inner: Arc::clone(&self.inner),
            id: self.id,
        };
        match start {
            Start::LaunchLeader => {
                // A failure marks the leader failed inside; nothing more to do here.
                let _ = self.launch(session::LaunchKind::Fresh).await;
            }
            Start::Cleanup => {
                self.cleanup = review::CleanupState::Pending;
                self.maybe_start_cleanup();
            }
            Start::Idle => {}
        }
        let halt = self.halt.clone();
        loop {
            if self.finished() {
                break;
            }
            tokio::select! {
                biased;
                () = halt.cancelled(), if !self.halting => self.begin_halt().await,
                joined = self.worker_tasks.join_next_with_id(), if !self.worker_tasks.is_empty() => {
                    self.on_worker_task(joined).await;
                }
                command = self.rx.recv() => match command {
                    Some(command) => self.handle(command).await,
                    None => break,
                },
            }
            self.maybe_start_cleanup();
        }
        tracing::debug!("the conductor ended");
    }

    /// Done when nothing is left to do for the orchestration: stopping (or over) with no leader
    /// process and no active work.
    fn finished(&self) -> bool {
        self.session.is_none()
            && self.worker_tasks.is_empty()
            && self.check.is_none()
            && self.cleanup == review::CleanupState::Idle
            && (self.halting || self.model.is_terminal())
            && !self.model.has_active_work()
    }

    async fn handle(&mut self, command: ConductorCommand) {
        match command {
            ConductorCommand::Tool(call) => self.handle_tool(call).await,
            ConductorCommand::User(command, reply) => {
                let result = self.handle_user(command).await;
                if let Err(error) = &result {
                    tracing::debug!(%error, "a user command was refused");
                }
                // The caller may have given up.
                let _ = reply.send(result);
            }
            ConductorCommand::Signal { run, signal } => self.on_signal(run, signal).await,
            ConductorCommand::LeaderEnded { run, outcome } => {
                self.on_leader_ended(run, outcome).await;
            }
            ConductorCommand::RepoGone => self.on_repo_gone(),
            ConductorCommand::AskCancelled {
                worker_id,
                question_id,
            } => self.on_ask_cancelled(worker_id, question_id).await,
            ConductorCommand::CheckCommandDone {
                check_id,
                index,
                result,
            } => self.on_check_command(check_id, index, result).await,
            ConductorCommand::CleanupDone(report) => self.on_cleanup_done(report).await,
            ConductorCommand::ApprovalGrace { run } => self.on_approval_grace(run),
        }
    }

    async fn handle_user(&mut self, command: UserCommand) -> Res<Option<InboxId>> {
        self.refresh().await?;
        let done = match command {
            UserCommand::ApprovePlan { version, edited } => {
                self.approve_plan(version, edited).await
            }
            UserCommand::RejectPlan { version, feedback } => {
                self.reject_plan(version, feedback).await
            }
            UserCommand::AnswerQuestion { question, answer } => {
                self.answer_question(&question, answer).await
            }
            UserCommand::SendMessage { text } => {
                return self.send_message(text).await.map(Some);
            }
            UserCommand::Cancel => self.cancel_orchestration().await,
            UserCommand::RestartLeader => self.restart_leader().await,
            UserCommand::CancelWorker { worker_id } => self.user_cancel_worker(worker_id).await,
            UserCommand::ApproveResult { summary_id } => self.approve_result(summary_id).await,
            UserCommand::RequestChanges {
                summary_id,
                feedback,
            } => self.request_changes(summary_id, feedback).await,
        };
        done.map(|()| None)
    }

    /// Re-reads the model from the database (committed state only).
    pub(super) async fn refresh(&mut self) -> Res<()> {
        self.model = Model::load(&self.inner, self.id).await?;
        // The runner writes the final state before the task that ran it reports the end, so
        // the row can show the end first: the process is gone, and its late reports are stale.
        if self.session.is_some()
            && !matches!(
                self.model.leader.state,
                WorkerState::Starting | WorkerState::Running | WorkerState::Idle
            )
        {
            self.session = None;
        }
        Ok(())
    }

    /// Applies a change set and, once the writer acknowledged, refreshes the model. Returns the
    /// id of the set's last entry.
    pub(super) async fn apply(
        &mut self,
        entries: Vec<NewEntry>,
        changes: Vec<RowChange>,
    ) -> Res<u64> {
        let (ack, answer) = oneshot::channel();
        self.inner
            .send(WriteMsg::Apply(ChangeSet {
                orchestration_id: self.id,
                entries,
                changes,
                ack: Some(ack),
            }))
            .await?;
        let last = answer.await.map_err(|_| OrchestratorError::ShutDown)??;
        self.refresh().await?;
        Ok(last)
    }

    /// An orchestrator record in the leader's log (orchestration-level).
    pub(super) fn leader_entry(&self, record: OrchestratorRecord) -> NewEntry {
        entry(self.model.leader.id, record)
    }

    /// What follows every change that may unblock the leader or the workers.
    pub(super) async fn after_change(&mut self) {
        self.start_review_if_done().await;
        if !self.resume_if_dormant().await {
            self.deliver_pending().await;
        }
        self.dispatch().await;
    }

    /// Shutdown (spec 5.6): an idle leader with nothing else active is suspended (`dormant`),
    /// any other is interrupted.
    async fn begin_halt(&mut self) {
        self.halting = true;
        if let Err(error) = self.refresh().await {
            tracing::warn!(%error, "could not re-read the orchestration before shutting down");
        }
        let suspend = self.model.leader.state == WorkerState::Idle && !self.model.has_active_work();
        let reason = if suspend {
            StopReason::Suspend
        } else {
            StopReason::Shutdown
        };
        self.stop_check(CheckState::Interrupted).await;
        self.stop_leader(reason);
    }

    fn on_repo_gone(&mut self) {
        self.stop_leader(StopReason::RepoMissing);
    }
}

/// A log entry holding an orchestrator record.
pub(super) fn entry(worker_id: WorkerId, record: OrchestratorRecord) -> NewEntry {
    NewEntry {
        worker_id,
        body: EntryBody::Orchestrator { record },
    }
}

impl Orchestrator {
    /// Approves plan version `version` (rules 11, 12), with the user's edited plan when given.
    /// The edit becomes a new version approved in the same step. Answers
    /// [`LeaderError::PlanNotPending`] when the version is no longer waiting.
    pub(crate) async fn approve_plan(
        &self,
        id: OrchestrationId,
        version: u32,
        edited: Option<PlanInput>,
    ) -> Res<()> {
        self.user_command(id, UserCommand::ApprovePlan { version, edited })
            .await
    }

    /// Rejects the pending plan with feedback for the leader (rule 12).
    pub(crate) async fn reject_plan(
        &self,
        id: OrchestrationId,
        version: u32,
        feedback: String,
    ) -> Res<()> {
        self.user_command(id, UserCommand::RejectPlan { version, feedback })
            .await
    }

    /// Answers the question `question` (a ref like `q2`) addressed to the user (rule 28).
    pub(crate) async fn answer_question(
        &self,
        id: OrchestrationId,
        question: String,
        answer: String,
    ) -> Res<()> {
        self.user_command(id, UserCommand::AnswerQuestion { question, answer })
            .await
    }

    /// Sends the leader a free-text message (rule 28a). It waits while the leader is stopped.
    pub(crate) async fn send_leader_message(
        &self,
        id: OrchestrationId,
        text: String,
    ) -> Res<InboxId> {
        self.user_command_reply(id, UserCommand::SendMessage { text })
            .await?
            .ok_or_else(|| OrchestratorError::Task("the message has no inbox row".to_owned()))
    }

    /// Cancels the orchestration (rule 36): the leader and every worker stop, branches and
    /// worktrees stay.
    pub(crate) async fn cancel_orchestration(&self, id: OrchestrationId) -> Res<()> {
        self.user_command(id, UserCommand::Cancel).await
    }

    /// Starts a failed or interrupted leader again with its session (rules 37, 38).
    pub(crate) async fn restart_leader(&self, id: OrchestrationId) -> Res<()> {
        self.user_command(id, UserCommand::RestartLeader).await
    }

    /// Sends a user command to the orchestration's conductor (created lazily after a restart)
    /// and waits for the answer.
    pub(in crate::orchestrator) async fn user_command(
        &self,
        id: OrchestrationId,
        command: UserCommand,
    ) -> Res<()> {
        self.user_command_reply(id, command).await.map(drop)
    }

    /// [`Orchestrator::user_command`] with the id of the inbox row the command created, if any.
    async fn user_command_reply(
        &self,
        id: OrchestrationId,
        command: UserCommand,
    ) -> Res<Option<InboxId>> {
        let inner = &self.inner;
        inner.ensure_running()?;
        // A conductor that ends between the lookup and the send is replaced once.
        for _ in 0..2 {
            let mailbox = inner.conductor(id).await?;
            let (reply, answer) = oneshot::channel();
            if mailbox
                .send(ConductorCommand::User(command.clone(), reply))
                .await
                .is_err()
            {
                continue;
            }
            // A conductor that ended with the command still in its mailbox drops the reply:
            // the command was never handled, so the next conductor (or the refusal of a
            // finished orchestration) answers it.
            match answer.await {
                Ok(result) => return result,
                Err(_) if inner.is_shutting_down() => return Err(OrchestratorError::ShutDown),
                Err(_) => {}
            }
        }
        Err(OrchestratorError::ShutDown)
    }
}

impl Inner {
    /// The mailbox of the conductor of `id`, creating the conductor from the database when none
    /// runs (after a restart). Refuses an unknown, manual or finished orchestration.
    pub(super) async fn conductor(
        self: &Arc<Self>,
        id: OrchestrationId,
    ) -> Res<mpsc::Sender<ConductorCommand>> {
        if let Some(mailbox) = self.registry().commands_of(id) {
            return Ok(mailbox);
        }
        let _gate = self.conductor_gate.lock().await;
        if let Some(mailbox) = self.registry().commands_of(id) {
            return Ok(mailbox);
        }
        let model = Model::load(self, id).await?;
        model.ensure_open()?;
        spawn_conductor(self, model, Start::Idle)
    }

    /// Issues a token for `caller` and the attachment of its launch, starting the MCP server on
    /// first use (spec 4).
    pub(super) async fn mcp_attachment(
        self: &Arc<Self>,
        caller: crate::mcp::auth::Caller,
        config_path: std::path::PathBuf,
    ) -> Res<(crate::mcp::auth::RunToken, crate::adapter::McpAttachment)> {
        let mut slot = self.mcp.lock().await;
        if slot.is_none() {
            let sink = Arc::new(ConductorSink {
                inner: Arc::downgrade(self),
            });
            let config = crate::mcp::McpConfig {
                limits: crate::mcp::tools::ArgLimits {
                    plan: self.config.limits,
                    ..crate::mcp::tools::ArgLimits::default()
                },
                ..crate::mcp::McpConfig::default()
            };
            let server = crate::mcp::McpServer::start(sink, config)
                .await
                .map_err(|error| LeaderError::Mcp(error.to_string()))?;
            *slot = Some(server);
        }
        let Some(server) = slot.as_ref() else {
            return Err(LeaderError::Mcp("the MCP server is not running".to_owned()).into());
        };
        let token = server
            .issue(caller)
            .map_err(|error| LeaderError::Mcp(error.to_string()))?;
        let attachment = server.attachment(&token, config_path);
        Ok((token, attachment))
    }
}

/// Hands the MCP server's tool calls to the conductor of the caller's orchestration.
struct ConductorSink {
    inner: std::sync::Weak<Inner>,
}

impl crate::mcp::ToolSink for ConductorSink {
    fn deliver(&self, call: ToolCall) -> crate::mcp::Delivery<'_> {
        Box::pin(async move {
            let inner = self.inner.upgrade().ok_or(crate::mcp::NoConductor)?;
            let mailbox = inner
                .registry()
                .commands_of(call.caller.orchestration_id())
                .ok_or(crate::mcp::NoConductor)?;
            mailbox
                .send(ConductorCommand::Tool(call))
                .await
                .map_err(|_| crate::mcp::NoConductor)
        })
    }
}

/// Per-ref lookups the handlers share.
impl Model {
    /// The highest number among refs like `q3`, `s12`, `c2` (`prefix` is the letter).
    pub(super) fn highest_ref<'a>(prefix: char, refs: impl Iterator<Item = &'a str>) -> u64 {
        refs.filter_map(|r| r.strip_prefix(prefix)?.parse::<u64>().ok())
            .max()
            .unwrap_or(0)
    }
}
