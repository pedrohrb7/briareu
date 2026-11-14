//! Review, approval and clean-up (spec 6.5, rules 30 to 35). Nothing here touches the user's
//! folder: approving never merges anything (rule 21); the work reaches the folder through
//! [`super::super::apply`].
//!
//! - `submit_summary` stores the leader's summary with the files changed on the orchestration
//!   branch and moves the phase to `awaiting_review`.
//! - `approve_result` completes the orchestration, closes the leader's stdin (it ends
//!   `succeeded`) and, once the leader process is gone, cleans up in the background: every worker
//!   worktree and branch and the orchestration worktree go, the orchestration branch stays.
//!   Errors do not undo the approval; they are listed in the [`CleanupReport`].
//! - `request_changes` sends the phase back to `planning` and tells the leader.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::prompts::LeaderNotice;
use super::tools::ToolFailure;
use super::{Conductor, ConductorCommand, LeaderError, Model, Res};
use crate::git::Git;
use crate::id::{OrchestrationId, SummaryId};
use crate::log::{BranchFile, ChangedFile, OrchestratorRecord};
use crate::mcp::tools::{SubmitSummaryArgs, VerdictArg};
use crate::orchestrator::{FieldError, Inner, Orchestrator, OrchestratorError};
use crate::state::StopReason;
use crate::store::rows::{
    CheckState, OrchestrationPatch, OrchestrationPhase, SummaryPatch, SummaryRow, SummaryState,
    WorkerRow,
};
use crate::store::unix_millis;
use crate::store::writer::apply::RowChange;

/// The longest feedback, like the other free texts of the user.
const FEEDBACK_MAX: usize = crate::mcp::tools::TEXT_MAX;

// ---------------------------------------------------------------------------------------------
// Types
// ---------------------------------------------------------------------------------------------

/// What one subtask did, in the leader's words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export)]
pub struct SummarySubtask {
    #[serde(rename = "ref")]
    pub reference: String,
    pub title: String,
    pub summary: String,
}

/// The leader's verdict on the result it summarizes (rule 32).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum SummaryVerdict {
    /// The work is done and the checks back it.
    Ready,
    /// It can be merged; the known issues say what is left.
    ReadyWithIssues,
    /// It should not be merged as it is.
    NotReady,
}

/// The body of a review summary (rule 32), stored as JSON in `review_summaries.body`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export)]
pub struct SummaryBody {
    pub subtasks: Vec<SummarySubtask>,
    /// Refs of the checks that back the summary.
    pub checks: Vec<String>,
    pub known_issues: String,
    /// `None` only in a summary stored before the verdict existed.
    #[serde(default)]
    pub verdict: Option<SummaryVerdict>,
    pub recommendation: String,
}

/// One thing the clean-up could not do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export)]
pub struct CleanupError {
    pub target: String,
    pub message: String,
}

/// What the clean-up after an approval did (rule 35), stored in `orchestrations.cleanup`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export)]
pub struct CleanupReport {
    pub removed_worktrees: Vec<String>,
    pub deleted_branches: Vec<String>,
    pub errors: Vec<CleanupError>,
}

/// Where the clean-up after the approval stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum CleanupState {
    #[default]
    Idle,
    /// Approved; waiting for the leader process to end.
    Pending,
    Running,
}

// ---------------------------------------------------------------------------------------------
// Conductor: review
// ---------------------------------------------------------------------------------------------

impl Conductor {
    /// Rule 30 after a plan was approved with nothing left to run: every subtask of the current
    /// plan is accepted, so the review starts.
    pub(super) async fn start_review_if_done(&mut self) {
        let model = &self.model;
        if model.phase() != OrchestrationPhase::Running
            || model.orchestration.pending_plan_version.is_some()
        {
            return;
        }
        let Some(version) = model.orchestration.current_plan_version else {
            return;
        };
        let current: Vec<_> = model
            .tasks
            .iter()
            .filter(|task| task.removed_in_version.is_none())
            .collect();
        if current.is_empty() || current.iter().any(|task| task.accepted_at.is_none()) {
            return;
        }
        let subtasks = current
            .iter()
            .map(|task| Model::subtask_ref(task))
            .collect();
        let mut changes = vec![RowChange::PatchOrchestration(OrchestrationPatch {
            phase: Some(OrchestrationPhase::Reviewing),
            ..OrchestrationPatch::default()
        })];
        changes.extend(self.notice_changes(&[LeaderNotice::AllAccepted {
            plan_version: version,
            subtasks,
        }]));
        let entry = self.leader_entry(OrchestratorRecord::StageChanged {
            phase: OrchestrationPhase::Reviewing.as_str().to_owned(),
        });
        if let Err(error) = self.apply(vec![entry], changes).await {
            tracing::error!(%error, "could not start the review");
        }
    }

    /// `submit_summary` (rule 32).
    pub(super) async fn submit_summary(
        &mut self,
        args: SubmitSummaryArgs,
    ) -> Result<Value, ToolFailure> {
        let refuse = |message: String| Err(ToolFailure::Refused(message));
        if self.model.phase() != OrchestrationPhase::Reviewing {
            return refuse(format!(
                "a summary is submitted when every subtask is accepted and the orchestration is reviewing; it is {}",
                self.model.phase().as_str()
            ));
        }
        if self.check_running() {
            return refuse(
                "a check is running; submit the summary after its results arrive".to_owned(),
            );
        }
        let mut problems = Vec::new();
        let current: Vec<_> = self
            .model
            .tasks
            .iter()
            .filter(|task| task.removed_in_version.is_none())
            .cloned()
            .collect();
        let mut subtasks = Vec::new();
        for (index, entry) in args.subtasks.iter().enumerate() {
            let Some(task) = current
                .iter()
                .find(|task| task.reference.as_deref() == Some(entry.subtask.as_str()))
            else {
                problems.push(format!(
                    "subtasks[{index}]: `{}` is not a subtask of the current plan",
                    entry.subtask
                ));
                continue;
            };
            if subtasks
                .iter()
                .any(|s: &SummarySubtask| s.reference == entry.subtask)
            {
                problems.push(format!(
                    "subtasks[{index}]: `{}` is listed twice",
                    entry.subtask
                ));
                continue;
            }
            subtasks.push(SummarySubtask {
                reference: entry.subtask.clone(),
                title: task.title.clone(),
                summary: entry.summary.clone(),
            });
        }
        for task in &current {
            let reference = task.reference.clone().unwrap_or_default();
            if !args.subtasks.iter().any(|entry| entry.subtask == reference) {
                problems.push(format!("subtask {reference} \"{}\" is missing", task.title));
            }
        }
        for (index, reference) in args.checks.iter().enumerate() {
            match self
                .model
                .checks
                .iter()
                .find(|check| &check.reference == reference)
            {
                None => problems.push(format!("checks[{index}]: unknown check `{reference}`")),
                Some(check) if check.state == CheckState::Running => {
                    problems.push(format!("checks[{index}]: `{reference}` is still running"));
                }
                Some(_) => {}
            }
        }
        if !problems.is_empty() {
            return refuse(format!(
                "The summary was refused. Fix every problem and call submit_summary again: {}",
                problems.join("; ")
            ));
        }
        if !self.orchestration_branch_intact().await? {
            return refuse(
                "the orchestration branch is missing or was changed outside Briareu".to_owned(),
            );
        }
        let orchestration = self.model.orchestration.clone();
        let (Some(branch), Some(tip), Some(version)) = (
            orchestration.orchestration_branch.clone(),
            orchestration.orchestration_tip.clone(),
            orchestration.current_plan_version,
        ) else {
            return refuse("the orchestration has no branch or plan".to_owned());
        };
        let repo = PathBuf::from(&orchestration.repo_path);
        let git = &self.inner.git;
        let changed = git
            .changed_files_between(&repo, &orchestration.base_commit, &branch)
            .await?;
        let counts = git
            .numstat(&repo, &orchestration.base_commit, &branch)
            .await?;
        let changed_files = branch_files(changed, counts);

        let summary_id = SummaryId::new();
        let body = SummaryBody {
            subtasks,
            checks: args.checks,
            known_issues: args.known_issues,
            verdict: Some(args.verdict.into()),
            recommendation: args.recommendation,
        };
        let round = u32::try_from(self.model.summaries.len()).unwrap_or(u32::MAX) + 1;
        let row = SummaryRow {
            id: summary_id,
            orchestration_id: self.id,
            round,
            plan_version: version,
            body: serde_json::to_value(&body)
                .map_err(|e| OrchestratorError::Task(e.to_string()))?,
            changed_files,
            branch_commit: tip,
            state: SummaryState::Pending,
            feedback: None,
            created_at: unix_millis(),
            decided_at: None,
            last_event_id: 0,
        };
        let entries = vec![
            self.leader_entry(OrchestratorRecord::SummarySubmitted { summary_id }),
            self.leader_entry(OrchestratorRecord::StageChanged {
                phase: OrchestrationPhase::AwaitingReview.as_str().to_owned(),
            }),
        ];
        let changes = vec![
            RowChange::InsertSummary(row),
            RowChange::PatchOrchestration(OrchestrationPatch {
                phase: Some(OrchestrationPhase::AwaitingReview),
                ..OrchestrationPatch::default()
            }),
        ];
        self.apply(entries, changes).await?;
        Ok(json!({
            "summary": summary_id.to_string(),
            "status": "submitted; the user's decision will arrive as a message",
        }))
    }

    /// The pending summary `summary_id` of an orchestration awaiting the user's review.
    fn pending_summary(&self, summary_id: SummaryId) -> Result<SummaryRow, LeaderError> {
        let phase = self.model.phase();
        if phase != OrchestrationPhase::AwaitingReview {
            return Err(LeaderError::NotAwaitingReview(phase.as_str()));
        }
        let summary = self
            .model
            .summaries
            .iter()
            .find(|row| row.id == summary_id)
            .ok_or_else(|| LeaderError::SummaryNotFound(summary_id.to_string()))?;
        if summary.state != SummaryState::Pending {
            return Err(LeaderError::SummaryNotPending(summary_id.to_string()));
        }
        Ok(summary.clone())
    }

    /// Rule 33, 35: approve the result. The orchestration is completed, the leader's stdin is
    /// closed and the clean-up starts once the leader process has ended.
    pub(super) async fn approve_result(&mut self, summary_id: SummaryId) -> Res<()> {
        let summary = self.pending_summary(summary_id)?;
        let now = unix_millis();
        let mut changes = vec![
            RowChange::PatchSummary(
                summary.id,
                SummaryPatch {
                    state: Some(SummaryState::Approved),
                    decided_at: Some(now),
                    ..SummaryPatch::default()
                },
            ),
            RowChange::PatchOrchestration(OrchestrationPatch {
                phase: Some(OrchestrationPhase::Completed),
                ..OrchestrationPatch::default()
            }),
        ];
        let mut entries = vec![
            self.leader_entry(OrchestratorRecord::ReviewDecided {
                summary_id,
                approved: true,
                feedback: None,
            }),
            self.leader_entry(OrchestratorRecord::StageChanged {
                phase: OrchestrationPhase::Completed.as_str().to_owned(),
            }),
        ];
        let (closing, closed_entries) = self.close_open_questions("orchestration_ended");
        changes.extend(closing);
        entries.extend(closed_entries);
        self.apply(entries, changes).await?;

        // A check cannot outlive the worktree it runs in.
        self.stop_check(CheckState::Cancelled).await;
        // Dropping the sender closes the leader's stdin: it ends `succeeded` (rule 35).
        if let Some(session) = &mut self.session {
            session.input = None;
            // A leader that ignores the closed stdin must not block the clean-up for ever.
            let run = session.run;
            let grace = self.inner.config.timing.kill_grace;
            let mailbox = self.mailbox.clone();
            self.inner.runtime.spawn(async move {
                tokio::time::sleep(grace).await;
                // The conductor may be gone already: then nothing is left to stop.
                let _ = mailbox.send(ConductorCommand::ApprovalGrace { run }).await;
            });
        }
        self.cleanup = CleanupState::Pending;
        self.maybe_start_cleanup();
        Ok(())
    }

    /// The grace period after the approval ran out: a leader that has not ended is stopped the
    /// usual way (graceful, then forced). It ends `cancelled`; the phase stays `completed`.
    pub(super) fn on_approval_grace(&mut self, run: u32) {
        let running = self
            .session
            .as_ref()
            .is_some_and(|session| session.run == run);
        if !running || self.cleanup != CleanupState::Pending {
            return;
        }
        tracing::warn!(
            orchestration_id = %self.id,
            "the leader did not end after its stdin was closed; stopping it"
        );
        self.stop_leader(StopReason::Cancel);
    }

    /// Rule 33, 34: the user wants changes; the leader proposes a replan.
    pub(super) async fn request_changes(
        &mut self,
        summary_id: SummaryId,
        feedback: String,
    ) -> Res<()> {
        let summary = self.pending_summary(summary_id)?;
        let feedback = feedback.trim().to_owned();
        let problem = if feedback.is_empty() {
            Some("must not be empty")
        } else if feedback.chars().count() > FEEDBACK_MAX {
            Some("is too long")
        } else {
            None
        };
        if let Some(message) = problem {
            return Err(LeaderError::InvalidInput(vec![FieldError {
                field: "feedback".to_owned(),
                message: message.to_owned(),
            }])
            .into());
        }
        let mut changes = vec![
            RowChange::PatchSummary(
                summary.id,
                SummaryPatch {
                    state: Some(SummaryState::ChangesRequested),
                    feedback: Some(feedback.clone()),
                    decided_at: Some(unix_millis()),
                },
            ),
            RowChange::PatchOrchestration(OrchestrationPatch {
                phase: Some(OrchestrationPhase::Planning),
                ..OrchestrationPatch::default()
            }),
        ];
        changes.extend(self.notice_changes(&[LeaderNotice::ChangesRequested {
            round: summary.round,
            feedback: feedback.clone(),
        }]));
        let entries = vec![
            self.leader_entry(OrchestratorRecord::ReviewDecided {
                summary_id,
                approved: false,
                feedback: Some(feedback),
            }),
            self.leader_entry(OrchestratorRecord::StageChanged {
                phase: OrchestrationPhase::Planning.as_str().to_owned(),
            }),
        ];
        self.apply(entries, changes).await?;
        self.after_change().await;
        Ok(())
    }

    // ---- clean-up -------------------------------------------------------------------------

    /// Starts the clean-up when the approval asked for it and the leader process is gone.
    pub(super) fn maybe_start_cleanup(&mut self) {
        if self.cleanup != CleanupState::Pending || self.session.is_some() {
            return;
        }
        self.cleanup = CleanupState::Running;
        let workers: Vec<WorkerRow> = self.model.workers.clone();
        let worktree = self.model.orchestration.orchestration_worktree.clone();
        let repo = PathBuf::from(&self.model.orchestration.repo_path);
        let git = self.inner.git.clone();
        let timeout = self.inner.config.timing.git_timeout;
        let lock = Arc::clone(&self.repo_lock);
        let mailbox = self.mailbox.clone();
        // The task reports back to the conductor, which stays alive until it has.
        self.inner.runtime.spawn(async move {
            let report = {
                let _guard = lock.lock().await;
                cleanup(&git, &repo, &workers, worktree.as_deref(), timeout).await
            };
            let _ = mailbox.send(ConductorCommand::CleanupDone(report)).await;
        });
    }

    /// The clean-up ended: its report is stored (errors do not undo the approval).
    pub(super) async fn on_cleanup_done(&mut self, report: CleanupReport) {
        self.cleanup = CleanupState::Idle;
        let value = serde_json::to_value(&report).unwrap_or_else(|_| json!({}));
        let entry = self.leader_entry(OrchestratorRecord::CleanupFinished {
            report: value.clone(),
        });
        let change = RowChange::PatchOrchestration(OrchestrationPatch {
            cleanup: Some(value),
            ..OrchestrationPatch::default()
        });
        if let Err(error) = self.apply(vec![entry], vec![change]).await {
            tracing::error!(%error, "could not record the clean-up report");
        }
    }
}

/// Removes every worker worktree and branch and the orchestration worktree (rule 35). The
/// orchestration branch stays. Worktrees go first: git refuses to delete a checked-out branch.
async fn cleanup(
    git: &Git,
    repo: &Path,
    workers: &[WorkerRow],
    orchestration_worktree: Option<&str>,
    timeout: std::time::Duration,
) -> CleanupReport {
    let mut report = CleanupReport::default();
    let subtasks: Vec<&WorkerRow> = workers
        .iter()
        .filter(|worker| worker.role == crate::state::WorkerRole::Worker)
        .collect();
    let mut others: Vec<String> = Vec::new();
    for worker in &subtasks {
        if worker.state.is_active() {
            report.errors.push(CleanupError {
                target: worker.branch.clone(),
                message: format!(
                    "the worker is still {}; left in place",
                    worker.state.as_str()
                ),
            });
            continue;
        }
        others.push(worker.worktree_path.clone());
    }
    // The orchestration worktree goes last, after the branches.
    let own = orchestration_worktree.map(str::to_owned);
    for path in others {
        remove_worktree(git, repo, &path, timeout, &mut report).await;
    }
    for worker in &subtasks {
        if worker.state.is_active() {
            continue;
        }
        let branch = &worker.branch;
        match tokio::time::timeout(timeout, git.branch_exists(repo, branch)).await {
            Ok(Ok(false)) => continue,
            Ok(Ok(true)) => {}
            Ok(Err(error)) => {
                report.errors.push(CleanupError {
                    target: branch.clone(),
                    message: error.to_string(),
                });
                continue;
            }
            Err(_) => {
                report.errors.push(CleanupError {
                    target: branch.clone(),
                    message: "git did not answer in time".to_owned(),
                });
                continue;
            }
        }
        match tokio::time::timeout(timeout, git.delete_branch(repo, branch)).await {
            Ok(Ok(())) => report.deleted_branches.push(branch.clone()),
            Ok(Err(error)) => report.errors.push(CleanupError {
                target: branch.clone(),
                message: error.to_string(),
            }),
            Err(_) => report.errors.push(CleanupError {
                target: branch.clone(),
                message: "git did not finish in time".to_owned(),
            }),
        }
    }
    if let Some(path) = own {
        remove_worktree(git, repo, &path, timeout, &mut report).await;
    }
    report
}

async fn remove_worktree(
    git: &Git,
    repo: &Path,
    path: &str,
    timeout: std::time::Duration,
    report: &mut CleanupReport,
) {
    // A worktree that was never created (or is already gone) has nothing to remove.
    if !tokio::fs::try_exists(path).await.unwrap_or(false) {
        return;
    }
    match tokio::time::timeout(timeout, git.remove_worktree(repo, Path::new(path))).await {
        Ok(Ok(())) => report.removed_worktrees.push(path.to_owned()),
        Ok(Err(error)) => report.errors.push(CleanupError {
            target: path.to_owned(),
            message: error.to_string(),
        }),
        Err(_) => report.errors.push(CleanupError {
            target: path.to_owned(),
            message: "git did not finish in time".to_owned(),
        }),
    }
}

// ---------------------------------------------------------------------------------------------
// Startup and the orchestrator's entry points
// ---------------------------------------------------------------------------------------------

impl Inner {
    /// Startup recovery (spec 5.6, rule 35): an approved orchestration whose clean-up never
    /// finished (`cleanup` is still NULL after a crash) gets a conductor that runs it again
    /// and writes the same report. Best effort: a failure is logged.
    pub(in crate::orchestrator) async fn resume_cleanups(self: &Arc<Self>) {
        let ids = match self
            .read(crate::store::read::orchestrations_awaiting_cleanup)
            .await
        {
            Ok(rows) => rows.into_iter().map(|row| row.id).collect::<Vec<_>>(),
            Err(error) => {
                tracing::warn!(%error, "could not look for unfinished clean-ups");
                return;
            }
        };
        for id in ids {
            let resumed = match Model::load(self, id).await {
                Ok(model) => super::spawn_conductor(self, model, super::Start::Cleanup).map(drop),
                Err(error) => Err(error),
            };
            match resumed {
                Ok(()) => tracing::info!(orchestration_id = %id, "resuming an unfinished clean-up"),
                Err(error) => {
                    tracing::warn!(orchestration_id = %id, %error, "could not resume a clean-up");
                }
            }
        }
    }
}

impl Orchestrator {
    /// Approves the pending summary: the orchestration is completed and cleaned up (rules 33,
    /// 35).
    pub(crate) async fn approve_result(&self, id: OrchestrationId, summary: SummaryId) -> Res<()> {
        self.user_command(
            id,
            super::UserCommand::ApproveResult {
                summary_id: summary,
            },
        )
        .await
    }

    /// Asks the leader for changes (rules 33, 34): the phase goes back to `planning`.
    pub(crate) async fn request_changes(
        &self,
        id: OrchestrationId,
        summary: SummaryId,
        feedback: String,
    ) -> Res<()> {
        self.user_command(
            id,
            super::UserCommand::RequestChanges {
                summary_id: summary,
                feedback,
            },
        )
        .await
    }
}

/// The changed files with their line counts. Both lists come from the same two commits with the
/// same rename detection, so a path (the new one, for a rename) is in both; one missing from
/// `counts` keeps no counts.
fn branch_files(
    changed: Vec<ChangedFile>,
    counts: Vec<crate::git::NumstatEntry>,
) -> Vec<BranchFile> {
    let mut counts: std::collections::HashMap<String, (Option<u64>, Option<u64>)> = counts
        .into_iter()
        .map(|entry| (entry.path, (entry.added, entry.removed)))
        .collect();
    changed
        .into_iter()
        .map(|file| {
            let (added, removed) = counts.remove(&file.path).unwrap_or((None, None));
            BranchFile {
                path: file.path,
                status: file.status,
                added,
                removed,
                old_path: file.old_path,
            }
        })
        .collect()
}

impl From<VerdictArg> for SummaryVerdict {
    fn from(verdict: VerdictArg) -> Self {
        match verdict {
            VerdictArg::Ready => Self::Ready,
            VerdictArg::ReadyWithIssues => Self::ReadyWithIssues,
            VerdictArg::NotReady => Self::NotReady,
        }
    }
}
