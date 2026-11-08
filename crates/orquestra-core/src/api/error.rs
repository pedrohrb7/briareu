//! `ApiError` (spec 5.4): what every failed call returns, and the one place that maps the
//! orchestrator's, the store's and git's errors onto it.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::git::GitError;
use crate::orchestrator::{FieldError, LeaderError, OrchestratorError};
use crate::store::writer::WriteError;

/// Why a call failed, as a stable machine-readable code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum ApiErrorCode {
    /// The input broke a rule; `fields` says which.
    InvalidInput,
    /// The repository path does not exist or is not a directory.
    RepoNotFound,
    /// The path is not inside a git repository.
    RepoNotGit,
    /// The repository is bare (no working tree).
    RepoBare,
    /// The repository has no commits yet.
    RepoNoCommits,
    /// The working tree is dirty and `confirm_dirty` was not set; `details` lists the paths.
    DirtyTreeUnconfirmed,
    /// The git program could not be run.
    GitUnavailable,
    /// The worker, entry or line does not exist.
    NotFound,
    /// The request is valid but the current state forbids it (cancelling a final worker).
    Conflict,
    /// The core is shutting down.
    ShuttingDown,
    /// Something failed inside the core; the details are in its logs.
    Internal,
}

/// Extra, typed information some codes carry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ApiErrorDetails {
    /// For `dirty_tree_unconfirmed`.
    DirtyTree {
        dirty_count: usize,
        /// The first 50 dirty paths.
        dirty_paths: Vec<String>,
    },
}

/// A failed call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS, thiserror::Error)]
#[ts(export)]
#[error("{code:?}: {message}")]
pub struct ApiError {
    pub code: ApiErrorCode,
    /// For people; not for matching.
    pub message: String,
    /// One entry per invalid input field (code `invalid_input`), else empty.
    #[serde(default)]
    pub fields: Vec<FieldError>,
    #[serde(default)]
    pub details: Option<ApiErrorDetails>,
}

impl ApiError {
    pub(crate) fn new(code: ApiErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            fields: Vec::new(),
            details: None,
        }
    }

    pub(crate) fn invalid_field(field: &str, message: impl Into<String>) -> Self {
        let message = message.into();
        Self {
            fields: vec![FieldError {
                field: field.to_owned(),
                message: message.clone(),
            }],
            ..Self::new(ApiErrorCode::InvalidInput, format!("{field}: {message}"))
        }
    }

    pub(crate) fn not_found(message: impl Into<String>) -> Self {
        Self::new(ApiErrorCode::NotFound, message)
    }

    /// Logs `detail` and returns a generic error, so internals do not reach the client.
    pub(crate) fn internal(detail: impl std::fmt::Display) -> Self {
        tracing::error!(%detail, "internal error");
        Self::new(
            ApiErrorCode::Internal,
            "an internal error occurred; see the logs of the core",
        )
    }
}

fn repo_code(error: &GitError) -> Option<ApiErrorCode> {
    match error {
        GitError::NotFound(_) => Some(ApiErrorCode::RepoNotFound),
        GitError::NotARepository(_) => Some(ApiErrorCode::RepoNotGit),
        GitError::Bare(_) => Some(ApiErrorCode::RepoBare),
        _ => None,
    }
}

pub(crate) fn from_orchestrator(error: OrchestratorError) -> ApiError {
    use OrchestratorError as E;
    let message = error.to_string();
    match error {
        E::InvalidInput(fields) => ApiError {
            fields,
            ..ApiError::new(ApiErrorCode::InvalidInput, message)
        },
        E::RepoNotFound { .. } => ApiError::new(ApiErrorCode::RepoNotFound, message),
        E::RepoNotGit { .. } => ApiError::new(ApiErrorCode::RepoNotGit, message),
        E::RepoBare { .. } => ApiError::new(ApiErrorCode::RepoBare, message),
        E::RepoNoCommits { .. } => ApiError::new(ApiErrorCode::RepoNoCommits, message),
        E::DirtyTreeUnconfirmed {
            dirty_count,
            dirty_paths,
        } => ApiError {
            details: Some(ApiErrorDetails::DirtyTree {
                dirty_count,
                dirty_paths,
            }),
            ..ApiError::new(ApiErrorCode::DirtyTreeUnconfirmed, message)
        },
        E::Git(git) => match repo_code(&git) {
            Some(code) => ApiError::new(code, message),
            None if matches!(git, GitError::Spawn { .. }) => {
                ApiError::new(ApiErrorCode::GitUnavailable, message)
            }
            None => ApiError::internal(message),
        },
        E::WorkerNotFound(_) => ApiError::not_found(message),
        E::Conflict { .. } => ApiError::new(ApiErrorCode::Conflict, message),
        E::Write(WriteError::UnknownWorker(_)) => ApiError::not_found(message),
        E::Write(WriteError::InvalidTransition(_)) => {
            ApiError::new(ApiErrorCode::Conflict, message)
        }
        // Interim mapping until step 12 gives the leader refusals their own codes.
        E::Leader(leader) => match leader {
            LeaderError::InvalidPlan(fields) | LeaderError::InvalidInput(fields) => ApiError {
                fields,
                ..ApiError::new(ApiErrorCode::InvalidInput, message)
            },
            LeaderError::NotFound(_)
            | LeaderError::NotLeaderOrchestration(_)
            | LeaderError::QuestionNotFound(_) => ApiError::not_found(message),
            LeaderError::Mcp(_) => ApiError::internal(message),
            _ => ApiError::new(ApiErrorCode::Conflict, message),
        },
        E::ShutDown => ApiError::new(
            ApiErrorCode::ShuttingDown,
            "the core is shutting down or already shut down",
        ),
        // Only the conductor sends change sets (phase 2a); these are bugs on its side.
        E::GitTimeout(_)
        | E::Open(_)
        | E::Write(
            WriteError::Database(_)
            | WriteError::UnknownRow { .. }
            | WriteError::NoEntry
            | WriteError::WrongOrchestration { .. }
            | WriteError::NotLeaderOrchestration(_),
        )
        | E::Database(_) => ApiError::internal(message),
        E::Task(_) => ApiError::internal(message),
    }
}
