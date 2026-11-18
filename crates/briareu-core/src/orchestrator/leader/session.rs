//! The leader process: launch with a fresh token and MCP configuration per launch, restart with
//! `--resume`, lazy resume of a `dormant` leader and stopping it (spec 5.4, 5.6).
//!
//! The runner owns the leader's transitions after the spawn (`running`, `idle`, the final
//! state). The conductor owns the way in (`starting`, from a stopped state) and tells the runner
//! what to write to the leader's stdin through the input channel.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;

use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use super::prompts::{LeaderBriefInput, LeaderNotice, RestartCause, SubtaskRef, leader_brief};
use super::{Conductor, ConductorCommand, LeaderError, Res};
use crate::adapter::{AgentRole, ConfigSource, GuardAttachment, LaunchRequest, PermissionMode};
use crate::id::InboxId;
use crate::live::SessionTotals;
use crate::log::OrchestratorRecord;
use crate::mcp::auth::Caller;
use crate::orchestrator::dispatch::repo_present;
use crate::orchestrator::guard::WorkerSpec;
use crate::runner::{
    LeaderLink, LeaderSignal, RunExtras, StopSignal, WorkerContext, WorkerOutcome, run_worker,
    run_worker_with,
};
use crate::state::{StateReason, StopReason, WorkerFailureReason, WorkerState};
use crate::store::rows::{InboxPatch, InboxRow, WorkerPatch};
use crate::store::unix_millis;
use crate::store::writer::apply::RowChange;

/// How many messages may wait in the channel to the runner.
const INPUT_CAPACITY: usize = 256;

/// How a launch begins.
#[derive(Debug, Clone)]
pub(super) enum LaunchKind {
    /// The first launch: the leader row is already `starting` and the first message is the
    /// leader brief.
    Fresh,
    /// The leader row is `failed`, `interrupted` or `dormant`. With a cause the first message
    /// is a `restarted` notice (restart, Resume); without one (lazy resume of a dormant
    /// leader, nothing was lost) it is the oldest pending notice.
    Resume { cause: Option<RestartCause> },
}

/// A running leader process, as the conductor sees it.
pub(super) struct Session {
    /// The launch number (`workers.attempt` of the leader row); also the MCP caller's `run`.
    pub(super) run: u32,
    /// The way to the leader's stdin; dropping it closes the stdin (step 11, rule 35).
    pub(super) input: Option<mpsc::Sender<String>>,
    pub(super) stop: StopSignal,
    /// Rows handed to the runner that it has not written yet, in order.
    pub(super) in_flight: VecDeque<InboxId>,
    /// Rows the runner wrote in this run, waiting for the next `result` to settle them.
    pub(super) written: Vec<InboxId>,
    /// A stop was requested: nothing more is delivered.
    pub(super) stopping: bool,
    /// The task that runs the leader and forwards its signals.
    /// Owned so the task has an owner; it ends by itself when the run does.
    _task: JoinHandle<()>,
}

impl Conductor {
    /// Launches the leader process. A failure before the process exists ends the leader
    /// `failed(spawn_failed)`.
    pub(super) async fn launch(&mut self, kind: LaunchKind) -> Res<()> {
        match self.launch_inner(kind).await {
            Ok(()) => Ok(()),
            Err(error) => {
                self.fail_launch(&error).await;
                Err(error)
            }
        }
    }

    async fn fail_launch(&mut self, error: &crate::orchestrator::OrchestratorError) {
        tracing::error!(%error, "the leader could not be launched");
        let result = self
            .inner
            .write_transition(
                self.model.leader.id,
                WorkerState::Failed,
                Some(StateReason::Failure(WorkerFailureReason::SpawnFailed)),
                Some(format!("the leader could not be started: {error}")),
                WorkerPatch {
                    ended_at: Some(unix_millis()),
                    ..WorkerPatch::default()
                },
            )
            .await;
        if let Err(error) = result {
            tracing::warn!(%error, "could not mark the leader failed");
        }
        if let Err(error) = self.refresh().await {
            tracing::warn!(%error, "could not re-read the orchestration");
        }
    }

    async fn launch_inner(&mut self, kind: LaunchKind) -> Res<()> {
        let leader = self.model.leader.clone();
        let orchestration = self.model.orchestration.clone();
        let resuming = matches!(kind, LaunchKind::Resume { .. });
        let run = if resuming {
            leader.attempt + 1
        } else {
            leader.attempt
        };
        let (Some(branch), Some(worktree)) = (
            orchestration.orchestration_branch.clone(),
            orchestration.orchestration_worktree.clone(),
        ) else {
            return Err(LeaderError::NotLeaderOrchestration(self.id).into());
        };

        if resuming {
            self.inner
                .write_transition(
                    leader.id,
                    WorkerState::Starting,
                    None,
                    None,
                    WorkerPatch {
                        attempt: Some(run),
                        ..WorkerPatch::default()
                    },
                )
                .await?;
            self.refresh().await?;
        }

        // The first message of the process.
        let session_id = if resuming {
            leader.session_id.clone()
        } else {
            None
        };
        let (brief, first_row) = match (&session_id, &kind) {
            (Some(_), LaunchKind::Resume { cause: Some(cause) }) => {
                let notice = LeaderNotice::Restarted {
                    cause: cause.clone(),
                    interrupted: self.interrupted_subtasks(),
                };
                let text_seq = self.next_seq();
                let (id, text) = self.insert_delivered(&notice, text_seq, run).await?;
                (text, Some(id))
            }
            (Some(_), LaunchKind::Resume { cause: None }) => {
                let Some((row, resent)) = self.pending_rows(run).into_iter().next() else {
                    return Err(LeaderError::CannotRestart(
                        "there is nothing to tell the leader".to_owned(),
                    )
                    .into());
                };
                let text = self.deliver_as_brief(&row, resent, run).await?;
                (text, Some(row.id))
            }
            (None, _) | (Some(_), LaunchKind::Fresh) => (self.leader_brief_text(), None),
        };

        let config_path = self
            .inner
            .config
            .data_dir
            .join("run")
            .join(format!("{}-{run}.mcp.json", leader.id));
        let (token, attachment) = self
            .inner
            .mcp_attachment(
                Caller::Leader {
                    orchestration_id: self.id,
                    worker_id: leader.id,
                    run,
                },
                config_path,
            )
            .await?;

        // The source chosen at creation, never the current default (rule 18). A Mine leader
        // carries the guard for its subagent gate: the same token authenticates its hooks.
        let config_source = orchestration.leader_config.unwrap_or_default();
        let guard = (config_source == ConfigSource::Mine).then(|| GuardAttachment {
            hook_url: format!(
                "{}/hooks",
                attachment
                    .url
                    .strip_suffix(crate::mcp::PATH)
                    .unwrap_or(&attachment.url)
            ),
            bearer_token: attachment.bearer_token.clone(),
            settings_path: self
                .inner
                .config
                .data_dir
                .join("run")
                .join(format!("{}-{run}.settings.json", leader.id)),
            allow_remotes: orchestration.allow_git_remotes,
        });

        // The Mine leader's `Agent` hook is answered by the guard under the leader's own token:
        // registered for the length of the run, with the observer that hands it the session's
        // plugins. Dropped with the token, before the run's end is announced.
        let registration = guard.as_ref().map(|_| {
            self.inner.guard.register(WorkerSpec {
                orchestration_id: self.id,
                worker_id: leader.id,
                worktree: PathBuf::from(&worktree),
                repo_root: PathBuf::from(&orchestration.repo_path),
                branch: branch.clone(),
                allow_remotes: orchestration.allow_git_remotes,
            })
        });
        let extras = RunExtras {
            observer: registration
                .as_ref()
                .map(|registration| registration.observer()),
            snapshot_path: None,
        };

        let mut request = LaunchRequest::new(brief, &worktree);
        request.config_source = config_source;
        request.guard = guard;
        request.model.clone_from(&leader.model);
        // The adapter ignores the choice for a leader (it has no edit tool), but rejects bypass.
        request.permission_mode = PermissionMode::AcceptEdits;
        request.resume_session_id = session_id.clone();
        request.mcp = Some(attachment);
        request.role = AgentRole::Leader;
        request.multi_turn = true;

        let prior = session_id.as_ref().map(|_| SessionTotals {
            usage: leader.usage,
            cost_usd: leader.cost_usd,
        });
        let (input_tx, input_rx) = mpsc::channel::<String>(INPUT_CAPACITY);
        let (signal_tx, mut signal_rx) = mpsc::unbounded_channel::<LeaderSignal>();
        let context = WorkerContext {
            adapter: Arc::clone(&self.inner.adapter),
            request,
            worker_id: leader.id,
            orchestration_id: self.id,
            repo_root: PathBuf::from(&orchestration.repo_path),
            base_commit: orchestration.base_commit.clone(),
            branch,
            worktree: PathBuf::from(&worktree),
            git: self.inner.git.clone(),
            store: self.inner.tx.clone(),
            repo_lock: Arc::clone(&self.repo_lock),
            timing: self.inner.config.timing,
            started: None,
            leader: Some(LeaderLink {
                input: input_rx,
                signals: signal_tx,
                prior,
            }),
            leftover_commit: false,
            temp: self.inner.temp_settings(),
        };
        let stop = StopSignal::new();
        let task_stop = stop.clone();
        let mailbox = self.mailbox.clone();
        let task = self.inner.runtime.spawn(async move {
            let run_future = async {
                match extras.observer {
                    Some(_) => run_worker_with(context, task_stop, extras).await.outcome,
                    None => run_worker(context, task_stop).await,
                }
            };
            tokio::pin!(run_future);
            let outcome: WorkerOutcome = loop {
                tokio::select! {
                    biased;
                    Some(signal) = signal_rx.recv() => {
                        let _ = mailbox.send(ConductorCommand::Signal { run, signal }).await;
                    }
                    outcome = &mut run_future => break outcome,
                }
            };
            // The run is over: its token stops working before anybody hears about it.
            drop(token);
            drop(registration);
            while let Ok(signal) = signal_rx.try_recv() {
                let _ = mailbox.send(ConductorCommand::Signal { run, signal }).await;
            }
            let _ = mailbox
                .send(ConductorCommand::LeaderEnded { run, outcome })
                .await;
        });
        self.session = Some(Session {
            run,
            input: Some(input_tx),
            stop,
            in_flight: VecDeque::new(),
            written: first_row.into_iter().collect(),
            stopping: false,
            _task: task,
        });
        tracing::info!(run, resuming, "the leader was launched");
        self.deliver_pending().await;
        Ok(())
    }

    fn leader_brief_text(&self) -> String {
        let orchestration = &self.model.orchestration;
        leader_brief(&LeaderBriefInput {
            goal: &orchestration.goal,
            repo_path: &orchestration.repo_path,
            base_commit: &orchestration.base_commit,
            base_ref: orchestration.base_ref.as_deref(),
            orchestration_branch: orchestration.orchestration_branch.as_deref().unwrap_or(""),
            concurrency: orchestration.concurrency,
            allowed_commands: &orchestration.allowed_commands,
            tasks_max: self.inner.config.limits.tasks_max,
        })
    }

    /// Queues `notice` as an inbox row that is delivered right away as the first message of
    /// launch `run`. Returns the row and the text.
    async fn insert_delivered(
        &mut self,
        notice: &LeaderNotice,
        seq: u32,
        run: u32,
    ) -> Res<(InboxId, String)> {
        let now = unix_millis();
        let mut row = self.new_inbox_row(seq, notice);
        row.delivered_at = Some(now);
        row.delivered_run = Some(run);
        let text = notice.render(seq, false);
        let record = OrchestratorRecord::LeaderInput {
            notice_kind: notice.kind().to_owned(),
            inbox_id: row.id,
            text: text.clone(),
        };
        let id = row.id;
        let entry = self.leader_entry(record);
        self.apply(vec![entry], vec![RowChange::InsertInbox(row)])
            .await?;
        Ok((id, text))
    }

    /// Marks an existing row delivered as the first message of launch `run`.
    async fn deliver_as_brief(&mut self, row: &InboxRow, resent: bool, run: u32) -> Res<String> {
        let notice = LeaderNotice::from_json(&row.body)
            .map_err(|error| crate::orchestrator::OrchestratorError::Task(error.to_string()))?;
        let text = notice.render(row.seq, resent);
        let record = OrchestratorRecord::LeaderInput {
            notice_kind: row.kind.clone(),
            inbox_id: row.id,
            text: text.clone(),
        };
        let entry = self.leader_entry(record);
        self.apply(
            vec![entry],
            vec![RowChange::PatchInbox(
                row.id,
                InboxPatch {
                    delivered_at: Some(unix_millis()),
                    delivered_run: Some(run),
                    settled_at: None,
                },
            )],
        )
        .await?;
        Ok(text)
    }

    /// Subtasks of the current plan whose latest attempt was interrupted and not accepted
    /// (rule 38: the leader is told, nothing restarts on its own).
    pub(super) fn interrupted_subtasks(&self) -> Vec<SubtaskRef> {
        self.model
            .tasks
            .iter()
            .filter(|task| task.removed_in_version.is_none() && task.accepted_at.is_none())
            .filter(|task| {
                self.model
                    .workers
                    .iter()
                    .filter(|worker| worker.task_id == Some(task.id))
                    .max_by_key(|worker| worker.attempt)
                    .is_some_and(|worker| worker.state == WorkerState::Interrupted)
            })
            .filter_map(|task| {
                Some(SubtaskRef {
                    reference: task.reference.clone()?,
                    title: task.title.clone(),
                })
            })
            .collect()
    }

    /// Asks the leader process to stop, if one runs. The runner decides the final state from
    /// the reason.
    pub(super) fn stop_leader(&mut self, reason: StopReason) {
        if let Some(session) = &mut self.session {
            session.stop.stop(reason);
            session.stopping = true;
        }
    }

    pub(super) async fn on_signal(&mut self, run: u32, signal: LeaderSignal) {
        let Some(session) = self.session.as_mut().filter(|session| session.run == run) else {
            return;
        };
        match signal {
            LeaderSignal::Running => {}
            LeaderSignal::InputWritten => {
                if let Some(id) = session.in_flight.pop_front() {
                    session.written.push(id);
                }
            }
            LeaderSignal::TurnEnded { is_error } => {
                if !is_error {
                    self.settle_written().await;
                }
            }
        }
        if let Err(error) = self.refresh().await {
            tracing::warn!(%error, "could not re-read the orchestration after a leader signal");
        }
        // The leader is alive (again): a restart reopens the gate of rule 37.
        self.dispatch().await;
    }

    pub(super) async fn on_leader_ended(&mut self, run: u32, outcome: WorkerOutcome) {
        if self
            .session
            .as_ref()
            .is_some_and(|session| session.run == run)
        {
            self.session = None;
        }
        tracing::info!(
            run,
            state = outcome.state.as_str(),
            "the leader process ended"
        );
        if let Err(error) = self.refresh().await {
            tracing::warn!(%error, "could not re-read the orchestration after the leader ended");
        }
    }

    /// Restart leader / Resume (rules 37, 38).
    pub(super) async fn restart_leader(&mut self) -> Res<()> {
        self.model.ensure_open()?;
        let leader = self.model.leader.clone();
        if self.session.is_some() {
            return Err(LeaderError::CannotRestart("the leader is running".to_owned()).into());
        }
        let cause = match leader.state {
            WorkerState::Failed => RestartCause::Failed {
                reason: leader
                    .failure
                    .as_ref()
                    .map_or(WorkerFailureReason::Internal, |failure| failure.reason),
                message: leader.failure.as_ref().and_then(|f| f.message.clone()),
            },
            WorkerState::Interrupted => RestartCause::Interrupted,
            other => {
                return Err(LeaderError::CannotRestart(format!(
                    "the leader is {}",
                    other.as_str()
                ))
                .into());
            }
        };
        let repo = PathBuf::from(&self.model.orchestration.repo_path);
        if !repo_present(&repo).await {
            return Err(LeaderError::RepoMissing.into());
        }
        let branch = self
            .model
            .orchestration
            .orchestration_branch
            .clone()
            .unwrap_or_default();
        match self.inner.git.branch_tip(&repo, &branch).await? {
            None => return Err(LeaderError::OrchestrationBranchMissing(branch).into()),
            Some(tip)
                if Some(tip.as_str()) != self.model.orchestration.orchestration_tip.as_deref() =>
            {
                return Err(LeaderError::OrchestrationBranchChanged(branch).into());
            }
            Some(_) => {}
        }
        self.launch(LaunchKind::Resume { cause: Some(cause) }).await
    }
}
