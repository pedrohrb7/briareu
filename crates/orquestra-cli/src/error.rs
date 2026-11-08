//! What can go wrong in a command, and the exit code each failure gets.

use crate::format::terminal_safe;
use std::io;
use std::path::PathBuf;
use std::process::ExitCode;

use orquestra_core::api::{ApiError, ApiErrorCode, ApiErrorDetails, OpenError};

/// The command ran, but at least one worker did not succeed.
pub const EXIT_WORKERS_FAILED: u8 = 1;
/// Invalid input: unreadable or invalid file, rejected fields, repository errors, an unconfirmed
/// dirty working tree, an unknown id, a missing data directory setting.
pub const EXIT_INVALID_INPUT: u8 = 2;
/// Another Orquestra process (the desktop app or another `orquestra`) owns the data directory.
pub const EXIT_DATA_DIR_IN_USE: u8 = 3;
/// The data directory could not be opened, or the core failed internally.
pub const EXIT_INTERNAL: u8 = 4;
/// Interrupted by SIGINT or SIGTERM (128 + SIGINT).
pub const EXIT_INTERRUPTED: u8 = 130;

/// Most dirty paths printed before "and N more".
const DIRTY_PATHS_SHOWN: usize = 20;

#[derive(Debug, thiserror::Error)]
pub enum CliError {
    /// The user's input is wrong; the message says how.
    #[error("{0}")]
    Input(String),
    /// The core refused the request.
    #[error(transparent)]
    Api(#[from] ApiError),
    /// Another process holds the data directory.
    #[error(
        "the data directory {} is in use by another Orquestra process (the desktop app or another `orquestra` command); close it and try again",
        .dir.display()
    )]
    DataDirInUse { dir: PathBuf },
    /// The core could not open the data directory.
    #[error("cannot open the data directory {}: {source}", .dir.display())]
    Open { dir: PathBuf, source: OpenError },
    /// Writing the output failed.
    #[error("cannot write the output: {0}")]
    Output(#[from] io::Error),
    /// Something the CLI cannot recover from.
    #[error("{0}")]
    Internal(String),
    /// Ctrl-C or SIGTERM; the workers were stopped. Reported by the command, not here.
    #[error("interrupted")]
    Interrupted,
    /// At least one worker did not succeed. The summary already said which.
    #[error("not every worker succeeded")]
    WorkersFailed,
    /// A leader orchestration was cancelled. The stage line already said so.
    #[error("the orchestration was cancelled")]
    Cancelled,
}

impl CliError {
    pub fn open(dir: PathBuf, error: OpenError) -> Self {
        match error {
            OpenError::AlreadyRunning { .. } => Self::DataDirInUse { dir },
            source => Self::Open { dir, source },
        }
    }

    pub const fn exit_code(&self) -> u8 {
        match self {
            Self::Input(_) => EXIT_INVALID_INPUT,
            Self::Api(error) => match error.code {
                ApiErrorCode::InvalidInput
                | ApiErrorCode::RepoNotFound
                | ApiErrorCode::RepoNotGit
                | ApiErrorCode::RepoBare
                | ApiErrorCode::RepoNoCommits
                | ApiErrorCode::DirtyTreeUnconfirmed
                | ApiErrorCode::LeaderUnavailable
                | ApiErrorCode::OrchestrationBranchMissing
                | ApiErrorCode::OrchestrationBranchChanged
                | ApiErrorCode::NotFound
                | ApiErrorCode::Conflict => EXIT_INVALID_INPUT,
                ApiErrorCode::GitUnavailable
                | ApiErrorCode::ShuttingDown
                | ApiErrorCode::Internal => EXIT_INTERNAL,
            },
            Self::DataDirInUse { .. } => EXIT_DATA_DIR_IN_USE,
            Self::Open { .. } | Self::Output(_) | Self::Internal(_) => EXIT_INTERNAL,
            Self::Interrupted => EXIT_INTERRUPTED,
            Self::WorkersFailed | Self::Cancelled => EXIT_WORKERS_FAILED,
        }
    }

    /// Prints the error on stderr. Failures the command already reported print nothing.
    pub fn report(&self) {
        match self {
            Self::Interrupted | Self::WorkersFailed | Self::Cancelled => {}
            Self::Api(error) => report_api(error),
            other => eprintln!("orquestra: {}", terminal_safe(&other.to_string())),
        }
    }

    pub fn into_exit_code(self) -> ExitCode {
        self.report();
        ExitCode::from(self.exit_code())
    }
}

fn report_api(error: &ApiError) {
    match (error.code, &error.details) {
        (ApiErrorCode::InvalidInput, _) if !error.fields.is_empty() => {
            eprintln!("orquestra: the input is invalid:");
            for field in &error.fields {
                eprintln!(
                    "  {}: {}",
                    terminal_safe(&field.field),
                    terminal_safe(&field.message)
                );
            }
        }
        (
            ApiErrorCode::DirtyTreeUnconfirmed,
            Some(ApiErrorDetails::DirtyTree {
                dirty_count,
                dirty_paths,
            }),
        ) => {
            eprintln!(
                "orquestra: the working tree has {dirty_count} uncommitted path(s); workers branch from the last commit and will not see them:"
            );
            for path in dirty_paths.iter().take(DIRTY_PATHS_SHOWN) {
                eprintln!("  {}", terminal_safe(path));
            }
            let hidden = dirty_count.saturating_sub(dirty_paths.len().min(DIRTY_PATHS_SHOWN));
            if hidden > 0 {
                eprintln!("  ... and {hidden} more");
            }
            eprintln!("run again with --yes to start anyway");
        }
        _ => eprintln!("orquestra: {}", terminal_safe(&error.message)),
    }
}

#[cfg(test)]
mod tests {
    use orquestra_core::api::FieldError;

    use super::*;

    fn api(code: ApiErrorCode) -> CliError {
        CliError::Api(ApiError {
            code,
            message: "m".into(),
            fields: vec![FieldError {
                field: "goal".into(),
                message: "empty".into(),
            }],
            details: None,
        })
    }

    #[test]
    fn exit_codes_follow_the_documented_table() {
        assert_eq!(api(ApiErrorCode::InvalidInput).exit_code(), 2);
        assert_eq!(api(ApiErrorCode::RepoNotGit).exit_code(), 2);
        assert_eq!(api(ApiErrorCode::DirtyTreeUnconfirmed).exit_code(), 2);
        assert_eq!(api(ApiErrorCode::NotFound).exit_code(), 2);
        assert_eq!(api(ApiErrorCode::Internal).exit_code(), 4);
        assert_eq!(CliError::Input("x".into()).exit_code(), 2);
        assert_eq!(CliError::Interrupted.exit_code(), 130);
        assert_eq!(CliError::WorkersFailed.exit_code(), 1);
        assert_eq!(CliError::Cancelled.exit_code(), 1);
        let lock = OpenError::AlreadyRunning {
            lock_path: "/d/orquestra.lock".into(),
        };
        assert_eq!(CliError::open("/d".into(), lock).exit_code(), 3);
        let io = OpenError::Io {
            context: "x",
            source: io::Error::other("boom"),
        };
        assert_eq!(CliError::open("/d".into(), io).exit_code(), 4);
    }
}
