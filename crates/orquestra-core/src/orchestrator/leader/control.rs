//! What the user does to a running orchestration besides plans and answers: messages to the
//! leader (rule 28a) and cancelling (rule 36).

use super::inbox::LeaderNotice;
use super::{Conductor, LeaderError, Res};
use crate::log::OrchestratorRecord;
use crate::state::{CancelledBy, StopReason, WorkerState};
use crate::store::rows::{
    OrchestrationPatch, OrchestrationPhase, PlanStatus, PlanVersionPatch, WorkerPatch,
};
use crate::store::unix_millis;
use crate::store::writer::apply::RowChange;

/// The longest message to the leader, like the other free texts.
const MESSAGE_MAX: usize = crate::mcp::tools::TEXT_MAX;

impl Conductor {
    /// Rule 28a: queue the message; it is delivered now, or when the leader is back.
    pub(super) async fn send_message(&mut self, text: String) -> Res<crate::id::InboxId> {
        self.model.ensure_open()?;
        let text = text.trim().to_owned();
        let problem = if text.is_empty() {
            Some("must not be empty")
        } else if text.chars().count() > MESSAGE_MAX {
            Some("is too long")
        } else {
            None
        };
        if let Some(message) = problem {
            return Err(
                LeaderError::InvalidInput(vec![crate::orchestrator::FieldError {
                    field: "text".to_owned(),
                    message: message.to_owned(),
                }])
                .into(),
            );
        }
        let notice = LeaderNotice::UserMessage { text: text.clone() };
        let changes = self.notice_changes(&[notice]);
        let inbox_id = match changes.first() {
            Some(RowChange::InsertInbox(row)) => row.id,
            _ => unreachable!("notice_changes inserts one row per notice"),
        };
        let entry = self.leader_entry(OrchestratorRecord::MessageReceived { inbox_id, text });
        self.apply(vec![entry], changes).await?;
        self.after_change().await;
        Ok(inbox_id)
    }

    /// Rule 36: the leader and every worker stop, the open questions and the pending plan are
    /// closed, branches and worktrees stay.
    pub(super) async fn cancel_orchestration(&mut self) -> Res<()> {
        self.model.ensure_open()?;
        let now = unix_millis();
        let mut changes = vec![RowChange::PatchOrchestration(OrchestrationPatch {
            phase: Some(OrchestrationPhase::Cancelled),
            pending_plan_version: Some(None),
            ..OrchestrationPatch::default()
        })];
        let mut entries = vec![self.leader_entry(OrchestratorRecord::StageChanged {
            phase: OrchestrationPhase::Cancelled.as_str().to_owned(),
        })];
        if let Some(pending) = self.model.orchestration.pending_plan_version {
            changes.push(RowChange::PatchPlanVersion(
                self.id,
                pending,
                PlanVersionPatch {
                    status: Some(PlanStatus::Superseded),
                    decided_at: Some(now),
                    ..PlanVersionPatch::default()
                },
            ));
        }
        let (closing, closed_entries) = self.close_open_questions("orchestration_ended");
        changes.extend(closing);
        entries.extend(closed_entries);

        // Who cancelled them is written before the stop, so the final transition keeps it.
        let by_orchestration = WorkerPatch {
            cancel_by: Some(CancelledBy::Orchestration),
            cancel_requested_at: Some(now),
            ..WorkerPatch::default()
        };
        if self.session.is_some() {
            changes.push(RowChange::PatchWorker(
                self.model.leader.id,
                by_orchestration.clone(),
            ));
        }
        let active: Vec<_> = self
            .model
            .workers
            .iter()
            .filter(|worker| worker.state.is_active())
            .map(|worker| worker.id)
            .collect();
        for id in &active {
            changes.push(RowChange::PatchWorker(*id, by_orchestration.clone()));
        }
        self.apply(entries, changes).await?;

        self.stop_check(crate::store::rows::CheckState::Cancelled)
            .await;
        self.stop_leader(StopReason::Cancel);
        self.cancel_workers(&active).await;
        Ok(())
    }

    /// Stops these workers with `Cancel`. A worker that never started is settled directly.
    pub(super) async fn cancel_workers(&self, workers: &[crate::id::WorkerId]) {
        for id in workers {
            let slot = self.inner.registry().slot(*id);
            let Some(slot) = slot else { continue };
            if slot.claim_settle() {
                slot.stop.stop(StopReason::Cancel);
                let result = self
                    .inner
                    .write_transition(
                        *id,
                        WorkerState::Cancelled,
                        None,
                        None,
                        WorkerPatch {
                            ended_at: Some(unix_millis()),
                            ..WorkerPatch::default()
                        },
                    )
                    .await;
                if let Err(error) = result {
                    tracing::warn!(%error, worker_id = %id, "could not cancel a queued worker");
                }
                self.inner.registry().remove_worker(*id);
            } else {
                slot.stop.stop(StopReason::Cancel);
            }
        }
    }
}
