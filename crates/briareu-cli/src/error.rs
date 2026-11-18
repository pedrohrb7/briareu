//! What can go wrong in a command, and the exit code each failure gets.

use crate::format::terminal_safe;
use std::fmt;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use briareu_core::api::{
    ApiError, ApiErrorCode, ApiErrorDetails, ApplyBlocker, FirstCommitOffer, OpenError,
};

use crate::first_commit_text;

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
    /// `briareu apply --yes` found conflicts and was not asked to write conflict markers:
    /// nothing was written.
    #[error(
        "nothing was written: {count} path(s) conflict with your folder; run again with --yes --conflict-markers to write conflict markers, or leave your folder as it is"
    )]
    ConflictsLeft { count: usize },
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
            Self::Input(_) | Self::ConflictsLeft { .. } => EXIT_INVALID_INPUT,
            Self::Api(error) => match error.code {
                ApiErrorCode::InvalidInput
                | ApiErrorCode::RepoNotFound
                | ApiErrorCode::RepoNotGit
                | ApiErrorCode::RepoBare
                | ApiErrorCode::RepoNoCommits
                | ApiErrorCode::DirtyTreeUnconfirmed
                | ApiErrorCode::BypassUnavailable
                | ApiErrorCode::LeaderUnavailable
                | ApiErrorCode::OrchestrationBranchMissing
                | ApiErrorCode::OrchestrationBranchChanged
                | ApiErrorCode::NotFound
                | ApiErrorCode::ApplyBlocked
                | ApiErrorCode::PreviewExpired
                | ApiErrorCode::FirstCommitBlocked
                | ApiErrorCode::Cancelled
                | ApiErrorCode::Conflict => EXIT_INVALID_INPUT,
                ApiErrorCode::GitUnavailable
                | ApiErrorCode::ShuttingDown
                | ApiErrorCode::ApplyFailed
                | ApiErrorCode::GitTimeout
                | ApiErrorCode::FirstCommitFailed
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
    for (index, line) in api_lines(error).iter().enumerate() {
        let prefix = if index == 0 { "briareu: " } else { "" };
        notice(format_args!("{prefix}{}", terminal_safe(line)));
    }
}

/// A field name as the report shows it: the configuration fields name their option too.
fn field_label(field: &str) -> String {
    match field {
        "workers_config" => "workers_config (--workers-config)".to_owned(),
        "leader_config" => "leader_config (--leader-config)".to_owned(),
        other => other.to_owned(),
    }
}

/// An `ApiError` as the lines of a report: the message, the invalid fields, and what the
/// error's details and code add (dirty paths, what a refused apply says, the way out).
/// Unescaped: the caller prints them through `terminal_safe`.
pub fn api_lines(error: &ApiError) -> Vec<String> {
    match (error.code, &error.details) {
        (ApiErrorCode::InvalidInput, _) if !error.fields.is_empty() => {
            let mut lines = vec!["the input is invalid:".to_owned()];
            lines.extend(
                error
                    .fields
                    .iter()
                    .map(|field| format!("  {}: {}", field_label(&field.field), field.message)),
            );
            lines
        }
        (
            ApiErrorCode::DirtyTreeUnconfirmed,
            Some(ApiErrorDetails::DirtyTree {
                dirty_count,
                dirty_paths,
            }),
        ) => {
            let mut lines = vec![format!(
                "the working tree has {dirty_count} uncommitted path(s); workers branch from the last commit and will not see them:"
            )];
            lines.extend(
                dirty_paths
                    .iter()
                    .take(DIRTY_PATHS_SHOWN)
                    .map(|path| format!("  {path}")),
            );
            let hidden = dirty_count.saturating_sub(dirty_paths.len().min(DIRTY_PATHS_SHOWN));
            if hidden > 0 {
                lines.push(format!("  ... and {hidden} more"));
            }
            lines.push("run again with --yes to start anyway".to_owned());
            lines
        }
        (ApiErrorCode::BypassUnavailable, _) => vec![
            error.message.clone(),
            "set bypass_permissions to false in the input file (workers then use the permission mode and allowlist), or install what is missing and run again".to_owned(),
        ],
        (ApiErrorCode::ApplyBlocked, Some(ApiErrorDetails::ApplyBlocked { blocker })) => {
            let mut lines = vec![format!("cannot apply: {}", blocker_text(blocker))];
            lines.extend(blocker_advice(blocker));
            lines.push("nothing was changed".to_owned());
            lines
        }
        (ApiErrorCode::ApplyFailed, Some(ApiErrorDetails::ApplyFailed { apply })) => {
            let mut lines = vec![
                "the apply failed while writing and was rolled back: your folder is as it was"
                    .to_owned(),
            ];
            if let Some(rollback) = &apply.rollback {
                lines.push(format!(
                    "  reason: {} - {}",
                    rollback.reason, rollback.message
                ));
                lines.extend(
                    rollback
                        .left
                        .iter()
                        .map(|path| format!("  could not be restored, check it: {path}")),
                );
            }
            lines
        }
        (
            ApiErrorCode::RepoNotGit | ApiErrorCode::RepoNoCommits,
            Some(ApiErrorDetails::FirstCommitOffer { offer }),
        ) => {
            // Inside another repository and the protected folders have their own sentences
            // (rule 59); the other refusals say what is wrong, then the command.
            let mut lines = match offer {
                FirstCommitOffer::Offered { .. } => vec![error.message.clone()],
                _ => Vec::new(),
            };
            lines.extend(first_commit_text::offer_lines(offer));
            lines
        }
        (
            ApiErrorCode::FirstCommitBlocked,
            Some(ApiErrorDetails::FirstCommitBlocked { blocker }),
        ) => vec![first_commit_text::blocker_sentence(blocker)],
        (
            ApiErrorCode::FirstCommitFailed,
            Some(ApiErrorDetails::FirstCommitFailed { failure }),
        ) => first_commit_text::failure_lines(failure),
        (ApiErrorCode::GitTimeout, _) => vec![
            error.message.clone(),
            "a git command in your repository took too long; try again, and check that the repository is not locked or on a slow disk".to_owned(),
        ],
        _ => vec![error.message.clone()],
    }
}

fn blocker_text(blocker: &ApplyBlocker) -> String {
    match blocker {
        ApplyBlocker::RepoMissing => "the repository is no longer available".to_owned(),
        ApplyBlocker::NotARepository => "the repository path is not a git repository".to_owned(),
        ApplyBlocker::BareRepository => "the repository is bare and has no working tree".to_owned(),
        ApplyBlocker::OperationInProgress { operation } => {
            format!("a {operation} is in progress in your folder")
        }
        ApplyBlocker::NothingToApply => "there is nothing to apply".to_owned(),
        ApplyBlocker::ApplyInProgress => "another apply or undo is running".to_owned(),
        ApplyBlocker::NotApplicable { reason } => {
            format!("this result cannot be applied: {reason}")
        }
        ApplyBlocker::ResultUnavailable => "the accepted work is no longer available".to_owned(),
        ApplyBlocker::UnsafePath { path } => {
            format!("the work has a path that cannot be applied safely: {path}")
        }
        ApplyBlocker::NotLastApply => "only the latest apply can be undone".to_owned(),
        ApplyBlocker::AlreadyUndone => "the apply was already undone".to_owned(),
    }
}

fn blocker_advice(blocker: &ApplyBlocker) -> Option<String> {
    match blocker {
        ApplyBlocker::OperationInProgress { .. } => {
            Some("finish or abort it in your folder, then try again".to_owned())
        }
        ApplyBlocker::ApplyInProgress => Some("wait for it to end, then try again".to_owned()),
        ApplyBlocker::RepoMissing | ApplyBlocker::NotARepository | ApplyBlocker::BareRepository => {
            Some("the work is still recorded; restore the repository and try again".to_owned())
        }
        _ => None,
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
    fn apply_codes_have_their_exit_codes() {
        assert_eq!(api(ApiErrorCode::BypassUnavailable).exit_code(), 2);
        assert_eq!(api(ApiErrorCode::ApplyBlocked).exit_code(), 2);
        assert_eq!(api(ApiErrorCode::PreviewExpired).exit_code(), 2);
        assert_eq!(api(ApiErrorCode::ApplyFailed).exit_code(), 4);
        assert_eq!(api(ApiErrorCode::GitTimeout).exit_code(), 4);
        assert_eq!(CliError::ConflictsLeft { count: 2 }.exit_code(), 2);
    }

    #[test]
    fn first_commit_codes_have_their_exit_codes() {
        assert_eq!(api(ApiErrorCode::FirstCommitBlocked).exit_code(), 2);
        assert_eq!(api(ApiErrorCode::Cancelled).exit_code(), 2);
        assert_eq!(api(ApiErrorCode::FirstCommitFailed).exit_code(), 4);
    }

    fn error(code: ApiErrorCode, message: &str, details: Option<ApiErrorDetails>) -> ApiError {
        ApiError {
            code,
            message: message.into(),
            fields: Vec::new(),
            details,
        }
    }

    #[test]
    fn a_refused_apply_names_the_blocker_and_the_way_out() {
        let blocked = error(
            ApiErrorCode::ApplyBlocked,
            "cannot apply: a rebase is in progress in the folder",
            Some(ApiErrorDetails::ApplyBlocked {
                blocker: ApplyBlocker::OperationInProgress {
                    operation: "rebase".into(),
                },
            }),
        );

        assert_eq!(
            api_lines(&blocked),
            [
                "cannot apply: a rebase is in progress in your folder",
                "finish or abort it in your folder, then try again",
                "nothing was changed"
            ]
        );
    }

    #[test]
    fn bypass_git_timeout_and_rollback_get_their_own_wording() {
        let bypass = api_lines(&error(
            ApiErrorCode::BypassUnavailable,
            "skipping permission prompts is unavailable: Needs bubblewrap and socat",
            None,
        ));
        assert_eq!(
            bypass[0],
            "skipping permission prompts is unavailable: Needs bubblewrap and socat"
        );
        assert!(
            bypass[1].contains("set bypass_permissions to false"),
            "{bypass:?}"
        );

        let timeout = api_lines(&error(
            ApiErrorCode::GitTimeout,
            "git did not answer within 30 s",
            None,
        ));
        assert_eq!(timeout[0], "git did not answer within 30 s");
        assert!(timeout[1].contains("took too long"), "{timeout:?}");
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
