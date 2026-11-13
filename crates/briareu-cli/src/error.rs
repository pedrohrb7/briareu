//! What can go wrong in a command, and the exit code each failure gets.

use crate::format::terminal_safe;
use std::fmt;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use briareu_core::api::{ApiError, ApiErrorCode, ApiErrorDetails, OpenError};

/// The command ran, but at least one worker did not succeed.
pub const EXIT_WORKERS_FAILED: u8 = 1;
/// Invalid input: unreadable or invalid file, rejected fields, repository errors, an unconfirmed
/// dirty working tree, an unknown id, a missing data directory setting.
pub const EXIT_INVALID_INPUT: u8 = 2;
/// Another Briareu process (the desktop app or another `briareu`) owns the data directory.
pub const EXIT_DATA_DIR_IN_USE: u8 = 3;
/// The data directory could not be opened, or the core failed internally.
pub const EXIT_INTERNAL: u8 = 4;
/// The reader of stdout went away (`briareu list | head -1`). Not a failure for the read-only
/// commands, so they exit quietly like any Unix tool.
pub const EXIT_OUTPUT_CLOSED: u8 = 0;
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
        "the data directory {} is in use by another Briareu process (the desktop app or another `briareu` command); close it and try again",
        .dir.display()
    )]
    DataDirInUse { dir: PathBuf },
    /// The core could not open the data directory.
    #[error("cannot open the data directory {}: {source}", .dir.display())]
    Open { dir: PathBuf, source: OpenError },
    /// Writing the output failed.
    #[error("cannot write the output: {0}")]
    Output(io::Error),
    /// stdout is a closed pipe. Reports nothing and exits [`EXIT_OUTPUT_CLOSED`]; the commands
    /// that run workers turn it into an interruption (see `run` and `leader`).
    #[error("the output was closed")]
    OutputClosed,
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

/// Writes one line on stderr and ignores a failure: a notice printed after the output pipe
/// closed must not panic when stderr is that same pipe.
pub fn notice(line: fmt::Arguments<'_>) {
    let _ = writeln!(io::stderr().lock(), "{line}");
}

/// Whether the error is a write to a pipe whose reader is gone.
pub fn is_closed_pipe(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::BrokenPipe
}

impl From<io::Error> for CliError {
    fn from(error: io::Error) -> Self {
        if is_closed_pipe(&error) {
            Self::OutputClosed
        } else {
            Self::Output(error)
        }
    }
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
            Self::OutputClosed => EXIT_OUTPUT_CLOSED,
            Self::Interrupted => EXIT_INTERRUPTED,
            Self::WorkersFailed | Self::Cancelled => EXIT_WORKERS_FAILED,
        }
    }

    /// Prints the error on stderr. Failures the command already reported print nothing.
    pub fn report(&self) {
        match self {
            Self::OutputClosed | Self::Interrupted | Self::WorkersFailed | Self::Cancelled => {}
            Self::Api(error) => report_api(error),
            other => notice(format_args!(
                "briareu: {}",
                terminal_safe(&other.to_string())
            )),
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
            notice(format_args!("briareu: the input is invalid:"));
            for field in &error.fields {
                notice(format_args!(
                    "  {}: {}",
                    terminal_safe(&field.field),
                    terminal_safe(&field.message)
                ));
            }
        }
        (
            ApiErrorCode::DirtyTreeUnconfirmed,
            Some(ApiErrorDetails::DirtyTree {
                dirty_count,
                dirty_paths,
            }),
        ) => {
            notice(format_args!(
                "briareu: the working tree has {dirty_count} uncommitted path(s); workers branch from the last commit and will not see them:"
            ));
            for path in dirty_paths.iter().take(DIRTY_PATHS_SHOWN) {
                notice(format_args!("  {}", terminal_safe(path)));
            }
            let hidden = dirty_count.saturating_sub(dirty_paths.len().min(DIRTY_PATHS_SHOWN));
            if hidden > 0 {
                notice(format_args!("  ... and {hidden} more"));
            }
            notice(format_args!("run again with --yes to start anyway"));
        }
        _ => notice(format_args!("briareu: {}", terminal_safe(&error.message))),
    }
}

#[cfg(test)]
mod tests {
    use briareu_core::api::FieldError;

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
            lock_path: "/d/briareu.lock".into(),
        };
        assert_eq!(CliError::open("/d".into(), lock).exit_code(), 3);
        let io = OpenError::Io {
            context: "x",
            source: io::Error::other("boom"),
        };
        assert_eq!(CliError::open("/d".into(), io).exit_code(), 4);
    }

    #[test]
    fn a_closed_pipe_is_not_an_output_failure() {
        let closed = CliError::from(io::Error::from(io::ErrorKind::BrokenPipe));
        assert!(matches!(closed, CliError::OutputClosed));
        assert_eq!(closed.exit_code(), EXIT_OUTPUT_CLOSED);
        let full = CliError::from(io::Error::from(io::ErrorKind::StorageFull));
        assert!(matches!(full, CliError::Output(_)));
        assert_eq!(full.exit_code(), 4);
    }
}
