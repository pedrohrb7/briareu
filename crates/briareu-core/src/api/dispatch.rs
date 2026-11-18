//! `ApiRequest` and `ApiResponse` (spec 5.2): the method-tagged wire messages, and
//! [`Briareu::dispatch`], which answers each request with the response of the same method.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::Briareu;
use super::diff::{ApplyFileDiff, ChangeDiff, GetApplyDiffParams, GetChangeDiffParams};
use super::error::ApiError;
use super::first_commit::{
    CancelFirstCommitPreviewParams, CancelledPreview, FirstCommitEntries, FirstCommitOutcome,
    FirstCommitPreview, GetFirstCommitEntriesParams, MakeFirstCommitParams,
    PreviewFirstCommitParams,
};
use super::types::{
    AgentDefaults, AnswerQuestionParams, AppInfo, ApplyOutcome, ApplyParams, ApplyPreview,
    ApplyView, ApprovePlanParams, ApproveResultParams, CancelWorkerParams, DismissNoticeParams,
    GetLogEntryParams, GetOrchestrationParams, GetPlanVersionParams, GetRawLineParams,
    GetRawLinesParams, GetWorkerLogParams, LeaderMessageView, LogEntryView, LogPage,
    NewLeaderOrchestration, NoticeView, OrchestrationDetail, OrchestrationList,
    OrchestrationParams, PlanVersionView, PreflightRepositoryParams, PreviewApplyParams,
    QuestionView, RawLinePage, RawLineView, RejectPlanParams, RepoPreflight, RequestChangesParams,
    SendLeaderMessageParams, UndoApplyParams, WorkerView,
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
    RestartLeader(OrchestrationParams),
    CancelOrchestration(OrchestrationParams),
    PreviewApply(PreviewApplyParams),
    Apply(ApplyParams),
    UndoApply(UndoApplyParams),
    DismissNotice(DismissNoticeParams),
    GetApplyDiff(GetApplyDiffParams),
    GetChangeDiff(GetChangeDiffParams),
    PreviewFirstCommit(PreviewFirstCommitParams),
    GetFirstCommitEntries(GetFirstCommitEntriesParams),
    CancelFirstCommitPreview(CancelFirstCommitPreviewParams),
    MakeFirstCommit(MakeFirstCommitParams),
    SetAgentDefaults(AgentDefaults),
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
    RestartLeader(OrchestrationDetail),
    CancelOrchestration(OrchestrationDetail),
    PreviewApply(ApplyPreview),
    Apply(ApplyOutcome),
    UndoApply(ApplyView),
    DismissNotice(NoticeView),
    GetApplyDiff(ApplyFileDiff),
    GetChangeDiff(ChangeDiff),
    PreviewFirstCommit(FirstCommitPreview),
    GetFirstCommitEntries(FirstCommitEntries),
    CancelFirstCommitPreview(CancelledPreview),
    MakeFirstCommit(FirstCommitOutcome),
    SetAgentDefaults(AgentDefaults),
}

impl Briareu {
    /// Answers one request. The typed methods of [`Briareu`] have the same semantics.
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
            ApiRequest::RestartLeader(params) => {
                ApiResponse::RestartLeader(self.restart_leader(params.orchestration_id).await?)
            }
            ApiRequest::CancelOrchestration(params) => ApiResponse::CancelOrchestration(
                self.cancel_orchestration(params.orchestration_id).await?,
            ),
            ApiRequest::PreviewApply(params) => ApiResponse::PreviewApply(
                self.preview_apply(params.orchestration_id, params.worker_id)
                    .await?,
            ),
            ApiRequest::Apply(params) => ApiResponse::Apply(
                self.apply(
                    params.orchestration_id,
                    params.worker_id,
                    params.token,
                    params.conflict_markers,
                )
                .await?,
            ),
            ApiRequest::UndoApply(params) => ApiResponse::UndoApply(
                self.undo_apply(params.orchestration_id, params.apply_id)
                    .await?,
            ),
            ApiRequest::DismissNotice(params) => ApiResponse::DismissNotice(
                self.dismiss_notice(params.orchestration_id, params.notice_id)
                    .await?,
            ),
            ApiRequest::GetApplyDiff(params) => ApiResponse::GetApplyDiff(
                self.get_apply_diff(
                    params.orchestration_id,
                    params.worker_id,
                    params.token,
                    params.path,
                    params.whole_file,
                )
                .await?,
            ),
            ApiRequest::GetChangeDiff(params) => ApiResponse::GetChangeDiff(
                self.get_change_diff(
                    params.orchestration_id,
                    params.source,
                    params.path,
                    params.whole_file,
                )
                .await?,
            ),
            ApiRequest::PreviewFirstCommit(params) => {
                ApiResponse::PreviewFirstCommit(self.preview_first_commit(&params.folder).await?)
            }
            ApiRequest::GetFirstCommitEntries(params) => ApiResponse::GetFirstCommitEntries(
                self.get_first_commit_entries(
                    &params.folder,
                    &params.token,
                    &params.dir,
                    params.recursive,
                )
                .await?,
            ),
            ApiRequest::CancelFirstCommitPreview(params) => ApiResponse::CancelFirstCommitPreview(
                self.cancel_first_commit_preview(&params.folder).await?,
            ),
            ApiRequest::MakeFirstCommit(params) => {
                ApiResponse::MakeFirstCommit(self.make_first_commit(params).await?)
            }
            ApiRequest::SetAgentDefaults(defaults) => {
                ApiResponse::SetAgentDefaults(self.set_agent_defaults(defaults).await?)
            }
        })
    }
}
