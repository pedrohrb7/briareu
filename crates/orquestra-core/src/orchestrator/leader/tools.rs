//! The leader's MCP tool calls (spec 4): validated by the MCP layer, handled here, serialized
//! with everything else the conductor does. Tools that belong to later steps answer "not
//! available yet" so the leader can carry on without them.

use serde_json::{Value, json};

use super::Conductor;
use crate::log::OrchestratorRecord;
use crate::mcp::ToolCall;
use crate::mcp::auth::Caller;
use crate::mcp::tools::{GetStatusArgs, ToolRefused, ToolRequest};
use crate::orchestrator::OrchestratorError;
use crate::store::rows::QuestionState;

/// Why a tool call did not produce a result.
#[derive(Debug)]
pub(super) enum ToolFailure {
    /// The rules say no. A `tool_refused` entry is written.
    Refused(String),
    /// Refused, and the handler already wrote its own entry (an invalid plan).
    Logged(String),
    /// Orquestra failed; the model gets a generic message.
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
            cancel: _,
        } = call;
        let tool = request.name();
        if let Err(error) = self.refresh().await {
            tracing::warn!(%error, "could not re-read the orchestration for a tool call");
        }
        let outcome = self.run_tool(caller, request, tool_use_id).await;
        let answer = match outcome {
            Ok(value) => Ok(value),
            Err(ToolFailure::Logged(message)) => Err(ToolRefused(message)),
            Err(ToolFailure::Refused(message)) => {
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
            Err(ToolFailure::Internal(error)) => {
                tracing::error!(%error, tool, "a tool call failed inside Orquestra");
                Err(ToolRefused(
                    "Orquestra could not handle this call because of an internal error; try again"
                        .to_owned(),
                ))
            }
        };
        // The handler may have given up (a cancelled call).
        let _ = reply.send(answer);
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
            Caller::Worker { .. } => {
                return Err(ToolFailure::Refused(
                    "worker questions are not available yet".to_owned(),
                ));
            }
        }
        match request {
            ToolRequest::GetStatus(args) => Ok(self.status(&args)),
            ToolRequest::ProposePlan(args) => self.propose_plan(args).await,
            ToolRequest::AskUser(args) => self.ask_user(args, tool_use_id).await,
            other => Err(ToolFailure::Refused(format!(
                "`{}` is not available yet in this version of Orquestra",
                other.name()
            ))),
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
                let mut entry = json!({
                    "ref": subtask.reference,
                    "title": subtask.title,
                    "depends_on": subtask.depends_on,
                    "state": latest.map_or("planned", |w| w.state.as_str()),
                    "accepted": task.is_some_and(|t| t.accepted_at.is_some()),
                });
                if args.include_briefs {
                    entry["brief"] = json!(subtask.brief);
                }
                entry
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
                })
            })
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
            "running_checks": [],
        })
    }
}
