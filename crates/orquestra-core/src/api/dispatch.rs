//! `ApiRequest` and `ApiResponse` (spec 5.2): the method-tagged wire messages, and
//! [`Orquestra::dispatch`], which answers each request with the response of the same method.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::Orquestra;
use super::error::ApiError;
use super::types::{
    AppInfo, CancelWorkerParams, GetLogEntryParams, GetOrchestrationParams, GetRawLineParams,
    GetRawLinesParams, GetWorkerLogParams, LogEntryView, LogPage, OrchestrationDetail,
    OrchestrationList, PreflightRepositoryParams, RawLinePage, RawLineView, RepoPreflight,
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
        })
    }
}
