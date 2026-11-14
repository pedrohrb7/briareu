//! The MCP tool calls (spec 4): validated by the MCP layer, handled here, serialized with
//! everything else the conductor does.
//!
//! `ask_leader` is the one call that does not answer at once: the conductor keeps its reply
//! until the leader answers the question (see [`questions`](super::questions)).

use serde_json::{Value, json};

use super::Conductor;
use crate::log::OrchestratorRecord;
use crate::mcp::ToolCall;
use crate::mcp::auth::Caller;
use crate::mcp::tools::{GetStatusArgs, ToolRefused, ToolReply, ToolRequest};
use crate::orchestrator::OrchestratorError;
use crate::store::rows::QuestionState;

/// Why a tool call did not produce a result.
#[derive(Debug)]
pub(super) enum ToolFailure {
    /// The rules say no. A `tool_refused` entry is written.
    Refused(String),
    /// Refused, and the handler already wrote its own entry (an invalid plan).
    Logged(String),
    /// Briareu failed; the model gets a generic message.
    Internal(OrchestratorError),
}

impl<E: Into<OrchestratorError>> From<E> for ToolFailure {
    fn from(error: E) -> Self {
        Self::Internal(error.into())
    }
}

impl Conductor {
    pub(super) async fn handle_tool(&mut self, call: ToolCall) {
        let ToolCall {
            caller,
            request,
            tool_use_id,
            reply,
            cancel,
        } = call;
        let tool = request.name();
        if let Err(error) = self.refresh().await {
            tracing::warn!(%error, "could not re-read the orchestration for a tool call");
        }

        // The worker's question is the one call that is answered later.
        if let (Caller::Worker { worker_id, .. }, ToolRequest::AskLeader(args)) =
            (&caller, &request)
        {
            match self.ask_leader(*worker_id, args.clone(), tool_use_id).await {
                Ok(question_id) => {
                    self.register_ask(*worker_id, question_id, reply, cancel);
                    self.after_change().await;
                }
                Err(failure) => {
                    let answer = self.failure_reply(caller, tool, failure).await;
                    let _ = reply.send(answer);
                }
            }
            return;
        }

        let changes_work = matches!(
            request,
            ToolRequest::AnswerWorker(_)
                | ToolRequest::AcceptResult(_)
                | ToolRequest::CancelWorker(_)
                | ToolRequest::RunChecks(_)
                | ToolRequest::SubmitSummary(_)
        );
        let answer = match self.run_tool(caller, request, tool_use_id).await {
            Ok(value) => Ok(value),
            Err(failure) => self.failure_reply(caller, tool, failure).await,
        };
        // The handler may have given up (a cancelled call).
        let _ = reply.send(answer);
        if changes_work {
            self.after_change().await;
        }
    }

    /// The reply for a failed call, with the entry the failure needs.
    async fn failure_reply(
        &mut self,
        caller: Caller,
        tool: &'static str,
        failure: ToolFailure,
    ) -> ToolReply {
        match failure {
            ToolFailure::Logged(message) => Err(ToolRefused(message)),
            ToolFailure::Refused(message) => {
                let entry = crate::orchestrator::leader::entry(
                    caller.worker_id(),
                    OrchestratorRecord::ToolRefused {
                        tool: tool.to_owned(),
                        message: message.clone(),
                    },
                );
                if let Err(error) = self.apply(vec![entry], Vec::new()).await {
                    tracing::warn!(%error, "could not record a refused tool call");
                }
                Err(ToolRefused(message))
            }
            ToolFailure::Internal(error) => {
                tracing::error!(%error, tool, "a tool call failed inside Briareu");
                Err(ToolRefused(
                    "Briareu could not handle this call because of an internal error; try again"
                        .to_owned(),
                ))
            }
        }
    }

    async fn run_tool(
        &mut self,
        caller: Caller,
        request: ToolRequest,
        tool_use_id: Option<String>,
    ) -> Result<Value, ToolFailure> {
        match caller {
            Caller::Leader { worker_id, run, .. } => {
                let current = self.session.as_ref().map(|session| session.run);
                if worker_id != self.model.leader.id || current != Some(run) {
                    return Err(ToolFailure::Refused(
                        "this session is no longer the orchestration's leader".to_owned(),
                    ));
                }
            }
            Caller::Worker { .. } | Caller::ManualWorker { .. } => {
                return Err(ToolFailure::Refused(format!(
                    "`{}` is not a tool of workers",
                    request.name()
                )));
            }
        }
        match request {
            ToolRequest::GetStatus(args) => Ok(self.status(&args)),
            ToolRequest::ProposePlan(args) => self.propose_plan(args).await,
            ToolRequest::AskUser(args) => self.ask_user(args, tool_use_id).await,
            ToolRequest::AnswerWorker(args) => self.answer_worker(args).await,
            ToolRequest::ReadResult(args) => self.read_result(args).await,
            ToolRequest::AcceptResult(args) => self.accept_result(args).await,
            ToolRequest::CancelWorker(args) => self.leader_cancel_worker(args).await,
            ToolRequest::RunChecks(args) => self.run_checks(args).await,
            ToolRequest::SubmitSummary(args) => self.submit_summary(args).await,
            ToolRequest::AskLeader(_) => Err(ToolFailure::Refused(
                "`ask_leader` is a tool of workers".to_owned(),
            )),
        }
    }

    /// `get_status`: where the orchestration is, for a leader that lost track.
    fn status(&self, args: &GetStatusArgs) -> Value {
        let orchestration = &self.model.orchestration;
        let current = self
            .model
            .plans
            .iter()
            .find(|row| Some(row.version) == orchestration.current_plan_version)
            .and_then(|row| super::plan::PlanBody::from_json(&row.plan).ok());
        let plan: Vec<Value> = current
            .iter()
            .flat_map(|body| &body.subtasks)
            .map(|subtask| {
                let task = self
                    .model
                    .tasks
                    .iter()
                    .find(|t| t.reference.as_deref() == Some(&subtask.reference));
                let latest = task.and_then(|task| {
                    self.model
                        .workers
                        .iter()
                        .filter(|w| w.task_id == Some(task.id))
                        .max_by_key(|w| w.attempt)
                });
                status_entry(
                    subtask,
                    latest.map_or("planned", |w| w.state.as_str()),
                    task.is_some_and(|t| t.accepted_at.is_some()),
                    args.include_briefs,
                )
            })
            .collect();
        let questions: Vec<Value> = self
            .model
            .questions
            .iter()
            .filter(|q| q.state == QuestionState::Open)
            .map(|q| {
                json!({
                    "ref": q.reference,
                    "addressed_to": q.addressed_to.as_str(),
                    "question": q.question,
                    "suggestion": q.suggestion,
                })
            })
            .collect();
        let running_checks: Vec<Value> = self
            .model
            .checks
            .iter()
            .filter(|check| check.state == crate::store::rows::CheckState::Running)
            .map(|check| json!({ "ref": check.reference, "commands": check.commands }))
            .collect();
        json!({
            "phase": self.model.phase().as_str(),
            "orchestration_branch": orchestration.orchestration_branch,
            "branch_tip": orchestration.orchestration_tip,
            "concurrency": orchestration.concurrency,
            "allowed_commands": orchestration.allowed_commands,
            "current_plan_version": orchestration.current_plan_version,
            "pending_plan_version": orchestration.pending_plan_version,
            "plan": plan,
            "open_questions": questions,
            "running_checks": running_checks,
        })
    }
}

/// One subtask of the current plan in `get_status`. It carries every field a replan must repeat
/// for an accepted subtask (title, provider, model, dependencies, and the brief on request), so a
/// leader can copy what the user may have edited.
fn status_entry(
    subtask: &super::plan::PlanSubtask,
    state: &str,
    accepted: bool,
    include_brief: bool,
) -> Value {
    let mut entry = json!({
        "ref": subtask.reference,
        "title": subtask.title,
        "provider": subtask.provider,
        "model": subtask.model,
        "depends_on": subtask.depends_on,
        "state": state,
        "accepted": accepted,
    });
    if include_brief {
        entry["brief"] = json!(subtask.brief);
    }
    entry
}

#[cfg(test)]
mod status_tests {
    use super::*;

    #[test]
    fn a_status_entry_has_what_a_replan_must_repeat() {
        let subtask = super::super::plan::PlanSubtask {
            reference: "s1".to_owned(),
            title: "Add subtract".to_owned(),
            brief: "Edit src/math.js".to_owned(),
            provider: "claude_code".to_owned(),
            model: Some("haiku".to_owned()),
            depends_on: vec![],
            rerun: false,
        };
        let entry = status_entry(&subtask, "succeeded", true, false);
        assert_eq!(entry["model"], "haiku");
        assert_eq!(entry["provider"], "claude_code");
        assert_eq!(entry["accepted"], true);
        assert!(entry.get("brief").is_none());
        let full = status_entry(&subtask, "succeeded", true, true);
        assert_eq!(full["brief"], "Edit src/math.js");
    }
}
