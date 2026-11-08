//! Plans and replans (spec 5.3, rules 8 to 13, 23 to 25): the leader's proposal, the user's
//! approval (with edits) or rejection, and what an approved plan writes to the task rows.
//!
//! Approving records everything step 10's dispatch needs in one change set: the plan version's
//! status, the task rows (new, changed, removed), `current_plan_version`, the phase and the
//! `plan_approved` notice. Starting workers, and cancelling the active worker of a changed or
//! removed subtask, is the seam in [`dispatch`](super::dispatch).

use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

use super::plan::{
    self, CurrentPlan, DEFAULT_PROVIDER, PlanBody, PlanContext, PlanInput, PlanSubtaskInput,
    Progress, ensure_approvable,
};
use super::prompts::{LeaderNotice, PlanOutline};
use super::tools::ToolFailure;
use super::{Conductor, LeaderError, Res};
use crate::id::TaskId;
use crate::log::OrchestratorRecord;
use crate::mcp::tools::ProposePlanArgs;
use crate::orchestrator::OrchestratorError;
use crate::slug;
use crate::state::WorkerState;
use crate::store::rows::{
    OrchestrationPatch, OrchestrationPhase, Party, PlanStatus, PlanVersionPatch, PlanVersionRow,
    TaskPatch, TaskRow,
};
use crate::store::unix_millis;
use crate::store::writer::apply::RowChange;

/// The longest feedback a rejection carries.
const FEEDBACK_MAX: usize = 20_000;

pub(super) fn body_of(row: &PlanVersionRow) -> Res<PlanBody> {
    PlanBody::from_json(&row.plan).map_err(|error| {
        OrchestratorError::Task(format!(
            "plan version {} cannot be read: {error}",
            row.version
        ))
    })
}

impl Conductor {
    /// The approved plan, if any.
    pub(super) fn current_body(&self) -> Res<Option<PlanBody>> {
        let Some(version) = self.model.orchestration.current_plan_version else {
            return Ok(None);
        };
        self.model
            .plans
            .iter()
            .find(|row| row.version == version)
            .map(body_of)
            .transpose()
    }

    /// The approved plan with how far each subtask got, for the replan rules.
    fn current_plan(&self) -> Res<Option<CurrentPlan>> {
        let Some(plan) = self.current_body()? else {
            return Ok(None);
        };
        let mut progress = HashMap::new();
        for subtask in &plan.subtasks {
            let Some(task) = self
                .model
                .tasks
                .iter()
                .find(|task| task.reference.as_deref() == Some(&subtask.reference))
            else {
                continue;
            };
            let latest = self
                .model
                .workers
                .iter()
                .filter(|worker| worker.task_id == Some(task.id))
                .max_by_key(|worker| worker.attempt);
            let state = if task.accepted_at.is_some() {
                Progress::Accepted
            } else if latest.is_some_and(|worker| {
                worker.state.is_final(crate::state::WorkerRole::Worker)
                    || worker.state == WorkerState::Interrupted
            }) {
                Progress::EndedUnaccepted
            } else {
                Progress::NotEnded
            };
            progress.insert(subtask.reference.clone(), state);
        }
        Ok(Some(CurrentPlan { plan, progress }))
    }

    /// Every subtask ref the orchestration ever assigned.
    fn used_refs(&self) -> Vec<String> {
        let mut refs: Vec<String> = self
            .model
            .tasks
            .iter()
            .filter_map(|task| task.reference.clone())
            .collect();
        for row in &self.model.plans {
            if let Ok(body) = body_of(row) {
                refs.extend(body.subtasks.into_iter().map(|s| s.reference));
            }
        }
        refs
    }

    fn next_plan_version(&self) -> u32 {
        self.model
            .plans
            .iter()
            .map(|p| p.version)
            .max()
            .unwrap_or(0)
            + 1
    }

    /// `propose_plan` (rules 9, 10, 23, 25): a valid plan becomes a pending version.
    pub(super) async fn propose_plan(
        &mut self,
        args: ProposePlanArgs,
    ) -> Result<Value, ToolFailure> {
        let phase = self.model.phase();
        if matches!(
            phase,
            OrchestrationPhase::AwaitingReview
                | OrchestrationPhase::Completed
                | OrchestrationPhase::Cancelled
        ) {
            return Err(ToolFailure::Refused(format!(
                "a plan cannot be proposed while the orchestration is {}",
                phase.as_str()
            )));
        }
        if let Some(pending) = self.model.orchestration.pending_plan_version {
            return Err(ToolFailure::Refused(format!(
                "plan version {pending} is still waiting for the user's decision; wait for the \
                 message that tells you what they decided"
            )));
        }
        let current = self.current_plan()?;
        let known: Vec<String> = current
            .as_ref()
            .map(|c| {
                c.plan
                    .subtasks
                    .iter()
                    .map(|s| s.reference.clone())
                    .collect()
            })
            .unwrap_or_default();
        let input = PlanInput {
            subtasks: args
                .subtasks
                .into_iter()
                .map(|s| PlanSubtaskInput {
                    key: s.key,
                    title: s.title,
                    brief: s.brief,
                    provider: s.provider,
                    model: s.model,
                    depends_on: s.depends_on,
                    rerun: s.rerun,
                })
                .collect(),
        };
        let validated = {
            let limits = self.inner.config.limits;
            let available = |provider: &str| provider == DEFAULT_PROVIDER;
            let context = PlanContext {
                limits: &limits,
                provider_available: &available,
                current: current.as_ref(),
                known_refs: &known,
            };
            plan::validate(&input, Some(&args.rationale), &context)
        };
        let valid = match validated {
            Ok(valid) => valid,
            Err(errors) => {
                let message = format!(
                    "The plan was refused and nothing was stored. Fix every problem and call \
                     propose_plan again: {}",
                    errors
                        .iter()
                        .map(|e| format!("{}: {}", e.field, e.message))
                        .collect::<Vec<_>>()
                        .join("; ")
                );
                let entry = self.leader_entry(OrchestratorRecord::PlanRefused { errors });
                self.apply(vec![entry], Vec::new()).await?;
                return Err(ToolFailure::Logged(message));
            }
        };
        let assigned = plan::assign_refs(&valid, &self.used_refs());
        let version = self.next_plan_version();
        let row = PlanVersionRow {
            orchestration_id: self.id,
            version,
            author: Party::Leader,
            based_on: self.model.orchestration.current_plan_version,
            edits_version: None,
            rationale: valid.rationale.clone().unwrap_or_default(),
            plan: assigned.body.to_json(),
            status: PlanStatus::Pending,
            feedback: None,
            created_at: unix_millis(),
            decided_at: None,
            last_event_id: 0,
        };
        let entry = self.leader_entry(OrchestratorRecord::PlanProposed {
            version,
            replan: current.is_some(),
        });
        self.apply(
            vec![entry],
            vec![
                RowChange::InsertPlanVersion(row),
                RowChange::PatchOrchestration(OrchestrationPatch {
                    pending_plan_version: Some(Some(version)),
                    ..OrchestrationPatch::default()
                }),
            ],
        )
        .await?;
        Ok(json!({
            "version": version,
            "refs": assigned.refs,
            "status": "submitted; the user's decision will arrive as a message",
        }))
    }

    fn pending_plan(&self, version: u32) -> Result<&PlanVersionRow, LeaderError> {
        self.model
            .plans
            .iter()
            .find(|row| row.version == version && row.status == PlanStatus::Pending)
            .filter(|_| self.model.orchestration.pending_plan_version == Some(version))
            .ok_or(LeaderError::PlanNotPending(version))
    }

    /// Rules 11 to 13: approve the pending version, or the user's edit of it, and record
    /// everything the dispatch needs.
    pub(super) async fn approve_plan(
        &mut self,
        version: u32,
        edited: Option<PlanInput>,
    ) -> Res<()> {
        self.model.ensure_open()?;
        let pending = self.pending_plan(version)?.clone();
        let pending_body = body_of(&pending)?;
        let current = self.current_plan()?;
        let now = unix_millis();

        let mut changes = Vec::new();
        let mut entries = Vec::new();
        let (approved_version, body, edited_by_user) = if let Some(input) = edited {
            let mut known: Vec<String> = current
                .as_ref()
                .map(|c| {
                    c.plan
                        .subtasks
                        .iter()
                        .map(|s| s.reference.clone())
                        .collect()
                })
                .unwrap_or_default();
            known.extend(pending_body.subtasks.iter().map(|s| s.reference.clone()));
            let limits = self.inner.config.limits;
            let available = |provider: &str| provider == DEFAULT_PROVIDER;
            let context = PlanContext {
                limits: &limits,
                provider_available: &available,
                current: current.as_ref(),
                known_refs: &known,
            };
            let valid = plan::validate(&input, None, &context).map_err(LeaderError::InvalidPlan)?;
            let assigned = plan::assign_refs(&valid, &self.used_refs());
            ensure_approvable(&assigned.body).map_err(LeaderError::InvalidPlan)?;
            let new_version = self.next_plan_version();
            changes.push(RowChange::InsertPlanVersion(PlanVersionRow {
                orchestration_id: self.id,
                version: new_version,
                author: Party::User,
                based_on: pending.based_on,
                edits_version: Some(version),
                rationale: String::new(),
                plan: assigned.body.to_json(),
                status: PlanStatus::Approved,
                feedback: None,
                created_at: now,
                decided_at: Some(now),
                last_event_id: 0,
            }));
            changes.push(RowChange::PatchPlanVersion(
                self.id,
                version,
                PlanVersionPatch {
                    status: Some(PlanStatus::Edited),
                    decided_at: Some(now),
                    ..PlanVersionPatch::default()
                },
            ));
            entries.push(self.leader_entry(OrchestratorRecord::PlanEdited {
                version: new_version,
                from_version: version,
            }));
            (new_version, assigned.body, true)
        } else {
            ensure_approvable(&pending_body).map_err(LeaderError::InvalidPlan)?;
            changes.push(RowChange::PatchPlanVersion(
                self.id,
                version,
                PlanVersionPatch {
                    status: Some(PlanStatus::Approved),
                    decided_at: Some(now),
                    ..PlanVersionPatch::default()
                },
            ));
            (version, pending_body, false)
        };
        entries.push(self.leader_entry(OrchestratorRecord::PlanApproved {
            version: approved_version,
            feedback: None,
        }));

        changes.extend(self.task_changes(approved_version, &body));
        // Spec 5.3: the workers of removed and changed subtasks are cancelled by the replan.
        let stops = current
            .as_ref()
            .map(|c| self.replan_stops(&c.plan, &body))
            .unwrap_or_default();
        changes.extend(stops.changes);
        entries.extend(stops.entries);
        let phase_changes = self.model.phase() != OrchestrationPhase::Running;
        changes.push(RowChange::PatchOrchestration(OrchestrationPatch {
            phase: phase_changes.then_some(OrchestrationPhase::Running),
            current_plan_version: Some(approved_version),
            pending_plan_version: Some(None),
            ..OrchestrationPatch::default()
        }));
        if phase_changes {
            entries.push(self.leader_entry(OrchestratorRecord::StageChanged {
                phase: OrchestrationPhase::Running.as_str().to_owned(),
            }));
        }
        let notice = LeaderNotice::PlanApproved {
            version: approved_version,
            edited_by_user,
            plan: PlanOutline::of(&body),
            diff: current.as_ref().map(|c| plan::diff(&c.plan, &body)),
        };
        changes.extend(self.notice_changes(&[notice]));

        self.apply(entries, changes).await?;
        self.cancel_workers(&stops.workers).await;
        self.after_change().await;
        Ok(())
    }

    /// Rule 12: reject the pending version; the leader gets the feedback and proposes again.
    pub(super) async fn reject_plan(&mut self, version: u32, feedback: String) -> Res<()> {
        self.model.ensure_open()?;
        self.pending_plan(version)?;
        let feedback = feedback.trim().to_owned();
        let problem = if feedback.is_empty() {
            Some("must not be empty")
        } else if feedback.chars().count() > FEEDBACK_MAX {
            Some("is too long")
        } else {
            None
        };
        if let Some(message) = problem {
            return Err(
                LeaderError::InvalidInput(vec![crate::orchestrator::FieldError {
                    field: "feedback".to_owned(),
                    message: message.to_owned(),
                }])
                .into(),
            );
        }
        let mut changes = vec![
            RowChange::PatchPlanVersion(
                self.id,
                version,
                PlanVersionPatch {
                    status: Some(PlanStatus::Rejected),
                    feedback: Some(feedback.clone()),
                    decided_at: Some(unix_millis()),
                },
            ),
            RowChange::PatchOrchestration(OrchestrationPatch {
                pending_plan_version: Some(None),
                ..OrchestrationPatch::default()
            }),
        ];
        changes.extend(self.notice_changes(&[LeaderNotice::PlanRejected {
            version,
            feedback: feedback.clone(),
        }]));
        let entry = self.leader_entry(OrchestratorRecord::PlanRejected {
            version,
            feedback: Some(feedback),
        });
        self.apply(vec![entry], changes).await?;
        self.after_change().await;
        Ok(())
    }

    /// The task rows an approved plan writes (spec 5.3): new subtasks inserted with slugs that
    /// were never used, changed ones patched, removed ones marked.
    fn task_changes(&self, version: u32, body: &PlanBody) -> Vec<RowChange> {
        let existing: HashMap<&str, &TaskRow> = self
            .model
            .tasks
            .iter()
            .filter(|task| task.removed_in_version.is_none())
            .filter_map(|task| Some((task.reference.as_deref()?, task)))
            .collect();
        let mut ids: HashMap<&str, TaskId> = existing
            .iter()
            .map(|(reference, task)| (*reference, task.id))
            .collect();
        let new_subtasks: Vec<_> = body
            .subtasks
            .iter()
            .filter(|s| !existing.contains_key(s.reference.as_str()))
            .collect();
        for subtask in &new_subtasks {
            ids.insert(subtask.reference.as_str(), TaskId::new());
        }
        let titles: Vec<&str> = new_subtasks.iter().map(|s| s.title.as_str()).collect();
        let taken: Vec<&str> = self.model.tasks.iter().map(|t| t.slug.as_str()).collect();
        let slugs = slug::unique_slugs_with_taken(&titles, &taken);
        let mut new_slugs = slugs.into_iter();

        let mut changes = Vec::new();
        for (position, subtask) in body.subtasks.iter().enumerate() {
            let position = u32::try_from(position).unwrap_or(u32::MAX);
            let depends_on: Vec<TaskId> = subtask
                .depends_on
                .iter()
                .filter_map(|dep| ids.get(dep.as_str()).copied())
                .collect();
            match existing.get(subtask.reference.as_str()) {
                Some(task) => {
                    let same_deps = task.depends_on.iter().collect::<HashSet<_>>()
                        == depends_on.iter().collect::<HashSet<_>>();
                    let content_changed = task.title != subtask.title
                        || task.brief != subtask.brief
                        || task.provider != subtask.provider
                        || task.model != subtask.model
                        || !same_deps;
                    if content_changed || task.position != position {
                        changes.push(RowChange::PatchTask(
                            task.id,
                            TaskPatch {
                                position: Some(position),
                                title: content_changed.then(|| subtask.title.clone()),
                                brief: content_changed.then(|| subtask.brief.clone()),
                                provider: content_changed.then(|| subtask.provider.clone()),
                                model: content_changed.then(|| subtask.model.clone()),
                                depends_on: content_changed.then(|| depends_on.clone()),
                                changed_in_version: content_changed.then_some(version),
                                ..TaskPatch::default()
                            },
                        ));
                    }
                }
                None => {
                    let slug = new_slugs.next().unwrap_or_default();
                    changes.push(RowChange::InsertTask(TaskRow {
                        id: ids[subtask.reference.as_str()],
                        orchestration_id: self.id,
                        reference: Some(subtask.reference.clone()),
                        position,
                        title: subtask.title.clone(),
                        slug,
                        brief: subtask.brief.clone(),
                        provider: subtask.provider.clone(),
                        model: subtask.model.clone(),
                        depends_on,
                        added_in_version: Some(version),
                        changed_in_version: None,
                        removed_in_version: None,
                        accepted_worker_id: None,
                        accepted_at: None,
                        accept_commit: None,
                        conflict: None,
                        last_event_id: 0,
                    }));
                }
            }
        }
        let kept: HashSet<&str> = body.subtasks.iter().map(|s| s.reference.as_str()).collect();
        for task in self
            .model
            .tasks
            .iter()
            .filter(|task| task.removed_in_version.is_none())
        {
            if task
                .reference
                .as_deref()
                .is_some_and(|reference| !kept.contains(reference))
            {
                changes.push(RowChange::PatchTask(
                    task.id,
                    TaskPatch {
                        removed_in_version: Some(Some(version)),
                        ..TaskPatch::default()
                    },
                ));
            }
        }
        changes
    }
}
