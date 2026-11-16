//! The commit (17.4) and its recovery (17.5).
//!
//! The thirteen steps of the spec are numbered in the comments of [`FirstCommitEngine::commit`].
//! Everything the commit writes goes to the folder's `.git` and the data dir; no step writes
//! the folder's files. Any failure from `git init` to the verification rolls back: the attempt
//! folder is deleted, the folder's index was never written, and a `.git` made by `git init`
//! stays (it holds no history), so the next attempt does not run `git init` again.

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use super::entries::Entries;
use super::journal::{Journal, State};
use super::stage::{hex, io_failure, token};
use super::{
    Attempt, Blocker, CallError, Check, Error, Failure, FirstCommitEngine, MESSAGE, Preview, Stage,
    cut, identity, now_millis,
};
use crate::git::{CommitFirstError, FirstCommitCall, StageEnv};

/// What the user confirmed (`make_first_commit`).
#[derive(Debug, Clone)]
pub(crate) struct CommitRequest {
    pub(crate) folder: PathBuf,
    pub(crate) token: String,
    pub(crate) name: String,
    pub(crate) email: String,
    pub(crate) files_checked: bool,
}

/// The commit Briareu made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Made {
    pub(crate) commit: String,
    pub(crate) branch: String,
    pub(crate) files: u32,
    /// Milliseconds since the Unix epoch.
    pub(crate) made_at: u64,
}

/// How a call of [`FirstCommitEngine::commit`] ended without an error.
#[derive(Debug)]
pub(crate) enum CommitOutcome {
    Committed(Made),
    /// The folder is not what the user confirmed: nothing was done (not even `git init`).
    Changed(Box<Preview>),
    /// The folder has a commit that is not Briareu's.
    AlreadyHasCommit {
        head_ref: Option<String>,
        head_commit: String,
    },
}

/// A commit that a crash interrupted and [`FirstCommitEngine::recover`] found complete. The
/// caller writes its note when none has the commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Completed {
    pub(crate) folder: PathBuf,
    pub(crate) made: Made,
}

/// What a recovery did.
#[derive(Debug, Default)]
pub(crate) struct Recovery {
    pub(crate) completed: Vec<Completed>,
    /// Attempts whose folder was left as it is (a parent, another tree, the folder gone).
    pub(crate) left_alone: u32,
}

impl FirstCommitEngine {
    /// Makes the first commit the user confirmed (17.4). The caller holds the folder's lock for
    /// the whole call.
    pub(crate) async fn commit(&self, request: &CommitRequest) -> Result<CommitOutcome, Error> {
        // 1. The identity checks: nothing is done on an error.
        let (name, email) =
            identity::check(&request.name, &request.email).map_err(Error::InvalidInput)?;
        // 2. The folder again: it may have got a commit, or stopped being offered.
        let (folder, init) = match self.check(&request.folder).await? {
            Check::Offered { folder, init } => (folder, init),
            Check::HasCommits {
                head_ref,
                head_commit,
                ..
            } => {
                return Ok(CommitOutcome::AlreadyHasCommit {
                    head_ref,
                    head_commit,
                });
            }
            Check::InsideRepository { root } => {
                return Err(Error::Blocked(Blocker::InsideRepository { root }));
            }
            Check::Protected { reason, .. } => {
                return Err(Error::Blocked(Blocker::Protected { reason }));
            }
        };
        // 3. The preview again: another token means nothing is done, not even `git init`.
        let preview = self.preview_at(&folder, init).await?;
        if preview.token != request.token {
            return Ok(CommitOutcome::Changed(Box::new(preview)));
        }
        // 4. Anything flagged needs the user's tick (rule 72).
        if !preview.flagged.is_empty() && !request.files_checked {
            return Err(Error::FilesNotChecked);
        }
        // 5. The journal.
        let mut attempt = Attempt::create(&self.cfg.data_dir)
            .await
            .map_err(|error| io_failure(Stage::Staging, &error))?;
        let mut journal = Journal {
            version: 1,
            attempt_id: attempt.id().to_owned(),
            folder: folder.clone(),
            init,
            branch: preview.branch.clone(),
            token: preview.token.clone(),
            state: State::Started,
            tree: None,
            index_before: None,
            files: preview.files,
            started_at: now_millis(),
        };
        journal
            .write(attempt.path())
            .await
            .map_err(|error| io_failure(Stage::Staging, &error))?;
        let result = self
            .commit_in(&mut attempt, &mut journal, &preview, &name, &email)
            .await;
        // 13. The attempt folder is deleted, success or rollback (a test fault leaves it).
        attempt.finish().await;
        result
    }

    async fn commit_in(
        &self,
        attempt: &mut Attempt,
        journal: &mut Journal,
        preview: &Preview,
        name: &str,
        email: &str,
    ) -> Result<CommitOutcome, Error> {
        let folder = preview.folder.as_path();
        let cfg = &self.cfg;
        let mut initialized = false;
        let failure = |stage: Stage, initialized: bool, message: String, output: &str| {
            Error::Failed(Failure {
                stage,
                message,
                output: cut(output),
                initialized,
            })
        };
        // 6. A plain folder gets `git init -q`, with nothing else: the user's
        //    `init.defaultBranch` and templates apply.
        if journal.init {
            self.run_ok(folder, &StageEnv::default(), &["init", "-q"], None, false)
                .await
                .map_err(|e| e.into_error(Stage::Init, false))?;
            initialized = true;
            journal.state = State::Initialized;
            journal
                .write(attempt.path())
                .await
                .map_err(|error| io_failure(Stage::Init, &error))?;
            self.fault_point(super::Fault::Init, attempt)?;
            let head = self
                .bounded(cfg.git.head_ref(folder))
                .await
                .map_err(|e| e.into_error(Stage::Init, initialized))?;
            if head.as_deref() != Some(preview.branch.as_str()) {
                return Ok(CommitOutcome::Changed(Box::new(
                    self.preview_at(folder, false).await?,
                )));
            }
        }
        // 7. The commit's private index: the entries the user had staged, `git add --all`,
        //    nested repositories out. The token recomputed from what was staged must be the
        //    confirmed one.
        let index = attempt.path().join("index");
        let env = StageEnv {
            index_file: Some(index.clone()),
            ..StageEnv::default()
        };
        let brought = if journal.init {
            Vec::new()
        } else {
            self.staged_listing(folder)
                .await
                .map_err(|e| e.into_error(Stage::Staging, initialized))?
        };
        let staged = self
            .stage_all(folder, &env, &brought, Stage::Staging, initialized)
            .await?;
        let branch = self
            .branch(folder, &StageEnv::default())
            .await
            .map_err(|e| e.into_error(Stage::Staging, initialized))?;
        let ignores = self
            .ignore_sources(folder, &StageEnv::default())
            .await
            .map_err(|e| e.into_error(Stage::Staging, initialized))?;
        let again = token(
            folder,
            journal.init,
            &branch,
            &staged.entries,
            &staged.nested,
            &ignores,
        );
        if again != journal.token {
            return Ok(CommitOutcome::Changed(Box::new(
                self.preview_at(folder, false).await?,
            )));
        }
        let files = Entries::new(staged.entries).count();
        self.fault_point(super::Fault::Staging, attempt)?;
        // 8. The tree, then the journal says what the commit must have.
        let tree = self
            .run_ok(folder, &env, &["write-tree"], None, false)
            .await
            .map_err(|e| e.into_error(Stage::Staging, initialized))?
            .line()
            .map_err(|e| CallError::Git(e).into_error(Stage::Staging, initialized))?;
        let git_dir = self
            .bounded(cfg.git.absolute_git_dir(folder))
            .await
            .map_err(|e| e.into_error(Stage::Staging, initialized))?;
        // The full name `HEAD` points at, kept for the rollback: `refs/heads/<short>` is wrong
        // for a `HEAD` outside `refs/heads/`.
        let reference = self
            .bounded(cfg.git.head_symbolic_ref(folder))
            .await
            .map_err(|e| e.into_error(Stage::Staging, initialized))?
            .ok_or_else(|| {
                failure(
                    Stage::Staging,
                    initialized,
                    "HEAD is detached".to_owned(),
                    "",
                )
            })?;
        journal.state = State::Committing;
        journal.tree = Some(tree.clone());
        journal.index_before = Some(index_fingerprint(&git_dir).await);
        journal.files = files;
        journal
            .write(attempt.path())
            .await
            .map_err(|error| io_failure(Stage::Commit, &error))?;
        // From here the commit may exist: a drop of this future keeps the attempt folder.
        attempt.mark_committing();
        // 9. The commit: the user's hooks and signing apply; the identity is only in the
        //    environment of this call.
        let call = FirstCommitCall {
            dir: folder,
            index_file: &index,
            name,
            email,
            message: MESSAGE,
            allow_empty: files == 0,
            timeout: cfg.commit_timeout,
        };
        let commit_error = cfg.git.commit_first(&call).await.err();
        let head = self.head(folder).await;
        let Some(commit) = head else {
            return Err(match commit_error {
                Some(CommitFirstError::Spawn(message)) => Error::GitUnavailable(message),
                Some(CommitFirstError::Failed { status, output }) => failure(
                    Stage::Commit,
                    initialized,
                    format!("git commit failed ({status})"),
                    &output,
                ),
                Some(CommitFirstError::TimedOut { output }) => failure(
                    Stage::Commit,
                    initialized,
                    format!(
                        "git commit did not finish in {} seconds and was stopped",
                        cfg.commit_timeout.as_secs()
                    ),
                    &output,
                ),
                None => failure(
                    Stage::Verify,
                    initialized,
                    "git reported success but the folder has no commit".to_owned(),
                    "",
                ),
            });
        };
        // 10. Verification: a commit with no parent and the previewed tree, or the ref goes
        //     back. After a commit error (a failing or slow post-commit hook, a timeout) the
        //     commit may still be Briareu's: it is checked the same way, and one that is not
        //     ours is left alone.
        let errored = commit_error.is_some();
        let parents = self
            .run_ok(
                folder,
                &StageEnv::default(),
                &["rev-list", "--parents", "-n", "1", &commit],
                None,
                true,
            )
            .await
            .map_err(|e| e.into_error(Stage::Verify, initialized))?
            .line()
            .map_err(|e| CallError::Git(e).into_error(Stage::Verify, initialized))?;
        let parent = parents.split_whitespace().nth(1).map(str::to_owned);
        if let Some(parent) = parent {
            if errored {
                // Someone committed while the command ran: not ours to roll back.
                return Ok(CommitOutcome::AlreadyHasCommit {
                    head_ref: Some(preview.branch.clone()),
                    head_commit: commit,
                });
            }
            // Briareu's commit never stays on top of someone's history.
            self.bounded(
                cfg.git
                    .update_ref_checked(folder, &reference, &parent, &commit),
            )
            .await
            .map_err(|e| e.into_error(Stage::Verify, initialized))?;
            return Ok(CommitOutcome::AlreadyHasCommit {
                head_ref: Some(preview.branch.clone()),
                head_commit: parent,
            });
        }
        let actual_tree = self
            .run_ok(
                folder,
                &StageEnv::default(),
                &["rev-parse", &format!("{commit}^{{tree}}")],
                None,
                true,
            )
            .await
            .map_err(|e| e.into_error(Stage::Verify, initialized))?
            .line()
            .map_err(|e| CallError::Git(e).into_error(Stage::Verify, initialized))?;
        if actual_tree != tree {
            if errored
                && !self
                    .is_ours(folder, &commit, name, email)
                    .await
                    .map_err(|e| e.into_error(Stage::Verify, initialized))?
            {
                return Ok(CommitOutcome::AlreadyHasCommit {
                    head_ref: Some(preview.branch.clone()),
                    head_commit: commit,
                });
            }
            // A hook changed the staged files. The old value makes this a no-op if the ref
            // moved again.
            if let Err(error) = self
                .bounded(cfg.git.delete_ref_checked(folder, &reference, &commit))
                .await
            {
                if let Some(head_commit) = self.head(folder).await
                    && head_commit != commit
                {
                    return Ok(CommitOutcome::AlreadyHasCommit {
                        head_ref: Some(preview.branch.clone()),
                        head_commit,
                    });
                }
                return Err(error.into_error(Stage::Verify, initialized));
            }
            return Err(failure(
                Stage::HookChangedFiles,
                initialized,
                "a git hook changed the files being committed, so Briareu removed its commit"
                    .to_owned(),
                "",
            ));
        }
        self.fault_point(super::Fault::Commit, attempt)?;
        // 11. The folder's index, so `git status` is clean.
        self.install_index(folder, &git_dir, journal.index_before.as_deref(), &commit)
            .await;
        self.fault_point(super::Fault::Index, attempt)?;
        // 12. The note is the caller's.
        Ok(CommitOutcome::Committed(Made {
            commit,
            branch: preview.branch.clone(),
            files,
            made_at: now_millis(),
        }))
    }

    /// Whether the parentless `commit` is the one this call made, though a hook changed its
    /// tree: same author as the typed identity and the subject [`MESSAGE`]. What another
    /// process committed meanwhile does not match both.
    async fn is_ours(
        &self,
        folder: &Path,
        commit: &str,
        name: &str,
        email: &str,
    ) -> Result<bool, CallError> {
        let output = self
            .run_ok(
                folder,
                &StageEnv::default(),
                &["log", "-1", "--format=%an%n%ae%n%s", commit],
                None,
                true,
            )
            .await?;
        let text = String::from_utf8_lossy(&output.stdout);
        let mut lines = text.lines();
        Ok(lines.next() == Some(name)
            && lines.next() == Some(email)
            && lines.next() == Some(MESSAGE))
    }

    /// The commit `HEAD` points at, if any.
    async fn head(&self, folder: &Path) -> Option<String> {
        self.bounded(self.cfg.git.head_commit(folder))
            .await
            .ok()
            .flatten()
    }

    /// Step 11: when the folder's index is still what it was before the commit, it becomes the
    /// commit's tree (`read-tree`, then a refresh); if the user staged something meanwhile, it
    /// is left alone. Never touches the working tree. A failure is logged: the commit exists.
    async fn install_index(
        &self,
        folder: &Path,
        git_dir: &Path,
        index_before: Option<&str>,
        commit: &str,
    ) {
        if index_before != Some(index_fingerprint(git_dir).await.as_str()) {
            tracing::info!("the folder's index changed during the first commit; left alone");
            return;
        }
        let env = StageEnv::default();
        let steps: [&[&str]; 2] = [&["read-tree", commit], &["update-index", "-q", "--refresh"]];
        for args in steps {
            if let Err(error) = self.run_ok(folder, &env, args, None, false).await {
                tracing::warn!(?error, "could not install the index after the first commit");
                return;
            }
        }
    }

    #[cfg(test)]
    fn fault_point(&self, point: super::Fault, attempt: &mut Attempt) -> Result<(), Error> {
        if self.fault == Some(point) {
            attempt.leave();
            return Err(Error::GitUnavailable(INJECTED.to_owned()));
        }
        Ok(())
    }

    #[cfg(not(test))]
    #[expect(
        clippy::unused_self,
        clippy::unnecessary_wraps,
        reason = "test fault points"
    )]
    fn fault_point(&self, _point: super::Fault, _attempt: &mut Attempt) -> Result<(), Error> {
        Ok(())
    }

    /// Finishes what a crash interrupted (17.5), for every attempt under `first-commit/`.
    pub(crate) async fn recover(&self) -> Recovery {
        let mut recovery = Recovery::default();
        let root = self.cfg.data_dir.join("first-commit");
        let Ok(mut dir) = tokio::fs::read_dir(&root).await else {
            return recovery;
        };
        while let Ok(Some(entry)) = dir.next_entry().await {
            let path = entry.path();
            if !entry.file_type().await.is_ok_and(|kind| kind.is_dir()) {
                continue;
            }
            match self.recover_one(&path).await {
                Recovered::Nothing => {}
                Recovered::Completed(done) => recovery.completed.push(done),
                Recovered::LeftAlone => recovery.left_alone += 1,
            }
            if let Err(error) = tokio::fs::remove_dir_all(&path).await {
                tracing::warn!(%error, "could not remove a first commit attempt folder");
            }
        }
        recovery
    }

    async fn recover_one(&self, attempt: &Path) -> Recovered {
        // No journal: a preview's leftover.
        let Some(journal) = Journal::read(attempt).await else {
            return Recovered::Nothing;
        };
        let folder = journal.folder.as_path();
        let head = match self.bounded(self.cfg.git.head_commit(folder)).await {
            Ok(head) => head,
            Err(error) => {
                tracing::warn!(?error, "first commit recovery: the folder cannot be read");
                return Recovered::LeftAlone;
            }
        };
        // No commit: nothing was committed (a `.git` from `git init` stays).
        let Some(commit) = head else {
            return Recovered::Nothing;
        };
        // A commit is Briareu's only when the journal reached the committing state: a tree
        // that happens to match proves nothing before the commit was started.
        if journal.state != State::Committing {
            tracing::warn!(
                "first commit recovery: the folder has a commit and the attempt never reached the commit; left as it is"
            );
            return Recovered::LeftAlone;
        }
        let complete = match self
            .complete_tree(folder, &commit, journal.tree.as_deref())
            .await
        {
            Ok(complete) => complete,
            Err(error) => {
                tracing::warn!(?error, "first commit recovery: the commit cannot be read");
                false
            }
        };
        if !complete {
            tracing::warn!(
                "first commit recovery: the folder has a commit that is not Briareu's; left as it is"
            );
            return Recovered::LeftAlone;
        }
        if let Ok(git_dir) = self.bounded(self.cfg.git.absolute_git_dir(folder)).await {
            self.install_index(folder, &git_dir, journal.index_before.as_deref(), &commit)
                .await;
        }
        Recovered::Completed(Completed {
            folder: journal.folder.clone(),
            made: Made {
                commit,
                branch: journal.branch.clone(),
                files: journal.files,
                made_at: now_millis(),
            },
        })
    }

    /// `commit` has no parent and the tree the journal recorded.
    async fn complete_tree(
        &self,
        folder: &Path,
        commit: &str,
        tree: Option<&str>,
    ) -> Result<bool, CallError> {
        let Some(tree) = tree else {
            return Ok(false);
        };
        let env = StageEnv::default();
        let parents = self
            .run_ok(
                folder,
                &env,
                &["rev-list", "--parents", "-n", "1", commit],
                None,
                true,
            )
            .await?
            .line()
            .map_err(CallError::Git)?;
        if parents.split_whitespace().count() > 1 {
            return Ok(false);
        }
        let actual = self
            .run_ok(
                folder,
                &env,
                &["rev-parse", &format!("{commit}^{{tree}}")],
                None,
                true,
            )
            .await?
            .line()
            .map_err(CallError::Git)?;
        Ok(actual == tree)
    }
}

enum Recovered {
    Nothing,
    Completed(Completed),
    LeftAlone,
}

/// The message of the error a fault point returns.
#[cfg(test)]
pub(super) const INJECTED: &str = "injected fault";

/// SHA-256 of the folder's `.git/index`, or `absent`.
async fn index_fingerprint(git_dir: &Path) -> String {
    match tokio::fs::read(git_dir.join("index")).await {
        Ok(bytes) => hex(&Sha256::digest(bytes)),
        Err(_) => "absent".to_owned(),
    }
}
