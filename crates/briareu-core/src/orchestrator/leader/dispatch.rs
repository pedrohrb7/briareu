//! Dispatch and the life of workers (spec 5.2, rules 6, 16, 18, 21, 22, 25, 26, 37).
//!
//! After every change the conductor runs [`Conductor::dispatch`]: while a concurrency slot is
//! free, the first ready subtask in plan order gets a new attempt. The phase 1 claim
//! ([`WorkerSlot`]) and `run_worker` are reused; the conductor owns the run tasks and reacts when
//! one ends ([`Conductor::on_worker_task`]): it closes the worker's question, tells the leader
//! (`worker_succeeded`, `worker_failed`, `worker_cancelled`, `worker_interrupted`) and
//! dispatches again. The dependents of a worker that did not succeed are never ready, because a
//! dependency is only met by an accepted result (rule 21).

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use tokio::sync::oneshot;
use tokio::task;

use super::plan::{PlanBody, PlanField};
use super::prompts::{LeaderNotice, PreviousAttempt, worker_brief};
use super::{Conductor, LeaderError, Res};
use crate::adapter::{self, AgentRole, LaunchRequest};
use crate::event::AgentEvent;
use crate::id::WorkerId;
use crate::log::{EntryBody, OrchestratorRecord, RunnerRecord};
use crate::mcp::auth::Caller;
use crate::mcp::tools::CancelWorkerArgs;
use crate::orchestrator::OrchestratorError;
use crate::orchestrator::dispatch::repo_present;
use crate::orchestrator::guard::WorkerSpec;
use crate::orchestrator::registry::WorkerSlot;
use crate::orchestrator::repo_check::{self, CheckTarget};
use crate::orchestrator::sandbox::sandbox_spec;
use crate::runner::{RunExtras, WorkerContext, WorkerOutcome, run_worker_with};
use crate::slug;
use crate::state::{CancelledBy, StateReason, WorkerFailureReason, WorkerState};
use crate::store::read;
use crate::store::rows::{
    OrchestrationPhase, PermissionMode, TaskRow, WorkerInsert, WorkerPatch, WorkerRow,
};
use crate::store::unix_millis;
use crate::store::writer::apply::RowChange;

use super::tools::ToolFailure;

/// The longest reason the leader gives for cancelling a worker.
const REASON_MAX: usize = crate::mcp::tools::TEXT_MAX;

/// How many stderr entries the `worker_failed` notice quotes at most.
const STDERR_ENTRIES: u32 = 40;

/// Removes a worker from the registry when its run task ends, however it ends (including an
/// abort), so no slot leaks.
struct SlotGuard {
    inner: Arc<crate::orchestrator::Inner>,
    worker_id: WorkerId,
}

impl Drop for SlotGuard {
    fn drop(&mut self) {
        self.inner.registry().remove_worker(self.worker_id);
    }
}

/// What a replan stops (spec 5.3): the active workers of removed and changed subtasks.
#[derive(Debug, Default)]
pub(super) struct ReplanStops {
    pub(super) workers: Vec<WorkerId>,
    pub(super) changes: Vec<RowChange>,
    pub(super) entries: Vec<crate::store::writer::apply::NewEntry>,
}

impl Conductor {
    // ---- the ready set -------------------------------------------------------------------

    /// Starts the ready subtasks while a slot is free. Errors are logged: the next change tries
    /// again.
    pub(super) async fn dispatch(&mut self) {
        if let Err(error) = self.dispatch_ready().await {
            tracing::error!(%error, "dispatch failed");
        }
    }

    /// Rule 37 and the phase: nothing starts while the leader is stopped, or outside a running
    /// plan.
    fn may_dispatch(&self) -> bool {
        !self.halting
            && !self.inner.is_shutting_down()
            && self.model.phase() == OrchestrationPhase::Running
            && matches!(
                self.model.leader.state,
                WorkerState::Starting | WorkerState::Running | WorkerState::Idle
            )
    }

    async fn dispatch_ready(&mut self) -> Res<()> {
        loop {
            if !self.may_dispatch() {
                return Ok(());
            }
            let Some(task) = self.next_ready()? else {
                return Ok(());
            };
            let repo = PathBuf::from(&self.model.orchestration.repo_path);
            if !repo_present(&repo).await || !self.orchestration_branch_intact().await? {
                return Ok(());
            }
            if !self.start_worker(task).await? {
                return Ok(());
            }
        }
    }

    /// The subtasks the pending replan touches (rule 25): changed (besides moving), removed or
    /// run again there. They are not started and their results are not accepted until the user
    /// decides.
    pub(super) fn held_by_pending_plan(&self) -> Res<HashSet<String>> {
        let Some(pending) = self.model.orchestration.pending_plan_version else {
            return Ok(HashSet::new());
        };
        let Some(current) = self.current_body()? else {
            return Ok(HashSet::new());
        };
        let Some(row) = self.model.plans.iter().find(|p| p.version == pending) else {
            return Ok(HashSet::new());
        };
        let proposed = super::plans::body_of(row)?;
        Ok(super::plan::held_refs(&current, &proposed))
    }

    /// The first ready subtask in plan order, when a slot is free (rules 6, 18, 25, 26).
    fn next_ready(&self) -> Res<Option<TaskRow>> {
        let active = self
            .model
            .workers
            .iter()
            .filter(|worker| worker.state.is_active())
            .count();
        if active >= usize::from(self.model.orchestration.concurrency) {
            return Ok(None);
        }
        let held = self.held_by_pending_plan()?;
        let current = self.current_body()?;
        let plan_row = self
            .model
            .orchestration
            .current_plan_version
            .and_then(|version| self.model.plans.iter().find(|p| p.version == version));

        let mut tasks: Vec<&TaskRow> = self
            .model
            .tasks
            .iter()
            .filter(|task| task.removed_in_version.is_none() && task.reference.is_some())
            .collect();
        tasks.sort_by_key(|task| task.position);
        for task in tasks {
            let reference = task.reference.as_deref().unwrap_or_default();
            if task.accepted_at.is_some() || held.contains(reference) {
                continue;
            }
            let dependencies_met = task.depends_on.iter().all(|dependency| {
                self.model
                    .tasks
                    .iter()
                    .any(|t| t.id == *dependency && t.accepted_at.is_some())
            });
            if !dependencies_met {
                continue;
            }
            let runs = match self.model.latest_attempt(task.id) {
                None => true,
                Some(latest) if latest.state.is_active() => false,
                Some(latest) => {
                    // A changed subtask whose worker the replan stopped runs again; any other
                    // ended attempt waits for a replan that marks a rerun (rules 21, 38).
                    let replanned = latest.state == WorkerState::Cancelled
                        && latest.cancel_by == Some(CancelledBy::Replan);
                    let marked = current
                        .as_ref()
                        .and_then(|body| body.subtasks.iter().find(|s| s.reference == reference))
                        .is_some_and(|subtask| subtask.rerun)
                        && plan_row
                            .and_then(|row| row.decided_at)
                            .is_some_and(|decided| latest.created_at < decided);
                    replanned || marked
                }
            };
            if runs {
                return Ok(Some(task.clone()));
            }
        }
        Ok(None)
    }

    /// Rule 16 and the edge case "branch changed by hand": the branch must still be where the
    /// conductor left it, or nothing starts. Reported once per change.
    pub(super) async fn orchestration_branch_intact(&mut self) -> Res<bool> {
        let orchestration = &self.model.orchestration;
        let repo = PathBuf::from(&orchestration.repo_path);
        let branch = orchestration
            .orchestration_branch
            .clone()
            .unwrap_or_default();
        let expected = orchestration.orchestration_tip.clone();
        let actual = self.inner.git.branch_tip(&repo, &branch).await?;
        if actual.is_some() && actual == expected {
            self.branch_alert = false;
            return Ok(true);
        }
        if !self.branch_alert {
            self.branch_alert = true;
            let message = format!(
                "the orchestration branch {branch} is missing or was changed outside Briareu; \
                 no subtask starts and no result is accepted until it is as it was"
            );
            tracing::warn!(%branch, "{message}");
            let entry = self.leader_entry(OrchestratorRecord::DispatchHalted {
                reason: "orchestration_branch_changed".to_owned(),
                message,
            });
            self.apply(vec![entry], Vec::new()).await?;
        }
        Ok(false)
    }

    // ---- starting a worker ---------------------------------------------------------------

    /// Starts a new attempt of `task` from the current tip of the orchestration branch. Returns
    /// `false` when dispatching must stop (shutdown).
    async fn start_worker(&mut self, task: TaskRow) -> Res<bool> {
        let orchestration = self.model.orchestration.clone();
        let Some(tip) = orchestration.orchestration_tip.clone() else {
            return Err(LeaderError::NotLeaderOrchestration(self.id).into());
        };
        let reference = task.reference.clone().unwrap_or_default();
        let previous = self.model.latest_attempt(task.id).cloned();
        let attempt = previous.as_ref().map_or(1, |w| w.attempt + 1);
        let worker_id = WorkerId::new();
        let branch = slug::attempt_branch(&self.id, &task.slug, attempt);
        let worktree =
            slug::attempt_worktree(&self.inner.config.data_dir, &self.id, &task.slug, attempt);
        let previous_branch = previous
            .as_ref()
            .map(|w| slug::attempt_branch(&self.id, &task.slug, w.attempt));
        let rerun = previous_branch
            .as_deref()
            .map(|branch| PreviousAttempt { attempt, branch });
        let brief = worker_brief(&task.brief, rerun.as_ref(), orchestration.allow_git_remotes);

        let config_path = self
            .inner
            .config
            .data_dir
            .join("run")
            .join(format!("{worker_id}-{attempt}.mcp.json"));
        let caller = Caller::Worker {
            orchestration_id: self.id,
            worker_id,
        };
        let (token, attachment) = self.inner.mcp_attachment(caller, config_path).await?;
        // The same token authenticates the worker's hooks (spec 7.2).
        let guard = crate::adapter::GuardAttachment {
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
                .join(format!("{worker_id}-{attempt}.settings.json")),
            allow_remotes: orchestration.allow_git_remotes,
        };

        // The subtask's own model wins; else the workers' model of the orchestration; else the
        // CLI's default.
        let model = task.model.clone().or_else(|| orchestration.model.clone());
        let insert = WorkerInsert {
            id: worker_id,
            orchestration_id: self.id,
            task_id: Some(task.id),
            role: crate::state::WorkerRole::Worker,
            provider: task.provider.clone(),
            model: model.clone(),
            branch: branch.clone(),
            worktree_path: worktree.display().to_string(),
            created_at: unix_millis(),
            attempt,
            base_commit: Some(tip.clone()),
        };
        let entry = super::entry(
            worker_id,
            OrchestratorRecord::WorkerQueued {
                reference,
                attempt,
                base_commit: tip.clone(),
            },
        );
        self.apply(vec![entry], vec![RowChange::InsertWorker(insert)])
            .await?;

        // The phase 1 claim: whoever wins it writes the worker's next transition.
        let slot = Arc::new(WorkerSlot::new(worker_id, self.id));
        {
            let mut registry = self.inner.registry();
            if self.inner.is_shutting_down() {
                drop(registry);
                self.inner
                    .settle_unstarted(worker_id, crate::state::StopReason::Shutdown)
                    .await;
                return Ok(false);
            }
            registry.insert_worker(Arc::clone(&slot));
        }
        if !slot.claim_start() {
            self.inner.registry().remove_worker(worker_id);
            return Ok(false);
        }

        let registration = self.inner.guard.register(WorkerSpec {
            orchestration_id: self.id,
            worker_id,
            worktree: worktree.clone(),
            repo_root: PathBuf::from(&orchestration.repo_path),
            branch: branch.clone(),
            allow_remotes: orchestration.allow_git_remotes,
        });
        let snapshot_path =
            repo_check::snapshot_path(&self.inner.config.data_dir, worker_id, attempt);
        let extras = RunExtras {
            observer: Some(registration.observer()),
            snapshot_path: Some(snapshot_path.clone()),
        };
        let target = CheckTarget {
            orchestration_id: self.id,
            worker_id,
            repo_root: PathBuf::from(&orchestration.repo_path),
            snapshot_path,
            remotes_allowed: orchestration.allow_git_remotes,
            snapshot_error: None,
            spawned: false,
        };
        let check_inner = Arc::clone(&self.inner);

        let mut request = LaunchRequest::new(brief, &worktree);
        // The source stored at creation, never the current default (rule 18).
        request.config_source = orchestration.workers_config;
        request.model = model;
        request.permission_mode = match orchestration.permission_mode {
            PermissionMode::AcceptEdits => adapter::PermissionMode::AcceptEdits,
            PermissionMode::BypassPermissions => adapter::PermissionMode::BypassPermissions,
        };
        request
            .allowed_commands
            .clone_from(&orchestration.allowed_commands);
        request.mcp = Some(attachment);
        request.sandbox = sandbox_spec(&orchestration, orchestration.allow_git_remotes);
        request.guard = Some(guard);
        request.role = AgentRole::Worker;

        let (started, started_rx) = oneshot::channel();
        let context = WorkerContext {
            adapter: Arc::clone(&self.inner.adapter),
            request,
            worker_id,
            orchestration_id: self.id,
            repo_root: PathBuf::from(&orchestration.repo_path),
            base_commit: tip,
            branch,
            worktree,
            git: self.inner.git.clone(),
            store: self.inner.tx.clone(),
            repo_lock: Arc::clone(&self.repo_lock),
            timing: self.inner.config.timing,
            started: Some(started),
            leader: None,
            leftover_commit: true,
            temp: self.inner.temp_settings(),
        };
        let guard = SlotGuard {
            inner: Arc::clone(&self.inner),
            worker_id,
        };
        let stop = slot.stop.clone();
        let handle = self.worker_tasks.spawn_on(
            async move {
                // Both are released when the run ends: the token stops working and the slot
                // leaves the registry.
                let _token = token;
                let _guard = guard;
                let _registration = registration;
                let run = run_worker_with(context, stop, extras).await;
                // After every worker, in both modes (Design 8.2): what the guard and the sandbox
                // did not stop is reported before the leader hears the worker ended.
                check_inner
                    .check_repository(CheckTarget {
                        snapshot_error: run.snapshot_error,
                        spawned: run.spawned,
                        ..target
                    })
                    .await;
                run.outcome
            },
            &self.inner.runtime,
        );
        self.task_workers.insert(handle.id(), worker_id);

        // The next worker only starts after this one's `starting` entry is committed, so the
        // start order in the log is the plan order (rule 8, as in phase 1).
        tokio::select! {
            _ = started_rx => {}
            () = self.halt.cancelled() => {}
        }
        Ok(true)
    }

    // ---- worker endings --------------------------------------------------------------------

    /// A worker run task finished (or failed to).
    pub(super) async fn on_worker_task(
        &mut self,
        joined: Option<Result<(task::Id, WorkerOutcome), task::JoinError>>,
    ) {
        let Some(joined) = joined else { return };
        match joined {
            Ok((id, outcome)) => {
                if let Some(worker_id) = self.task_workers.remove(&id) {
                    self.worker_ended(worker_id, outcome).await;
                }
            }
            Err(error) => {
                let Some(worker_id) = self.task_workers.remove(&error.id()) else {
                    return;
                };
                if !error.is_panic() {
                    return;
                }
                tracing::error!(%error, "a worker task panicked");
                let message = "the worker task panicked".to_owned();
                let _ = self
                    .inner
                    .write_record(
                        worker_id,
                        RunnerRecord::InternalError {
                            message: message.clone(),
                        },
                        WorkerPatch::default(),
                    )
                    .await;
                // Refused (and ignored) when the runner had already recorded an end.
                let _ = self
                    .inner
                    .write_transition(
                        worker_id,
                        WorkerState::Failed,
                        Some(StateReason::Failure(WorkerFailureReason::Internal)),
                        Some(message.clone()),
                        WorkerPatch {
                            ended_at: Some(unix_millis()),
                            ..WorkerPatch::default()
                        },
                    )
                    .await;
                let outcome = WorkerOutcome {
                    state: WorkerState::Failed,
                    reason: Some(StateReason::Failure(WorkerFailureReason::Internal)),
                    message: Some(message),
                };
                self.worker_ended(worker_id, outcome).await;
            }
        }
    }

    /// A worker ended: its wait is over, the leader is told (rules 19, 21, 22) and dispatch runs
    /// again.
    async fn worker_ended(&mut self, worker_id: WorkerId, outcome: WorkerOutcome) {
        if let Err(error) = self.refresh().await {
            tracing::warn!(%error, "could not re-read the orchestration after a worker ended");
        }
        // A question the worker left open is closed, and a worker that still reads `waiting`
        // goes back to `running` so its end can be written.
        self.end_wait(worker_id, "worker_ended").await;
        self.repair_waiting_end(worker_id, &outcome).await;

        if !self.model.is_terminal()
            && let Some(row) = self
                .model
                .workers
                .iter()
                .find(|w| w.id == worker_id)
                .cloned()
            && let Some(task) = self.model.task_of(&row).cloned()
        {
            self.tell_leader_about(&row, &task).await;
        }
        self.after_change().await;
    }

    /// The runner's `succeeded` is refused from `waiting` (the table has no such edge). That
    /// happens when the agent finished while its `ask_leader` call was still open: the wait was
    /// ended above, so the end the runner could not write is written now.
    async fn repair_waiting_end(&mut self, worker_id: WorkerId, outcome: &WorkerOutcome) {
        let still_running = self
            .model
            .workers
            .iter()
            .any(|w| w.id == worker_id && w.state == WorkerState::Running);
        if !still_running || outcome.state != WorkerState::Succeeded {
            return;
        }
        let result = self
            .inner
            .write_transition(
                worker_id,
                WorkerState::Succeeded,
                outcome.reason,
                outcome.message.clone(),
                WorkerPatch {
                    ended_at: Some(unix_millis()),
                    ..WorkerPatch::default()
                },
            )
            .await;
        match result {
            Ok(()) => {
                if let Err(error) = self.refresh().await {
                    tracing::warn!(%error, "could not re-read the orchestration");
                }
            }
            Err(error) => tracing::debug!(%error, "the worker's end was already written"),
        }
    }

    /// Queues the notice for how `row` ended, when the leader needs one.
    async fn tell_leader_about(&mut self, row: &WorkerRow, task: &TaskRow) {
        let subtask = super::Model::subtask_ref(task);
        let attempt = row.attempt;
        let notice = match row.state {
            WorkerState::Succeeded => {
                let (final_message, numstat) = self.result_facts(row).await;
                LeaderNotice::WorkerSucceeded {
                    subtask,
                    attempt,
                    final_message,
                    changed_files: row.changed_files.clone().unwrap_or_default(),
                    numstat,
                    leftover_commit: row.leftover_commit.clone(),
                    denials: row.denials.clone(),
                }
            }
            WorkerState::Failed => {
                let failure = row.failure.clone();
                LeaderNotice::WorkerFailed {
                    subtask,
                    attempt,
                    reason: failure
                        .as_ref()
                        .map_or(WorkerFailureReason::Internal, |f| f.reason),
                    message: failure.and_then(|f| f.message),
                    stderr_tail: self.stderr_tail(row.id).await,
                }
            }
            WorkerState::Cancelled => {
                let by = row.cancel_by.unwrap_or(CancelledBy::User);
                // The leader asked for a replan or the orchestration ended: it knows.
                if matches!(by, CancelledBy::Replan | CancelledBy::Orchestration) {
                    return;
                }
                LeaderNotice::WorkerCancelled {
                    subtask,
                    attempt,
                    by,
                    message: row.cancel_message.clone(),
                }
            }
            WorkerState::Interrupted if !self.halting => {
                LeaderNotice::WorkerInterrupted { subtask, attempt }
            }
            _ => return,
        };
        self.notify_about_worker(row.id, &notice).await;
    }

    /// Queues `notice` with an entry in the log of the worker it is about.
    async fn notify_about_worker(&mut self, worker_id: WorkerId, notice: &LeaderNotice) {
        let row = self.new_inbox_row(self.next_seq(), notice);
        let entry = super::entry(
            worker_id,
            OrchestratorRecord::LeaderNotified {
                notice_kind: notice.kind().to_owned(),
                inbox_id: row.id,
            },
        );
        if let Err(error) = self
            .apply(vec![entry], vec![RowChange::InsertInbox(row)])
            .await
        {
            tracing::error!(%error, "could not queue a notice about a worker");
        }
    }

    /// The final message of a worker and the numstat of its branch against its base. Both are
    /// best effort: a notice without them is still useful.
    pub(super) async fn result_facts(
        &self,
        worker: &WorkerRow,
    ) -> (Option<String>, Vec<crate::git::NumstatEntry>) {
        let final_message = self.final_message(worker.id).await;
        let repo = PathBuf::from(&self.model.orchestration.repo_path);
        let numstat = match &worker.base_commit {
            Some(base) => self
                .inner
                .git
                .numstat(&repo, base, &worker.branch)
                .await
                .unwrap_or_else(|error| {
                    tracing::warn!(%error, worker_id = %worker.id, "could not compute the numstat");
                    Vec::new()
                }),
            None => Vec::new(),
        };
        (final_message, numstat)
    }

    pub(super) async fn final_message(&self, worker_id: WorkerId) -> Option<String> {
        let entries = self
            .inner
            .read(move |conn| read::latest_entries_of_kind(conn, worker_id, "completed", 1))
            .await
            .ok()?;
        entries.into_iter().find_map(|entry| match entry.body {
            EntryBody::Agent {
                event: AgentEvent::Completed(result),
            } => result.text,
            _ => None,
        })
    }

    async fn stderr_tail(&self, worker_id: WorkerId) -> Option<String> {
        let entries = self
            .inner
            .read(move |conn| {
                read::latest_entries_of_kind(conn, worker_id, "stderr", STDERR_ENTRIES)
            })
            .await
            .ok()?;
        let mut lines: Vec<String> = entries
            .into_iter()
            .filter_map(|entry| match entry.body {
                EntryBody::Runner {
                    record: RunnerRecord::Stderr { text },
                } => Some(text),
                _ => None,
            })
            .collect();
        lines.reverse();
        (!lines.is_empty()).then(|| lines.join("\n"))
    }

    // ---- cancelling workers ------------------------------------------------------------------

    /// Writes who cancels `worker_id` and why, then stops it (rules 22, 25, 36).
    async fn cancel_worker_by(
        &mut self,
        worker_id: WorkerId,
        by: CancelledBy,
        message: Option<String>,
    ) -> Res<()> {
        let entry = super::entry(
            worker_id,
            OrchestratorRecord::WorkerCancelRequested {
                by: by.as_str().to_owned(),
                message: message.clone(),
            },
        );
        let patch = WorkerPatch {
            cancel_by: Some(by),
            cancel_message: message,
            cancel_requested_at: Some(unix_millis()),
            ..WorkerPatch::default()
        };
        self.apply(vec![entry], vec![RowChange::PatchWorker(worker_id, patch)])
            .await?;
        self.cancel_workers(&[worker_id]).await;
        Ok(())
    }

    /// `cancel_worker` (rule 22): the leader stops a worker it judges stuck.
    pub(super) async fn leader_cancel_worker(
        &mut self,
        args: CancelWorkerArgs,
    ) -> Result<serde_json::Value, ToolFailure> {
        let reason = args.reason.trim().to_owned();
        if reason.is_empty() {
            return Err(ToolFailure::Refused(
                "give a reason: it is shown on the subtask's card".to_owned(),
            ));
        }
        if reason.chars().count() > REASON_MAX {
            return Err(ToolFailure::Refused("the reason is too long".to_owned()));
        }
        if self.model.is_terminal() {
            return Err(ToolFailure::Refused(format!(
                "the orchestration is {}",
                self.model.phase().as_str()
            )));
        }
        let Some(task) = self.model.task_by_ref(&args.subtask) else {
            return Err(ToolFailure::Refused(format!(
                "`{}` is not a subtask of the current plan",
                args.subtask
            )));
        };
        let Some(worker) = self
            .model
            .latest_attempt(task.id)
            .filter(|w| w.state.is_active())
            .map(|w| w.id)
        else {
            return Err(ToolFailure::Refused(format!(
                "{} has no active worker to cancel",
                args.subtask
            )));
        };
        self.cancel_worker_by(worker, CancelledBy::Leader, Some(reason))
            .await?;
        Ok(serde_json::json!({ "cancelling": true }))
    }

    /// The user cancels one worker of a leader orchestration (open question 6): the leader is
    /// told when it ended.
    pub(super) async fn user_cancel_worker(&mut self, worker_id: WorkerId) -> Res<()> {
        self.model.ensure_open()?;
        let Some(worker) = self.model.workers.iter().find(|w| w.id == worker_id) else {
            return Err(OrchestratorError::WorkerNotFound(worker_id));
        };
        if !worker.state.is_active() {
            return Err(OrchestratorError::Conflict {
                worker_id,
                state: worker.state,
            });
        }
        self.cancel_worker_by(worker_id, CancelledBy::User, None)
            .await
    }

    /// What approving `new` stops (spec 5.3): the active worker of each removed subtask (its
    /// open question is closed as `removed_by_replan`) and of each changed subtask, which runs
    /// again with the new definition once its dependencies are accepted. Nothing is changed
    /// here: the caller adds the changes to its own change set and stops `workers` afterwards.
    pub(super) fn replan_stops(&self, current: &PlanBody, new: &PlanBody) -> ReplanStops {
        use crate::store::rows::{Party, QuestionPatch, QuestionState};

        let diff = super::plan::diff(current, new);
        let removed: HashSet<&str> = diff.removed.iter().map(|s| s.reference.as_str()).collect();
        let mut touched: Vec<&str> = removed.iter().copied().collect();
        touched.extend(
            diff.changed
                .iter()
                .filter(|change| change.fields.iter().any(|f| *f != PlanField::Position))
                .map(|change| change.reference.as_str()),
        );
        touched.sort_unstable();

        let mut stops = ReplanStops::default();
        let now = unix_millis();
        for reference in touched {
            let Some(task) = self.model.tasks.iter().find(|t| {
                t.removed_in_version.is_none() && t.reference.as_deref() == Some(reference)
            }) else {
                continue;
            };
            let Some(worker) = self
                .model
                .latest_attempt(task.id)
                .filter(|w| w.state.is_active())
            else {
                continue;
            };
            stops.changes.push(RowChange::PatchWorker(
                worker.id,
                WorkerPatch {
                    cancel_by: Some(CancelledBy::Replan),
                    cancel_requested_at: Some(now),
                    ..WorkerPatch::default()
                },
            ));
            stops.entries.push(super::entry(
                worker.id,
                OrchestratorRecord::WorkerCancelRequested {
                    by: CancelledBy::Replan.as_str().to_owned(),
                    message: None,
                },
            ));
            if removed.contains(reference)
                && let Some(question) = self.model.questions.iter().find(|q| {
                    q.asked_by_worker_id == worker.id
                        && q.addressed_to == Party::Leader
                        && q.state == QuestionState::Open
                })
            {
                stops.changes.push(RowChange::PatchQuestion(
                    question.id,
                    QuestionPatch {
                        state: Some(QuestionState::Closed),
                        close_reason: Some("removed_by_replan".to_owned()),
                        ..QuestionPatch::default()
                    },
                ));
                stops.entries.push(super::entry(
                    worker.id,
                    OrchestratorRecord::QuestionClosed {
                        question_id: question.id,
                        reason: "removed_by_replan".to_owned(),
                    },
                ));
            }
            stops.workers.push(worker.id);
        }
        stops
    }
}
