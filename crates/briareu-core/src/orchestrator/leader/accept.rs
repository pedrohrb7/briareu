//! `read_result` and `accept_result` (spec 6.3, rules 15, 19, 20, 29, 30).
//!
//! Accepting merges the worker's branch into the orchestration branch, in the orchestration
//! worktree, under the repository lock. A conflict is aborted by git (branch and worktree as
//! before) and reported with the files; any other merge failure is a refusal with git's message.

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{Value, json};

use super::Conductor;
use super::prompts::LeaderNotice;
use super::tools::ToolFailure;
use crate::git::MergeOutcome;
use crate::log::{ChangedFile, OrchestratorRecord};
use crate::mcp::tools::{AcceptResultArgs, ReadResultArgs};
use crate::state::WorkerState;
use crate::store::rows::{
    CheckState, OrchestrationPatch, OrchestrationPhase, TaskPatch, TaskRow, WorkerRow,
};
use crate::store::unix_millis;
use crate::store::writer::apply::RowChange;

/// The longest diff `read_result` returns for one file.
const DIFF_MAX_BYTES: usize = 50_000;

impl Conductor {
    /// The subtask and its newest attempt, for tools that name a subtask.
    fn subtask_and_attempt(&self, reference: &str) -> Result<(TaskRow, WorkerRow), ToolFailure> {
        let Some(task) = self.model.task_by_ref(reference) else {
            return Err(ToolFailure::Refused(format!(
                "`{reference}` is not a subtask of the current plan"
            )));
        };
        let Some(worker) = self.model.latest_attempt(task.id) else {
            return Err(ToolFailure::Refused(format!(
                "{reference} has not started, so there is no result"
            )));
        };
        Ok((task.clone(), worker.clone()))
    }

    /// `read_result` (rule 19): the summary of the newest ended attempt, or one file's diff.
    pub(super) async fn read_result(&mut self, args: ReadResultArgs) -> Result<Value, ToolFailure> {
        let (task, worker) = self.subtask_and_attempt(&args.subtask)?;
        if worker.state.is_active() {
            return Err(ToolFailure::Refused(format!(
                "the worker of {} is still {}; read its result once it has ended",
                args.subtask,
                worker.state.as_str()
            )));
        }
        let repo = PathBuf::from(&self.model.orchestration.repo_path);
        if let Some(path) = args.path {
            let Some(base) = worker.base_commit.as_deref() else {
                return Err(ToolFailure::Refused(
                    "this attempt has no base commit".to_owned(),
                ));
            };
            // A renamed file is asked for by its new path; the diff also needs the old one.
            let old_path = old_path_of(worker.changed_files.as_deref(), &path);
            let diff = self
                .inner
                .git
                .file_diff(&repo, base, &worker.branch, &path, old_path, DIFF_MAX_BYTES)
                .await
                .map_err(|error| ToolFailure::Refused(format!("cannot read the diff: {error}")))?;
            return Ok(json!({
                "subtask": args.subtask,
                "attempt": worker.attempt,
                "path": path,
                "diff": diff.text,
                "truncated": diff.truncated,
            }));
        }
        let (final_message, numstat) = self.result_facts(&worker).await;
        let denials: Vec<Value> = worker
            .denials
            .iter()
            .map(|d| json!({ "tool": d.tool, "summary": d.summary }))
            .collect();
        Ok(json!({
            "subtask": args.subtask,
            "title": task.title,
            "attempt": worker.attempt,
            "state": worker.state.as_str(),
            "accepted": task.accepted_at.is_some(),
            "final_message": final_message,
            "changed_files": worker.changed_files.clone().unwrap_or_default(),
            "numstat": numstat,
            "leftover_commit": worker.leftover_commit,
            "denials": denials,
        }))
    }

    /// `accept_result` (rules 19, 20).
    pub(super) async fn accept_result(
        &mut self,
        args: AcceptResultArgs,
    ) -> Result<Value, ToolFailure> {
        let refuse = |message: String| Err(ToolFailure::Refused(message));
        if self.model.phase() != OrchestrationPhase::Running {
            return refuse(format!(
                "results are accepted while the plan runs; the orchestration is {}",
                self.model.phase().as_str()
            ));
        }
        let (task, worker) = self.subtask_and_attempt(&args.subtask)?;
        if task.accepted_at.is_some() {
            return refuse(format!("{} is already accepted", args.subtask));
        }
        if worker.state != WorkerState::Succeeded {
            return refuse(format!(
                "the latest attempt of {} is {}; only a succeeded result can be accepted",
                args.subtask,
                worker.state.as_str()
            ));
        }
        if self.held_by_pending_plan()?.contains(&args.subtask) {
            return refuse(format!(
                "{} is touched by the replan that waits for the user; wait for the decision",
                args.subtask
            ));
        }
        if self
            .model
            .checks
            .iter()
            .any(|c| c.state == CheckState::Running)
        {
            return refuse("a check is running; accept after its results arrive".to_owned());
        }
        if !self.orchestration_branch_intact().await? {
            let branch = self
                .model
                .orchestration
                .orchestration_branch
                .clone()
                .unwrap_or_default();
            return refuse(format!(
                "the orchestration branch {branch} is missing or was changed outside Briareu"
            ));
        }
        let repo = PathBuf::from(&self.model.orchestration.repo_path);
        let Some(base) = worker.base_commit.clone() else {
            return refuse("this attempt has no base commit".to_owned());
        };
        let Some(worktree) = self.model.orchestration.orchestration_worktree.clone() else {
            return refuse("the orchestration has no worktree".to_owned());
        };
        let git_timeout = self.inner.config.timing.git_timeout;
        let git = self.inner.git.clone();

        let lock = Arc::clone(&self.repo_lock);
        let _guard = lock.lock().await;
        if git.branch_tip(&repo, &worker.branch).await?.is_none() {
            return refuse(format!("the branch {} no longer exists", worker.branch));
        }
        let ahead = git.commits_ahead(&repo, &base, &worker.branch).await?;
        let mut changes = Vec::new();
        let mut merge_commit = None;
        if ahead > 0 {
            let message = format!(
                "Briareu: accept {} {} (attempt {})",
                args.subtask, task.title, worker.attempt
            );
            let merge = tokio::time::timeout(
                git_timeout,
                git.merge_branch(std::path::Path::new(&worktree), &worker.branch, &message),
            )
            .await;
            let outcome = match merge {
                Ok(Ok(outcome)) => outcome,
                Ok(Err(error)) => {
                    return refuse(format!(
                        "the merge was refused and nothing changed: {error}"
                    ));
                }
                Err(_) => {
                    return refuse(format!(
                        "git did not finish the merge within {} s",
                        git_timeout.as_secs()
                    ));
                }
            };
            match outcome {
                MergeOutcome::Conflicts { files } => {
                    let entry = super::entry(
                        worker.id,
                        OrchestratorRecord::MergeConflict {
                            files: files.clone(),
                        },
                    );
                    let patch = TaskPatch {
                        conflict: Some(Some(
                            json!({ "worker_id": worker.id.to_string(), "files": files }),
                        )),
                        ..TaskPatch::default()
                    };
                    self.apply(vec![entry], vec![RowChange::PatchTask(task.id, patch)])
                        .await?;
                    return Ok(json!({ "conflict": true, "files": files }));
                }
                MergeOutcome::Merged { tip } => {
                    changes.push(RowChange::PatchOrchestration(OrchestrationPatch {
                        orchestration_tip: Some(tip.clone()),
                        ..OrchestrationPatch::default()
                    }));
                    merge_commit = Some(tip);
                }
            }
        }

        let mut entries = vec![super::entry(
            worker.id,
            OrchestratorRecord::ResultAccepted {
                commit: merge_commit.clone(),
            },
        )];
        changes.push(RowChange::PatchTask(
            task.id,
            TaskPatch {
                accepted_worker_id: Some(worker.id),
                accepted_at: Some(unix_millis()),
                accept_commit: merge_commit.clone(),
                conflict: Some(None),
                ..TaskPatch::default()
            },
        ));
        // Rule 30: the last acceptance starts the review.
        let remaining =
            self.model.tasks.iter().any(|t| {
                t.removed_in_version.is_none() && t.id != task.id && t.accepted_at.is_none()
            });
        if !remaining && let Some(version) = self.model.orchestration.current_plan_version {
            changes.push(RowChange::PatchOrchestration(OrchestrationPatch {
                phase: Some(OrchestrationPhase::Reviewing),
                ..OrchestrationPatch::default()
            }));
            entries.push(self.leader_entry(OrchestratorRecord::StageChanged {
                phase: OrchestrationPhase::Reviewing.as_str().to_owned(),
            }));
            let subtasks = self
                .model
                .tasks
                .iter()
                .filter(|t| t.removed_in_version.is_none())
                .map(super::Model::subtask_ref)
                .collect();
            changes.extend(self.notice_changes(&[LeaderNotice::AllAccepted {
                plan_version: version,
                subtasks,
            }]));
        }
        self.apply(entries, changes).await?;
        Ok(match merge_commit {
            Some(commit) => json!({ "merged": true, "commit": commit }),
            None => json!({ "merged": false, "reason": "no changes" }),
        })
    }
}

/// The path a changed file had before, when the recorded list says it was renamed to `path`.
pub(super) fn old_path_of<'a>(files: Option<&'a [ChangedFile]>, path: &str) -> Option<&'a str> {
    files?
        .iter()
        .find(|file| file.path == path)
        .and_then(|file| file.old_path.as_deref())
}
