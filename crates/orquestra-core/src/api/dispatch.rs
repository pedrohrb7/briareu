//! `ApiRequest` and `ApiResponse` (spec 5.2): the method-tagged wire messages, and
//! [`Orquestra::dispatch`], which answers each request with the response of the same method.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::Orquestra;
use super::error::ApiError;
use super::types::{
    AnswerQuestionParams, AppInfo, ApprovePlanParams, ApproveResultParams, CancelWorkerParams,
    GetLogEntryParams, GetOrchestrationParams, GetPlanVersionParams, GetRawLineParams,
    GetRawLinesParams, GetWorkerLogParams, LeaderMessageView, LogEntryView, LogPage, MergeOutcome,
    MergeStatus, NewLeaderOrchestration, OrchestrationDetail, OrchestrationList,
    OrchestrationParams, PlanVersionView, PreflightRepositoryParams, QuestionView, RawLinePage,
    RawLineView, RejectPlanParams, RepoPreflight, RequestChangesParams, SendLeaderMessageParams,
    WorkerView,
};
use crate::orchestrator::NewOrchestration;

/// A call to the core. On the wire: `{ "method": "get_orchestration", "params": { ... } }`;
/// methods without parameters have no `params`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(tag = "method", content = "params", rename_all = "snake_case")]
pub enum ApiRequest {
    AppInfo,
    PreflightRepository(PreflightRepositoryParams),
    CreateOrchestration(NewOrchestration),
    ListOrchestrations,
    GetOrchestration(GetOrchestrationParams),
    GetWorkerLog(GetWorkerLogParams),
    GetLogEntry(GetLogEntryParams),
    GetRawLines(GetRawLinesParams),
    GetRawLine(GetRawLineParams),
    CancelWorker(CancelWorkerParams),
    CreateLeaderOrchestration(NewLeaderOrchestration),
    GetPlanVersion(GetPlanVersionParams),
    ApprovePlan(ApprovePlanParams),
    RejectPlan(RejectPlanParams),
    AnswerQuestion(AnswerQuestionParams),
    SendLeaderMessage(SendLeaderMessageParams),
    ApproveResult(ApproveResultParams),
    RequestChanges(RequestChangesParams),
    GetMergeStatus(OrchestrationParams),
    MergeIntoBase(OrchestrationParams),
    RestartLeader(OrchestrationParams),
    CancelOrchestration(OrchestrationParams),
}

/// The answer to an [`ApiRequest`], with the same method name: `{ "method": ..., "result": ... }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(tag = "method", content = "result", rename_all = "snake_case")]
pub enum ApiResponse {
    AppInfo(AppInfo),
    PreflightRepository(RepoPreflight),
    CreateOrchestration(OrchestrationDetail),
    ListOrchestrations(OrchestrationList),
    GetOrchestration(OrchestrationDetail),
    GetWorkerLog(LogPage),
    GetLogEntry(LogEntryView),
    GetRawLines(RawLinePage),
    GetRawLine(RawLineView),
    CancelWorker(WorkerView),
    CreateLeaderOrchestration(OrchestrationDetail),
    GetPlanVersion(PlanVersionView),
    ApprovePlan(OrchestrationDetail),
    RejectPlan(OrchestrationDetail),
    AnswerQuestion(QuestionView),
    SendLeaderMessage(LeaderMessageView),
    ApproveResult(OrchestrationDetail),
    RequestChanges(OrchestrationDetail),
    GetMergeStatus(MergeStatus),
    MergeIntoBase(MergeOutcome),
    RestartLeader(OrchestrationDetail),
    CancelOrchestration(OrchestrationDetail),
}

impl Orquestra {
    /// Answers one request. The typed methods of [`Orquestra`] have the same semantics.
    pub async fn dispatch(&self, request: ApiRequest) -> Result<ApiResponse, ApiError> {
        Ok(match request {
            ApiRequest::AppInfo => ApiResponse::AppInfo(self.app_info().await?),
            ApiRequest::PreflightRepository(params) => {
                ApiResponse::PreflightRepository(self.preflight_repository(&params.path).await?)
            }
            ApiRequest::CreateOrchestration(input) => {
                ApiResponse::CreateOrchestration(self.create_orchestration(input).await?)
            }
            ApiRequest::ListOrchestrations => {
                ApiResponse::ListOrchestrations(self.list_orchestrations().await?)
            }
            ApiRequest::GetOrchestration(params) => {
                ApiResponse::GetOrchestration(self.get_orchestration(params.id).await?)
            }
            ApiRequest::GetWorkerLog(params) => ApiResponse::GetWorkerLog(
                self.get_worker_log(params.worker_id, params.after_seq, params.limit)
                    .await?,
            ),
            ApiRequest::GetLogEntry(params) => {
                ApiResponse::GetLogEntry(self.get_log_entry(params.worker_id, params.seq).await?)
            }
            ApiRequest::GetRawLines(params) => ApiResponse::GetRawLines(
                self.get_raw_lines(params.worker_id, params.after_line_seq, params.limit)
                    .await?,
            ),
            ApiRequest::GetRawLine(params) => {
                ApiResponse::GetRawLine(self.get_raw_line(params.worker_id, params.line_seq).await?)
            }
            ApiRequest::CancelWorker(params) => {
                ApiResponse::CancelWorker(self.cancel_worker(params.worker_id).await?)
            }
            ApiRequest::CreateLeaderOrchestration(input) => ApiResponse::CreateLeaderOrchestration(
                self.create_leader_orchestration(input).await?,
            ),
            ApiRequest::GetPlanVersion(params) => ApiResponse::GetPlanVersion(
                self.get_plan_version(params.orchestration_id, params.version)
                    .await?,
            ),
            ApiRequest::ApprovePlan(params) => ApiResponse::ApprovePlan(
                self.approve_plan(params.orchestration_id, params.version, params.edited)
                    .await?,
            ),
            ApiRequest::RejectPlan(params) => ApiResponse::RejectPlan(
                self.reject_plan(params.orchestration_id, params.version, params.feedback)
                    .await?,
            ),
            ApiRequest::AnswerQuestion(params) => ApiResponse::AnswerQuestion(
                self.answer_question(params.question_id, params.answer)
                    .await?,
            ),
            ApiRequest::SendLeaderMessage(params) => ApiResponse::SendLeaderMessage(
                self.send_leader_message(params.orchestration_id, params.text)
                    .await?,
            ),
            ApiRequest::ApproveResult(params) => ApiResponse::ApproveResult(
                self.approve_result(params.orchestration_id, params.summary_id)
                    .await?,
            ),
            ApiRequest::RequestChanges(params) => ApiResponse::RequestChanges(
                self.request_changes(params.orchestration_id, params.summary_id, params.feedback)
                    .await?,
            ),
            ApiRequest::GetMergeStatus(params) => {
                ApiResponse::GetMergeStatus(self.get_merge_status(params.orchestration_id).await?)
            }
            ApiRequest::MergeIntoBase(params) => {
                ApiResponse::MergeIntoBase(self.merge_into_base(params.orchestration_id).await?)
            }
            ApiRequest::RestartLeader(params) => {
                ApiResponse::RestartLeader(self.restart_leader(params.orchestration_id).await?)
            }
            ApiRequest::CancelOrchestration(params) => ApiResponse::CancelOrchestration(
                self.cancel_orchestration(params.orchestration_id).await?,
            ),
        })
    }
}
