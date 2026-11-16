//! `ApiError` (spec 5.4): what every failed call returns, and the one place that maps the
//! orchestrator's, the store's and git's errors onto it.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::first_commit::{FirstCommitBlocker, FirstCommitFailure, FirstCommitOffer};
use super::types::{ApplyBlocker, ApplyView};
use crate::first_commit as engine;
use crate::git::GitError;
use crate::orchestrator::diff::DiffError;
use crate::orchestrator::first_commit::FirstCommitError;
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
    /// `bypass_permissions` was asked but Claude Code's sandbox cannot run on this machine; the
    /// message says what is missing.
    BypassUnavailable,
    /// Apply or undo cannot start; `details` names the blocker and nothing changed.
    ApplyBlocked,
    /// The apply failed while writing and was rolled back: the folder is as it was. `details`
    /// has the apply with the reason.
    ApplyFailed,
    /// A git call took longer than the core allows.
    GitTimeout,
    /// No cached apply preview has the token: it expired or was replaced. Ask for a new one.
    PreviewExpired,
    /// The leader's agent CLI cannot lead an orchestration or is not installed (rule 3).
    LeaderUnavailable,
    /// The orchestration branch was deleted, so the leader cannot be restarted.
    OrchestrationBranchMissing,
    /// The orchestration branch was changed outside Briareu, so the leader cannot be
    /// restarted.
    OrchestrationBranchChanged,
    /// The worker, orchestration, plan version, question or entry does not exist.
    NotFound,
    /// The request is valid but the current state forbids it (cancelling a final worker,
    /// deciding a plan that is not pending, answering a closed question, acting on a
    /// completed, cancelled or manual orchestration).
    Conflict,
    /// The core is shutting down.
    ShuttingDown,
    /// The first commit is not possible here; `details` names the blocker and nothing changed.
    FirstCommitBlocked,
    /// The preview or the first commit failed; `details` has the failure. No commit was made.
    FirstCommitFailed,
    /// The call was cancelled (a preview that `cancel_first_commit_preview` stopped).
    Cancelled,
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
    /// For `apply_blocked`.
    ApplyBlocked { blocker: ApplyBlocker },
    /// For `apply_failed`: the apply row, state `rolled_back`, with its `rollback` report.
    ApplyFailed { apply: Box<ApplyView> },
    /// For `repo_not_git` and `repo_no_commits`: what Briareu can do about the folder.
    FirstCommitOffer { offer: FirstCommitOffer },
    /// For `first_commit_blocked`.
    FirstCommitBlocked { blocker: FirstCommitBlocker },
    /// For `first_commit_failed`.
    FirstCommitFailed { failure: FirstCommitFailure },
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

pub(crate) fn from_diff(error: DiffError) -> ApiError {
    match error {
        DiffError::PreviewExpired => ApiError::new(
            ApiErrorCode::PreviewExpired,
            "this preview expired; refresh to see the changes",
        ),
        DiffError::PathNotFound(_) => ApiError::not_found(error.to_string()),
        DiffError::Orchestrator(error) => from_orchestrator(error),
    }
}

fn with_offer(
    code: ApiErrorCode,
    message: String,
    offer: Option<crate::orchestrator::FirstCommitOffer>,
) -> ApiError {
    ApiError {
        details: offer.map(|offer| ApiErrorDetails::FirstCommitOffer {
            offer: offer.into(),
        }),
        ..ApiError::new(code, message)
    }
}

pub(crate) fn from_first_commit(error: FirstCommitError) -> ApiError {
    match error {
        FirstCommitError::Engine(error) => from_engine(error),
        FirstCommitError::PreviewExpired => ApiError::new(
            ApiErrorCode::PreviewExpired,
            "this preview expired; refresh to see the folder again",
        ),
        FirstCommitError::DirNotFound(_) => ApiError::not_found(error.to_string()),
        FirstCommitError::Orchestrator(error) => from_orchestrator(error),
    }
}

fn from_engine(error: engine::Error) -> ApiError {
    use engine::Error as E;
    let message = error.to_string();
    match error {
        E::NotFound(_) => ApiError::new(ApiErrorCode::RepoNotFound, message),
        E::Blocked(blocker) => ApiError {
            details: Some(ApiErrorDetails::FirstCommitBlocked {
                blocker: blocker.into(),
            }),
            ..ApiError::new(ApiErrorCode::FirstCommitBlocked, message)
        },
        E::Failed(failure) => ApiError {
            details: Some(ApiErrorDetails::FirstCommitFailed {
                failure: failure.into(),
            }),
            ..ApiError::new(ApiErrorCode::FirstCommitFailed, message)
        },
        E::InvalidInput(errors) => ApiError {
            fields: errors.into_iter().map(identity_field_error).collect(),
            ..ApiError::new(ApiErrorCode::InvalidInput, message)
        },
        E::FilesNotChecked => ApiError::invalid_field(
            "files_checked",
            "the flagged files must be confirmed as checked",
        ),
        E::Cancelled => ApiError::new(ApiErrorCode::Cancelled, "the preview was cancelled"),
        E::GitUnavailable(_) => ApiError::new(ApiErrorCode::GitUnavailable, message),
        E::GitTimeout(_) => ApiError::new(ApiErrorCode::GitTimeout, message),
    }
}

/// The field error of a name or an email that failed the checks of rule 70. The wording is for
/// logs and the CLI; the desktop app words its own from the field.
fn identity_field_error(error: engine::FieldError) -> FieldError {
    use engine::Problem;
    let field = match error.field {
        engine::Field::Name => "name",
        engine::Field::Email => "email",
    };
    let message = match error.problem {
        Problem::Empty => "must not be empty",
        Problem::ControlCharacter => "must not contain control characters or line breaks",
        Problem::AngleBracket => "must not contain < or >",
        Problem::Whitespace => "must not contain spaces",
    };
    FieldError {
        field: field.to_owned(),
        message: message.to_owned(),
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
        E::BypassUnavailable { .. } => ApiError::new(ApiErrorCode::BypassUnavailable, message),
        E::RepoNotFound { .. } => ApiError::new(ApiErrorCode::RepoNotFound, message),
        E::RepoNotGit { offer, .. } => with_offer(ApiErrorCode::RepoNotGit, message, offer),
        E::RepoBare { .. } => ApiError::new(ApiErrorCode::RepoBare, message),
        E::RepoNoCommits { offer, .. } => with_offer(ApiErrorCode::RepoNoCommits, message, offer),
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
        E::WorkerNotFound(_) | E::ApplyNotFound(_) | E::NoticeNotFound(_) => {
            ApiError::not_found(message)
        }
        E::ApplyBlocked(blocker) => ApiError {
            details: Some(ApiErrorDetails::ApplyBlocked {
                blocker: ApplyBlocker::from(&blocker),
            }),
            ..ApiError::new(ApiErrorCode::ApplyBlocked, message)
        },
        E::Apply(_) => ApiError::internal(message),
        E::Conflict { .. } => ApiError::new(ApiErrorCode::Conflict, message),
        E::Write(WriteError::UnknownWorker(_)) => ApiError::not_found(message),
        E::Write(WriteError::InvalidTransition(_)) => {
            ApiError::new(ApiErrorCode::Conflict, message)
        }
        E::Leader(leader) => match leader {
            LeaderError::InvalidPlan(fields) | LeaderError::InvalidInput(fields) => ApiError {
                fields,
                ..ApiError::new(ApiErrorCode::InvalidInput, message)
            },
            LeaderError::NotFound(_)
            | LeaderError::QuestionNotFound(_)
            | LeaderError::SummaryNotFound(_) => ApiError::not_found(message),
            LeaderError::Unavailable(_) => ApiError::new(ApiErrorCode::LeaderUnavailable, message),
            LeaderError::RepoMissing => ApiError::new(ApiErrorCode::RepoNotFound, message),
            LeaderError::OrchestrationBranchMissing(_) => {
                ApiError::new(ApiErrorCode::OrchestrationBranchMissing, message)
            }
            LeaderError::OrchestrationBranchChanged(_) => {
                ApiError::new(ApiErrorCode::OrchestrationBranchChanged, message)
            }
            // The state of the orchestration forbids the request.
            LeaderError::NotLeaderOrchestration(_)
            | LeaderError::Terminal(_)
            | LeaderError::PlanNotPending(_)
            | LeaderError::QuestionNotOpen(_)
            | LeaderError::CannotRestart(_)
            | LeaderError::NotAwaitingReview(_)
            | LeaderError::SummaryNotPending(_)
            | LeaderError::BranchExists(_)
            | LeaderError::PathExists(_) => ApiError::new(ApiErrorCode::Conflict, message),
            LeaderError::Mcp(_) => ApiError::internal(message),
        },
        E::ShutDown => ApiError::new(
            ApiErrorCode::ShuttingDown,
            "the core is shutting down or already shut down",
        ),
        E::GitTimeout(_) => ApiError::new(ApiErrorCode::GitTimeout, message),
        // Only the conductor sends change sets (phase 2a); these are bugs on its side.
        E::Open(_)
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
