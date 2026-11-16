//! The first commit operations of the orchestrator (spec "apply-to-my-folder", Design 17.2,
//! 17.6 and 17.7).
//!
//! The engine in [`crate::first_commit`] works from git and the data dir only. This module adds
//! what needs the orchestrator:
//!
//! - the offer a repository refusal carries ([`FirstCommitOffer`], 17.2);
//! - the four operations (`preview_first_commit`, `first_commit_entries`,
//!   `cancel_first_commit_preview`, `make_first_commit`), all under the folder's pinned
//!   repository lock, the key every later orchestration of that repository uses, so a first
//!   commit never overlaps anything else Briareu does in the folder (17.7);
//! - the preview cache and the in-flight previews ([`State`]), in memory only: paths, modes and
//!   sizes, never content (17.7);
//! - the note of a made commit and its claim by the first orchestration created afterwards
//!   (17.6).
//!
//! The identity typed for the commit goes to the engine and nowhere else: it is not stored,
//! cached or logged.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio_util::sync::CancellationToken;

use super::{Inner, Orchestrator, OrchestratorError};
use crate::first_commit::{
    self, Check, CommitOutcome, CommitRequest, Entries, Entry, FirstCommitEngine, Made, Preview,
    Protected,
};
use crate::id::FirstCommitId;
use crate::store::read;
use crate::store::rows::FirstCommitRow;
use crate::store::unix_millis;
use crate::store::writer::WriteMsg;

/// A cached preview nobody used for this long is dropped on the next access (17.7).
pub(crate) const PREVIEW_IDLE: Duration = Duration::from_secs(30 * 60);
/// The most folders the cache keeps; the least recently used goes first (17.7).
pub(crate) const PREVIEW_FOLDERS: usize = 8;

/// What a repository refusal offers the user (17.2). Carried by
/// [`OrchestratorError::RepoNotGit`] and [`OrchestratorError::RepoNoCommits`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FirstCommitOffer {
    /// Briareu can make the first commit; `init` when `git init` is needed first.
    Offered { folder: PathBuf, init: bool },
    /// The folder is inside a repository with no commits whose top folder is `root`.
    InsideRepository { root: PathBuf },
    /// A folder Briareu never commits in (rule 59).
    ProtectedFolder { reason: Protected },
}

impl FirstCommitOffer {
    /// The offer of what the engine found; `None` when the folder has a commit after all (a
    /// commit made between the refusal and this check).
    fn from_check(check: Check) -> Option<Self> {
        match check {
            Check::Offered { folder, init } => Some(Self::Offered { folder, init }),
            Check::InsideRepository { root } => Some(Self::InsideRepository { root }),
            Check::Protected { reason, .. } => Some(Self::ProtectedFolder { reason }),
            Check::HasCommits { .. } => None,
        }
    }
}

/// A preview and when it was computed (Unix milliseconds).
#[derive(Debug, Clone)]
pub(crate) struct Previewed {
    pub(crate) preview: Preview,
    pub(crate) as_of: u64,
}

/// What `make_first_commit` ended with, when it was not an error.
#[derive(Debug)]
pub(crate) enum FirstCommitResult {
    Committed(Made),
    /// The folder is not what the user confirmed: nothing was done. The new preview is cached,
    /// so its entries can be read with its token.
    Changed(Box<Previewed>),
    /// The folder has a commit that is not Briareu's.
    AlreadyHasCommit {
        head_ref: Option<String>,
        head_commit: String,
    },
}

/// What the user confirmed in the first commit dialog.
#[derive(Debug, Clone)]
pub(crate) struct MakeFirstCommit {
    pub(crate) folder: PathBuf,
    pub(crate) token: String,
    pub(crate) name: String,
    pub(crate) email: String,
    pub(crate) files_checked: bool,
}

/// Why a first commit operation did not give its result.
#[derive(Debug, thiserror::Error)]
pub(crate) enum FirstCommitError {
    /// The engine refused, failed or was cancelled.
    #[error(transparent)]
    Engine(#[from] first_commit::Error),
    /// No cached preview of this folder has this token (another preview replaced it, or it was
    /// not used for 30 minutes): preview again.
    #[error("this preview expired")]
    PreviewExpired,
    /// The preview has no folder `dir`.
    #[error("{0:?} is not a folder of this preview")]
    DirNotFound(String),
    #[error(transparent)]
    Orchestrator(#[from] OrchestratorError),
}

// ---------------------------------------------------------------------------------------------
// The preview cache and the previews in flight
// ---------------------------------------------------------------------------------------------

struct Cached {
    token: String,
    entries: Arc<Entries>,
    last_used: Instant,
}

/// The preview cache and the cancellation of previews in flight, behind a `std::sync::Mutex` in
/// `Inner` that is never held across an await.
///
/// Keyed by the canonical folder. A preview replaces the folder's previous one, a commit removes
/// it, one nobody used for [`PREVIEW_IDLE`] is dropped, and at most [`PREVIEW_FOLDERS`] folders
/// are kept. Every method takes the time, so tests do not wait for the idle time.
#[derive(Default)]
pub(super) struct State {
    cache: HashMap<PathBuf, Cached>,
    /// One preview per folder at a time: the number of the running one and its token.
    in_flight: HashMap<PathBuf, (u64, CancellationToken)>,
    runs: u64,
}

impl State {
    fn expire(&mut self, now: Instant) {
        self.cache
            .retain(|_, cached| now.saturating_duration_since(cached.last_used) <= PREVIEW_IDLE);
    }

    /// Keeps `entries` as the preview of `folder`, replacing its previous one.
    pub(super) fn insert(
        &mut self,
        now: Instant,
        folder: PathBuf,
        token: String,
        entries: Arc<Entries>,
    ) {
        self.expire(now);
        self.cache.insert(
            folder.clone(),
            Cached {
                token,
                entries,
                last_used: now,
            },
        );
        while self.cache.len() > PREVIEW_FOLDERS {
            let oldest = self
                .cache
                .iter()
                .filter(|(key, _)| **key != folder)
                .min_by_key(|(_, cached)| cached.last_used)
                .map(|(key, _)| key.clone());
            let Some(oldest) = oldest else { break };
            self.cache.remove(&oldest);
        }
    }

    /// The entries of the cached preview of `folder` when it has `token`; counts as a use.
    pub(super) fn get(&mut self, now: Instant, folder: &Path, token: &str) -> Option<Arc<Entries>> {
        self.expire(now);
        let cached = self.cache.get_mut(folder)?;
        if cached.token != token {
            return None;
        }
        cached.last_used = now;
        Some(Arc::clone(&cached.entries))
    }

    pub(super) fn remove(&mut self, folder: &Path) {
        self.cache.remove(folder);
    }

    #[cfg(test)]
    pub(super) fn cached_folders(&self) -> usize {
        self.cache.len()
    }

    /// Starts a preview of `folder`: the one running is cancelled (one preview per folder at a
    /// time). Returns the number to [`Self::finish`] with and the token that cancels it.
    pub(super) fn begin(&mut self, folder: &Path) -> (u64, CancellationToken) {
        self.runs += 1;
        let token = CancellationToken::new();
        if let Some((_, previous)) = self
            .in_flight
            .insert(folder.to_path_buf(), (self.runs, token.clone()))
        {
            previous.cancel();
        }
        (self.runs, token)
    }

    /// Ends the preview `run`. A newer one that replaced it stays.
    pub(super) fn finish(&mut self, folder: &Path, run: u64) {
        if self
            .in_flight
            .get(folder)
            .is_some_and(|(current, _)| *current == run)
        {
            self.in_flight.remove(folder);
        }
    }

    /// Cancels the preview of `folder` running now; whether there was one.
    pub(super) fn cancel(&mut self, folder: &Path) -> bool {
        match self.in_flight.remove(folder) {
            Some((_, token)) => {
                token.cancel();
                true
            }
            None => false,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The operations
// ---------------------------------------------------------------------------------------------

impl Inner {
    /// The first commit engine, from the orchestrator's configuration.
    pub(super) fn first_commit_engine(&self) -> FirstCommitEngine {
        #[cfg(test)]
        if let Some(config) = self
            .first_commit_config
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
        {
            return FirstCommitEngine::new(config);
        }
        FirstCommitEngine::new(first_commit::Config::new(
            self.git.clone(),
            self.config.data_dir.clone(),
            self.config.timing.git_timeout,
            self.config.timing.first_commit_timeout,
        ))
    }

    fn first_commits(&self) -> std::sync::MutexGuard<'_, State> {
        self.first_commits
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The note of a first commit the orchestration being created at `repo_root` on
    /// `base_commit` shows (17.6): the newest unclaimed note of that top folder whose commit is
    /// the base commit or one of its ancestors. A note whose commit is not in the base's
    /// history (the user amended or replaced it) is not shown.
    ///
    /// A failure here never refuses the creation: the orchestration just has no note.
    pub(super) async fn first_commit_to_claim(
        &self,
        repo_root: &Path,
        base_commit: &str,
    ) -> Option<FirstCommitId> {
        let canonical = tokio::fs::canonicalize(repo_root)
            .await
            .unwrap_or_else(|_| repo_root.to_path_buf());
        let folder = canonical.to_string_lossy().into_owned();
        let candidates = match self
            .read(move |conn| read::first_commit_candidates(conn, &folder))
            .await
        {
            Ok(candidates) => candidates,
            Err(error) => {
                tracing::warn!(%error, "could not read the first commit notes of a folder");
                return None;
            }
        };
        for note in candidates {
            if note.commit_id == base_commit {
                return Some(note.id);
            }
            let limit = self.config.timing.git_timeout;
            let call = self
                .git
                .is_ancestor(&canonical, &note.commit_id, base_commit);
            match tokio::time::timeout(limit, call).await {
                Ok(Ok(true)) => return Some(note.id),
                Ok(Ok(false)) => {}
                Ok(Err(error)) => {
                    tracing::warn!(%error, "could not compare a first commit with the base commit");
                }
                Err(_) => tracing::warn!("comparing a first commit with the base commit timed out"),
            }
        }
        None
    }

    /// Records a first commit Briareu made. An existing note of the same folder and commit is
    /// kept as it is.
    pub(super) async fn note_first_commit(
        &self,
        folder: &Path,
        made: &Made,
    ) -> Result<(), OrchestratorError> {
        let row = FirstCommitRow {
            id: FirstCommitId::new(),
            folder: folder.to_string_lossy().into_owned(),
            commit_id: made.commit.clone(),
            branch: made.branch.clone(),
            files: made.files,
            made_at: made.made_at,
            orchestration_id: None,
            claimed_at: None,
        };
        let (ack, answer) = tokio::sync::oneshot::channel();
        self.send(WriteMsg::InsertFirstCommit { row, ack }).await?;
        answer.await.map_err(|_| OrchestratorError::ShutDown)??;
        Ok(())
    }
}

/// `folder` as the lock key and the cache key: canonical, like the path every later
/// orchestration of the repository uses.
async fn canonical(folder: &Path) -> Result<PathBuf, FirstCommitError> {
    tokio::fs::canonicalize(folder)
        .await
        .map_err(|_| first_commit::Error::NotFound(folder.to_path_buf()).into())
}

impl Orchestrator {
    /// The offer for the refusal of `path` (17.2): what the engine finds at the folder. `None`
    /// when it cannot tell (git failed, or the folder has a commit after all).
    pub(super) async fn first_commit_offer(&self, path: &Path) -> Option<FirstCommitOffer> {
        match self.inner.first_commit_engine().check(path).await {
            Ok(check) => FirstCommitOffer::from_check(check),
            Err(error) => {
                tracing::debug!(%error, "no first commit offer for the refused folder");
                None
            }
        }
    }

    /// What the first commit of `folder` would hold (17.3). Nothing is written in the folder or
    /// its `.git`. A new preview of a folder cancels the one running; the result is cached for
    /// [`Self::first_commit_entries`].
    ///
    /// Errors: [`first_commit::Error`] (`NotFound`, `Blocked`, `Failed` at stage `read`,
    /// `Cancelled`, `GitUnavailable`, `GitTimeout`).
    pub(crate) async fn preview_first_commit(
        &self,
        folder: &Path,
    ) -> Result<Previewed, FirstCommitError> {
        let inner = &self.inner;
        inner.ensure_running()?;
        let folder = canonical(folder).await?;
        let (run, cancel) = inner.first_commits().begin(&folder);
        let result = self.preview_under_lock(&folder, &cancel).await;
        inner.first_commits().finish(&folder, run);
        result
    }

    async fn preview_under_lock(
        &self,
        folder: &Path,
        cancel: &CancellationToken,
    ) -> Result<Previewed, FirstCommitError> {
        let inner = &self.inner;
        let lock = inner.registry().pinned_repo_lock(folder);
        // A commit of the folder may hold the lock for a long time (its hooks): a cancelled
        // preview stops waiting.
        let _guard = tokio::select! {
            () = cancel.cancelled() => return Err(first_commit::Error::Cancelled.into()),
            guard = lock.lock() => guard,
        };
        let preview = inner.first_commit_engine().preview(folder, cancel).await?;
        let previewed = Previewed {
            as_of: unix_millis(),
            preview,
        };
        inner.first_commits().insert(
            Instant::now(),
            folder.to_path_buf(),
            previewed.preview.token.clone(),
            Arc::clone(&previewed.preview.entries),
        );
        Ok(previewed)
    }

    /// The entries of the cached preview of `folder` with `token`: the children of `dir` (`""`
    /// is the top), or with `recursive` every file under it, folders left out. Computed from the
    /// cache; git is not asked again.
    ///
    /// Errors: [`FirstCommitError::PreviewExpired`] for another token, a replaced preview or one
    /// unused for 30 minutes; [`FirstCommitError::DirNotFound`] when the preview has no such
    /// folder.
    pub(crate) async fn first_commit_entries(
        &self,
        folder: &Path,
        token: &str,
        dir: &str,
        recursive: bool,
    ) -> Result<Vec<Entry>, FirstCommitError> {
        let inner = &self.inner;
        inner.ensure_running()?;
        // A folder that is gone cannot have a preview worth showing.
        let folder = canonical(folder)
            .await
            .map_err(|_| FirstCommitError::PreviewExpired)?;
        let entries = inner
            .first_commits()
            .get(Instant::now(), &folder, token)
            .ok_or(FirstCommitError::PreviewExpired)?;
        let found = if recursive {
            entries.recursive(dir)
        } else {
            entries.level(dir)
        };
        found.ok_or_else(|| FirstCommitError::DirNotFound(dir.to_owned()))
    }

    /// Cancels the preview of `folder` running now; whether there was one. The cancelled call
    /// answers `Cancelled` and its attempt folder is removed.
    pub(crate) async fn cancel_first_commit_preview(&self, folder: &Path) -> bool {
        let folder = canonical(folder)
            .await
            .unwrap_or_else(|_| folder.to_path_buf());
        self.inner.first_commits().cancel(&folder)
    }

    /// Makes the first commit the user confirmed (17.4), under the folder's pinned repository
    /// lock for the whole call, and records its note (17.6). A preview of the folder still
    /// running is cancelled first.
    ///
    /// A commit that was made is never turned into an error: when its note cannot be written
    /// the failure is logged and the orchestration that follows just shows no first commit.
    pub(crate) async fn make_first_commit(
        &self,
        request: MakeFirstCommit,
    ) -> Result<FirstCommitResult, FirstCommitError> {
        let inner = &self.inner;
        inner.ensure_running()?;
        let folder = canonical(&request.folder).await?;
        inner.first_commits().cancel(&folder);
        let lock = inner.registry().pinned_repo_lock(&folder);
        let _guard = lock.lock().await;
        let outcome = inner
            .first_commit_engine()
            .commit(&CommitRequest {
                folder: folder.clone(),
                token: request.token,
                name: request.name,
                email: request.email,
                files_checked: request.files_checked,
            })
            .await;
        match outcome {
            Ok(CommitOutcome::Committed(made)) => {
                inner.first_commits().remove(&folder);
                if let Err(error) = inner.note_first_commit(&folder, &made).await {
                    tracing::warn!(%error, commit = %made.commit, "the first commit was made but its note was not written");
                }
                Ok(FirstCommitResult::Committed(made))
            }
            Ok(CommitOutcome::Changed(preview)) => {
                let previewed = Previewed {
                    as_of: unix_millis(),
                    preview: *preview,
                };
                inner.first_commits().insert(
                    Instant::now(),
                    folder,
                    previewed.preview.token.clone(),
                    Arc::clone(&previewed.preview.entries),
                );
                Ok(FirstCommitResult::Changed(Box::new(previewed)))
            }
            Ok(CommitOutcome::AlreadyHasCommit {
                head_ref,
                head_commit,
            }) => {
                inner.first_commits().remove(&folder);
                Ok(FirstCommitResult::AlreadyHasCommit {
                    head_ref,
                    head_commit,
                })
            }
            Err(error) => {
                // Bad input leaves the preview valid; anything else may have changed the folder.
                if !matches!(
                    error,
                    first_commit::Error::InvalidInput(_) | first_commit::Error::FilesNotChecked
                ) {
                    inner.first_commits().remove(&folder);
                }
                Err(error.into())
            }
        }
    }
}
