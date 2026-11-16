//! The first commit of a folder that is not a git repository or has no commits (spec
//! "apply-to-my-folder", addendum 2026-11-15, Design 17).
//!
//! It is the one place where Briareu commits on a user's branch, and only on the user's explicit
//! action: a preview computed with git's own staging in throwaway places under the data dir
//! (nothing is written in the folder or its `.git`), then `git init` when needed and one
//! verified `git commit` through a private index, journaled so a crash leaves either no commit
//! or the complete one.
//!
//! - [`FirstCommitEngine::check`]: when the first commit is offered (17.2, [`guard`]).
//! - [`FirstCommitEngine::preview`]: what the commit would hold (17.3, `stage`).
//! - [`FirstCommitEngine::commit`]: the thirteen steps and their rollback (17.4, `commit`).
//! - [`FirstCommitEngine::recover`]: after a crash (17.5, `commit`, [`journal`]).
//!
//! The engine works from git and the data dir only: no store, no lock, no preview cache. The
//! orchestrator (task 38) adds the repository lock, the cache, the note and the claim. The
//! identity typed for the commit reaches git only through the commit's environment; it is never
//! written to a config file, the journal or a log.

mod commit;
mod entries;
mod flags;
mod guard;
mod identity;
mod journal;
mod stage;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

pub(crate) use commit::{CommitOutcome, CommitRequest, Made};
pub(crate) use entries::{Entries, Entry, EntryKind};
pub(crate) use flags::{FlagKind, Flagged};
pub(crate) use guard::Protected;
pub(crate) use identity::{Field, FieldError, IdentityDefaults, Problem};

use crate::git::{Git, GitError};

/// The message of the commit (rule 65).
pub(crate) const MESSAGE: &str = "Initial commit";
/// How much of git's or a hook's output a failure carries.
pub(crate) const OUTPUT_LIMIT: usize = crate::git::COMMIT_OUTPUT_LIMIT;

/// Reads one environment variable; replaced in tests.
pub(crate) type EnvLookup = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

/// What the engine needs.
#[derive(Clone)]
pub(crate) struct Config {
    pub(crate) git: Git,
    /// `<data dir>`: attempts live in `first-commit/<attempt id>/`.
    pub(crate) data_dir: PathBuf,
    /// Bounds every git call except the commit itself.
    pub(crate) git_timeout: Duration,
    /// Bounds the commit and its hooks (`Timing.first_commit_timeout`, 10 minutes).
    pub(crate) commit_timeout: Duration,
    /// The core's environment, for the identity defaults and the global ignore file.
    pub(crate) env: EnvLookup,
    /// The user's home folder, for rule 59; `None` reads `std::env::home_dir()`.
    pub(crate) home: Option<PathBuf>,
}

impl Config {
    /// The production configuration: the process environment and the real home folder.
    pub(crate) fn new(
        git: Git,
        data_dir: PathBuf,
        git_timeout: Duration,
        commit_timeout: Duration,
    ) -> Self {
        Self {
            git,
            data_dir,
            git_timeout,
            commit_timeout,
            env: Arc::new(|name| std::env::var(name).ok()),
            home: None,
        }
    }
}

/// A point where a test makes the commit stop as a crash would: nothing is cleaned up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fault {
    Init,
    Staging,
    Commit,
    Index,
}

/// The first commit engine.
pub(crate) struct FirstCommitEngine {
    cfg: Config,
    #[cfg(test)]
    fault: Option<Fault>,
}

/// What `check` found at a folder (17.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Check {
    /// The first commit is offered; `init` when `git init` is needed first.
    Offered { folder: PathBuf, init: bool },
    /// Inside a repository with no commits whose top folder is another folder.
    InsideRepository { root: PathBuf },
    /// A folder Briareu never commits in (rule 59).
    Protected { folder: PathBuf, reason: Protected },
    /// The repository already has a commit.
    HasCommits {
        folder: PathBuf,
        head_ref: Option<String>,
        head_commit: String,
    },
}

/// Why the first commit is not possible here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Blocker {
    HasCommits,
    InsideRepository { root: PathBuf },
    Protected { reason: Protected },
    BareRepository,
}

/// The step a failure happened at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stage {
    Read,
    Init,
    Staging,
    Commit,
    HookChangedFiles,
    Verify,
}

/// A failed first commit or preview: nothing was committed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Failure {
    pub(crate) stage: Stage,
    pub(crate) message: String,
    /// What git and the hooks printed, cut at [`OUTPUT_LIMIT`].
    pub(crate) output: String,
    /// `git init` ran in this attempt and its `.git` stays (it holds no history).
    pub(crate) initialized: bool,
}

/// Why a call of the engine did not produce its result.
#[derive(Debug, thiserror::Error)]
pub(crate) enum Error {
    #[error("the folder does not exist or is not a directory: {}", .0.display())]
    NotFound(PathBuf),
    #[error("the first commit is not possible here: {0:?}")]
    Blocked(Blocker),
    #[error("the first commit failed at {:?}: {}", .0.stage, .0.message)]
    Failed(Failure),
    #[error("the name or the email is not valid: {0:?}")]
    InvalidInput(Vec<FieldError>),
    /// Something was flagged and the user did not confirm having checked the files (rule 72).
    #[error("the flagged files were not confirmed")]
    FilesNotChecked,
    #[error("the preview was cancelled")]
    Cancelled,
    #[error("git could not be started: {0}")]
    GitUnavailable(String),
    #[error("a git call did not finish in time: {0}")]
    GitTimeout(String),
}

/// What the commit would hold (17.3). Paths, modes and sizes only, never content.
#[derive(Debug, Clone)]
pub(crate) struct Preview {
    /// Ties a confirmation to this preview (rule 73).
    pub(crate) token: String,
    /// The canonical top folder.
    pub(crate) folder: PathBuf,
    pub(crate) action: Action,
    pub(crate) branch: String,
    pub(crate) identity: IdentityDefaults,
    pub(crate) entries: Arc<Entries>,
    pub(crate) files: u32,
    pub(crate) bytes: u64,
    /// Entries the user had staged that are still in the commit.
    pub(crate) staged: u32,
    pub(crate) top_gitignore: bool,
    pub(crate) folder_empty: bool,
    pub(crate) nested_repositories: Vec<String>,
    pub(crate) flagged: Vec<Flagged>,
    /// Warnings cut beyond [`FLAGGED_LIMIT`].
    pub(crate) flagged_omitted: u32,
}

impl Preview {
    /// The top level of the commit's tree.
    pub(crate) fn top(&self) -> Vec<Entry> {
        self.entries.level("").unwrap_or_default()
    }
}

/// What the commit does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    InitAndCommit,
    Commit,
}

impl FirstCommitEngine {
    pub(crate) fn new(cfg: Config) -> Self {
        Self {
            cfg,
            #[cfg(test)]
            fault: None,
        }
    }

    /// Makes the commit stop at `fault` as a crash would.
    #[cfg(test)]
    pub(crate) fn with_fault(mut self, fault: Fault) -> Self {
        self.fault = Some(fault);
        self
    }

    /// When the first commit is offered at `folder` (17.2): canonicalizes it, then looks at the
    /// repository it is in.
    pub(crate) async fn check(&self, folder: &Path) -> Result<Check, Error> {
        let canonical = tokio::fs::canonicalize(folder)
            .await
            .map_err(|_| Error::NotFound(folder.to_owned()))?;
        let cfg = &self.cfg;
        let top = match self.bounded(cfg.git.repo_root(&canonical)).await {
            Ok(top) => Some(canonicalize_or(top).await),
            Err(CallError::Git(GitError::NotARepository(_))) => None,
            Err(CallError::Git(GitError::Bare(_))) => {
                return Err(Error::Blocked(Blocker::BareRepository));
            }
            Err(CallError::Git(GitError::NotFound(path))) => return Err(Error::NotFound(path)),
            Err(other) => return Err(other.into_error(Stage::Read, false)),
        };
        let init = match top {
            None => true,
            Some(top) => {
                let head = self
                    .bounded(cfg.git.head_commit(&top))
                    .await
                    .map_err(|e| e.into_error(Stage::Read, false))?;
                if let Some(head_commit) = head {
                    let head_ref = self
                        .bounded(cfg.git.head_ref(&top))
                        .await
                        .map_err(|e| e.into_error(Stage::Read, false))?;
                    return Ok(Check::HasCommits {
                        folder: canonical,
                        head_ref,
                        head_commit,
                    });
                }
                if top != canonical {
                    return Ok(Check::InsideRepository { root: top });
                }
                false
            }
        };
        let home = match &cfg.home {
            Some(home) => Some(home.clone()),
            None => std::env::home_dir(),
        };
        let home = match home {
            Some(home) => Some(canonicalize_or(home).await),
            None => None,
        };
        if let Some(reason) = guard::protected(&canonical, home.as_deref(), &guard::device_of) {
            return Ok(Check::Protected {
                folder: canonical,
                reason,
            });
        }
        Ok(Check::Offered {
            folder: canonical,
            init,
        })
    }

    /// The preview of the first commit at `folder` (17.3). Nothing is written in the folder or
    /// its `.git`. `cancel` stops it: git is killed and the attempt folder removed.
    pub(crate) async fn preview(
        &self,
        folder: &Path,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<Preview, Error> {
        let (folder, init) = match self.check(folder).await? {
            Check::Offered { folder, init } => (folder, init),
            Check::HasCommits { .. } => return Err(Error::Blocked(Blocker::HasCommits)),
            Check::InsideRepository { root } => {
                return Err(Error::Blocked(Blocker::InsideRepository { root }));
            }
            Check::Protected { reason, .. } => {
                return Err(Error::Blocked(Blocker::Protected { reason }));
            }
        };
        tokio::select! {
            () = cancel.cancelled() => Err(Error::Cancelled),
            preview = self.preview_at(&folder, init) => preview,
        }
    }

    /// Runs a git call under `git_timeout`.
    pub(crate) async fn bounded<T>(
        &self,
        call: impl std::future::Future<Output = Result<T, GitError>>,
    ) -> Result<T, CallError> {
        match tokio::time::timeout(self.cfg.git_timeout, call).await {
            Ok(result) => result.map_err(CallError::Git),
            Err(_) => Err(CallError::Timeout),
        }
    }
}

/// A git call that did not give a result.
#[derive(Debug)]
pub(crate) enum CallError {
    Timeout,
    Git(GitError),
}

impl CallError {
    /// The error a caller reports, a failure at `stage` for a git that ran and failed.
    pub(crate) fn into_error(self, stage: Stage, initialized: bool) -> Error {
        match self {
            Self::Timeout => Error::GitTimeout("git did not answer in time".to_owned()),
            Self::Git(GitError::Spawn { source, .. }) => Error::GitUnavailable(source.to_string()),
            Self::Git(GitError::Failed {
                command,
                status,
                stderr,
            }) => Error::Failed(Failure {
                stage,
                message: format!("`{command}` failed ({status})"),
                output: cut(&stderr),
                initialized,
            }),
            Self::Git(other) => Error::Failed(Failure {
                stage,
                message: other.to_string(),
                output: String::new(),
                initialized,
            }),
        }
    }
}

/// `text` cut at [`OUTPUT_LIMIT`] bytes on a character boundary.
pub(crate) fn cut(text: &str) -> String {
    if text.len() <= OUTPUT_LIMIT {
        return text.to_owned();
    }
    let mut end = OUTPUT_LIMIT;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

async fn canonicalize_or(path: PathBuf) -> PathBuf {
    tokio::fs::canonicalize(&path).await.unwrap_or(path)
}

/// An attempt's folder, `<data dir>/first-commit/<attempt id>/` (0700). Removed by
/// [`Attempt::finish`], or when dropped before the commit started (a dropped attempt that
/// reached the committing state stays, for recovery).
pub(crate) struct Attempt {
    path: PathBuf,
    id: String,
    keep: bool,
    /// The journal says a commit may exist: only [`Attempt::finish`] removes the folder, so
    /// a dropped future (the app quits, a cancel) is recovered like a crash.
    committing: bool,
    /// A test left the folder as a crash would.
    left: bool,
}

impl Attempt {
    pub(crate) async fn create(data_dir: &Path) -> std::io::Result<Self> {
        let id = uuid::Uuid::new_v4().simple().to_string();
        let root = data_dir.join("first-commit");
        tokio::fs::create_dir_all(&root).await?;
        let path = root.join(&id);
        tokio::fs::create_dir(&path).await?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            tokio::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).await?;
        }
        Ok(Self {
            path,
            id,
            keep: false,
            committing: false,
            left: false,
        })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn id(&self) -> &str {
        &self.id
    }

    /// From here on a drop keeps the folder: the commit may exist, and recovery decides.
    pub(crate) fn mark_committing(&mut self) {
        self.committing = true;
    }

    /// Removes the folder.
    pub(crate) async fn finish(mut self) {
        self.keep = true;
        if self.left {
            return;
        }
        if let Err(error) = tokio::fs::remove_dir_all(&self.path).await {
            tracing::warn!(%error, "could not remove a first commit attempt folder");
        }
    }

    /// Leaves the folder as it is, as a crash would.
    #[cfg(test)]
    pub(crate) fn leave(&mut self) {
        self.keep = true;
        self.left = true;
    }
}

impl Drop for Attempt {
    fn drop(&mut self) {
        if !self.keep && !self.committing {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
}

/// Milliseconds since the Unix epoch.
pub(crate) fn now_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
        })
}
