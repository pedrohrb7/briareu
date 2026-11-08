//! The `git` CLI behind a typed async API (spec 6): repository checks, dirty state, worktrees and
//! the files a worker changed.
//!
//! The CLI is used instead of a library so worktrees behave exactly as if the user had created
//! them (same config, hooks, filters). All parsing is on `-z` porcelain output, which is never
//! quoted. Paths are decoded as UTF-8; a path that is not valid UTF-8 is a [`GitError::NonUtf8Path`]
//! (the app's paths are `String`s end to end, so there is no faithful lossy fallback).
//!
//! Known limitations: submodules are not initialized in worktrees, and the repository's
//! `post-checkout` hook runs during [`Git::add_worktree`] as it would for the user.

use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use serde::{Deserialize, Serialize};
use tokio::process::Command;

use crate::log::{ChangedFile, ChangedFileStatus};

/// Variables that select which repository git operates on. They are removed from every child so
/// a git hook (or wrapper) that runs Orquestra cannot redirect its calls to another repository.
pub(crate) const REPOSITORY_ENV: [&str; 8] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_NAMESPACE",
    "GIT_CEILING_DIRECTORIES",
];

/// Why a git operation failed.
#[derive(Debug, thiserror::Error)]
pub(crate) enum GitError {
    /// The path does not exist (or is not a directory).
    #[error("path does not exist or is not a directory: {}", .0.display())]
    NotFound(PathBuf),
    /// The path is not inside a git repository.
    #[error("not a git repository: {}", .0.display())]
    NotARepository(PathBuf),
    /// A bare repository has no working tree to branch worktrees from.
    #[error("bare repository (no working tree): {}", .0.display())]
    Bare(PathBuf),
    /// The git program could not be started.
    #[error("could not start `{program}`: {source}")]
    Spawn {
        program: String,
        #[source]
        source: io::Error,
    },
    /// git ran and failed.
    #[error("`{command}` failed ({status}): {stderr}")]
    Failed {
        /// The full command line, for the message shown to the user.
        command: String,
        /// `exit code N` or `killed by a signal`.
        status: String,
        /// git's stderr, trimmed.
        stderr: String,
    },
    /// git printed a path that is not valid UTF-8.
    #[error("path is not valid UTF-8: {0}")]
    NonUtf8Path(String),
    /// git printed something this module does not understand.
    #[error("unexpected output from `{command}`: {detail}")]
    UnexpectedOutput { command: String, detail: String },
}

/// The git CLI.
#[derive(Debug, Clone)]
pub(crate) struct Git {
    program: PathBuf,
    /// Extra environment for every call. Always empty in production; tests use it to isolate git
    /// from the machine's configuration.
    env: Vec<(OsString, OsString)>,
}

impl Default for Git {
    fn default() -> Self {
        Self::new("git")
    }
}

/// What one finished git call produced.
struct Output {
    status: Option<i32>,
    stdout: Vec<u8>,
    stderr: String,
    command: String,
}

impl Output {
    fn success(&self) -> bool {
        self.status == Some(0)
    }

    fn failed(self) -> GitError {
        let status = match self.status {
            Some(code) => format!("exit code {code}"),
            None => "killed by a signal".to_owned(),
        };
        GitError::Failed {
            command: self.command,
            status,
            stderr: self.stderr,
        }
    }

    fn unexpected(&self, detail: impl Into<String>) -> GitError {
        GitError::UnexpectedOutput {
            command: self.command.clone(),
            detail: detail.into(),
        }
    }

    /// stdout as one trimmed UTF-8 line.
    fn line(&self) -> Result<String, GitError> {
        let text = decode(&self.stdout)?;
        Ok(text.trim_end_matches(['\n', '\r']).to_owned())
    }
}

/// Decode git's bytes as UTF-8.
fn decode(bytes: &[u8]) -> Result<String, GitError> {
    String::from_utf8(bytes.to_vec())
        .map_err(|e| GitError::NonUtf8Path(String::from_utf8_lossy(e.as_bytes()).into_owned()))
}

/// Split NUL-terminated output into fields (no empty trailing field).
fn nul_fields(bytes: &[u8]) -> Result<Vec<String>, GitError> {
    bytes
        .split(|b| *b == 0)
        .filter(|field| !field.is_empty())
        .map(decode)
        .collect()
}

impl Git {
    /// A git client running `program` (a name looked up in `PATH`, or a path).
    pub(crate) fn new(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            env: Vec::new(),
        }
    }

    /// A client whose calls also see `env`. Tests use it to hide the machine's git configuration.
    #[cfg(test)]
    fn with_env(mut self, env: &[(&str, &OsStr)]) -> Self {
        self.env = env
            .iter()
            .map(|(name, value)| (OsString::from(name), (*value).to_owned()))
            .collect();
        self
    }

    /// The command for one call: no shell, no color, never prompting, `C` locale, and without the
    /// inherited variables that select a repository. `read_only` adds `GIT_OPTIONAL_LOCKS=0` so
    /// Orquestra never contends with a worker's own git use.
    fn command(&self, dir: Option<&Path>, args: &[&OsStr], read_only: bool) -> Command {
        let mut cmd = Command::new(&self.program);
        cmd.arg("-c").arg("color.ui=false");
        if let Some(dir) = dir {
            cmd.arg("-C").arg(dir);
        }
        cmd.args(args);
        for name in REPOSITORY_ENV {
            cmd.env_remove(name);
        }
        cmd.env("GIT_TERMINAL_PROMPT", "0").env("LC_ALL", "C");
        cmd.envs(self.env.iter().map(|(name, value)| (name, value)));
        if read_only {
            cmd.env("GIT_OPTIONAL_LOCKS", "0");
        }
        cmd.stdin(Stdio::null()).kill_on_drop(true);
        cmd
    }

    async fn run(
        &self,
        dir: Option<&Path>,
        args: &[&OsStr],
        read_only: bool,
    ) -> Result<Output, GitError> {
        let mut cmd = self.command(dir, args, read_only);
        let command = describe(cmd.as_std());
        let output = cmd.output().await.map_err(|source| GitError::Spawn {
            program: self.program.display().to_string(),
            source,
        })?;
        Ok(Output {
            status: output.status.code(),
            stdout: output.stdout,
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
            command,
        })
    }

    /// Run a read-only call and require exit 0.
    async fn read(&self, dir: &Path, args: &[&str]) -> Result<Output, GitError> {
        let args: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
        let output = self.run(Some(dir), &args, true).await?;
        if output.success() {
            Ok(output)
        } else {
            Err(output.failed())
        }
    }

    /// `git --version` output, for example `git version 2.55.0`.
    pub(crate) async fn version(&self) -> Result<String, GitError> {
        let output = self.run(None, &[OsStr::new("--version")], true).await?;
        if !output.success() {
            return Err(output.failed());
        }
        output.line()
    }

    /// The top level of the working tree containing `path`.
    ///
    /// `NotFound` when `path` is not an existing directory, `NotARepository` outside a
    /// repository, `Bare` for a bare repository (or the inside of a `.git` directory).
    pub(crate) async fn repo_root(&self, path: &Path) -> Result<PathBuf, GitError> {
        // A stat call, cheap enough not to need the blocking pool.
        if !path.is_dir() {
            return Err(GitError::NotFound(path.to_owned()));
        }
        let bare = self
            .run(
                Some(path),
                &[OsStr::new("rev-parse"), OsStr::new("--is-bare-repository")],
                true,
            )
            .await?;
        if !bare.success() {
            return Err(not_a_repository(bare, path));
        }
        match bare.line()?.as_str() {
            "true" => return Err(GitError::Bare(path.to_owned())),
            "false" => {}
            other => return Err(bare.unexpected(format!("expected true or false, got {other:?}"))),
        }
        let top = self
            .run(
                Some(path),
                &[OsStr::new("rev-parse"), OsStr::new("--show-toplevel")],
                true,
            )
            .await?;
        if !top.success() {
            // Inside a `.git` directory: a repository, but no working tree.
            if top.stderr.contains("work tree") {
                return Err(GitError::Bare(path.to_owned()));
            }
            return Err(not_a_repository(top, path));
        }
        Ok(PathBuf::from(top.line()?))
    }

    /// The commit `HEAD` points at, or `None` when the repository has no commits.
    pub(crate) async fn head_commit(&self, root: &Path) -> Result<Option<String>, GitError> {
        let args = ["rev-parse", "--verify", "--quiet", "HEAD^{commit}"].map(OsStr::new);
        let output = self.run(Some(root), &args, true).await?;
        match output.status {
            Some(0) => Ok(Some(output.line()?)),
            Some(1) => Ok(None),
            _ => Err(output.failed()),
        }
    }

    /// The short name of the checked-out branch, or `None` when `HEAD` is detached.
    pub(crate) async fn head_ref(&self, root: &Path) -> Result<Option<String>, GitError> {
        let args = ["symbolic-ref", "--quiet", "--short", "HEAD"].map(OsStr::new);
        let output = self.run(Some(root), &args, true).await?;
        match output.status {
            Some(0) => Ok(Some(output.line()?)),
            Some(1) => Ok(None),
            _ => Err(output.failed()),
        }
    }

    /// Paths with uncommitted changes, untracked files included (ignored files are not): the
    /// total count and the first `limit` paths. A rename counts once and is reported by its new
    /// path.
    pub(crate) async fn dirty_paths(
        &self,
        root: &Path,
        limit: usize,
    ) -> Result<(usize, Vec<String>), GitError> {
        let output = self
            .read(
                root,
                &["status", "--porcelain=v1", "-z", "--untracked-files=normal"],
            )
            .await?;
        let mut fields = nul_fields(&output.stdout)?.into_iter();
        let mut total = 0;
        let mut paths = Vec::new();
        while let Some(entry) = fields.next() {
            let mut chars = entry.chars();
            let (x, y) = (chars.next(), chars.next());
            let path = entry
                .get(3..)
                .filter(|_| chars.next() == Some(' '))
                .ok_or_else(|| output.unexpected(format!("malformed entry {entry:?}")))?;
            if matches!(x, Some('R' | 'C')) || matches!(y, Some('R' | 'C')) {
                // The original path follows as its own field.
                fields
                    .next()
                    .ok_or_else(|| output.unexpected("rename without its original path"))?;
            }
            total += 1;
            if paths.len() < limit {
                paths.push(path.to_owned());
            }
        }
        Ok((total, paths))
    }

    /// Whether the local branch `branch` exists.
    pub(crate) async fn branch_exists(&self, root: &Path, branch: &str) -> Result<bool, GitError> {
        let reference = format!("refs/heads/{branch}");
        let args = ["show-ref", "--verify", "--quiet", reference.as_str()].map(OsStr::new);
        let output = self.run(Some(root), &args, true).await?;
        match output.status {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => Err(output.failed()),
        }
    }

    /// Create `branch` at `base` and check it out in a new worktree at `path`.
    ///
    /// Runs only `git worktree add -b <branch> <path> <base>`, with no pre-check: git itself
    /// refuses an existing branch and a non-empty existing path, and nothing is overwritten.
    /// git creates missing parent directories of `path` (verified by a test) and reuses an
    /// existing empty directory. When `path` exists and is not empty, git refuses but (observed
    /// with git 2.55) has already created `branch`, so a failed call can leave the new branch
    /// behind; the caller pre-checks the path to avoid that. The repository's `post-checkout`
    /// hook runs.
    pub(crate) async fn add_worktree(
        &self,
        root: &Path,
        path: &Path,
        branch: &str,
        base: &str,
    ) -> Result<(), GitError> {
        let args = [
            OsStr::new("worktree"),
            OsStr::new("add"),
            OsStr::new("-b"),
            OsStr::new(branch),
            path.as_os_str(),
            OsStr::new(base),
        ];
        let output = self.run(Some(root), &args, false).await?;
        if output.success() {
            Ok(())
        } else {
            Err(output.failed())
        }
    }

    /// Files that differ from `base` in `worktree`: commits on the branch, staged and unstaged
    /// changes, plus untracked files (reported as added; ignored files are not). Sorted by path.
    pub(crate) async fn changed_files(
        &self,
        worktree: &Path,
        base: &str,
    ) -> Result<Vec<ChangedFile>, GitError> {
        let tracked = self
            .read(
                worktree,
                &[
                    "diff",
                    "--name-status",
                    "-z",
                    "--no-renames",
                    "--no-ext-diff",
                    base,
                    "--",
                ],
            )
            .await?;
        let untracked = self
            .read(
                worktree,
                &["ls-files", "--others", "--exclude-standard", "-z"],
            )
            .await?;

        let mut files = parse_name_status(&tracked)?;
        for path in nul_fields(&untracked.stdout)? {
            files.push(ChangedFile {
                path,
                status: ChangedFileStatus::Added,
            });
        }
        files.sort_by(|a, b| a.path.cmp(&b.path));
        files.dedup_by(|a, b| a.path == b.path);
        Ok(files)
    }
}

/// Parses `git diff --name-status -z --no-renames` output.
fn parse_name_status(output: &Output) -> Result<Vec<ChangedFile>, GitError> {
    let mut files = Vec::new();
    let mut fields = nul_fields(&output.stdout)?.into_iter();
    while let Some(letter) = fields.next() {
        let status = match letter.as_str() {
            "A" => ChangedFileStatus::Added,
            "M" => ChangedFileStatus::Modified,
            "D" => ChangedFileStatus::Deleted,
            "T" => ChangedFileStatus::TypeChanged,
            other => {
                return Err(output.unexpected(format!("unknown status letter {other:?}")));
            }
        };
        let path = fields
            .next()
            .ok_or_else(|| output.unexpected("status letter without a path"))?;
        files.push(ChangedFile { path, status });
    }
    Ok(files)
}

/// The identity Orquestra commits with when the repository has none configured (spec 6.2).
const FALLBACK_NAME: &str = "Orquestra";
const FALLBACK_EMAIL: &str = "orquestra@localhost";

/// How one file changed between two commits (`git diff --numstat`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct NumstatEntry {
    pub(crate) path: String,
    /// Lines added; `None` for a binary file.
    pub(crate) added: Option<u64>,
    /// Lines removed; `None` for a binary file.
    pub(crate) removed: Option<u64>,
}

/// One file's diff, possibly cut.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileDiff {
    pub(crate) text: String,
    /// The diff was longer than the limit and `text` is its beginning.
    pub(crate) truncated: bool,
}

/// What a merge did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MergeOutcome {
    /// The merge went through; `tip` is the checked-out commit afterwards (unchanged when the
    /// branch was already merged).
    Merged { tip: String },
    /// The merge would conflict. It was aborted: the branch, the index and the working tree are
    /// as they were.
    Conflicts { files: Vec<String> },
}

/// Whether the repository's merge hooks run during a merge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Hooks {
    /// Orquestra's own merges into the orchestration branch (`--no-verify`).
    Skip,
    /// The merge into the user's branch (rule 39): the user's hooks apply.
    Run,
}

#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "phase 2a step 5: the runner (step 6) and the conductor (steps 9 to 11) are the first callers"
    )
)]
impl Git {
    /// Create `branch` at `base` without checking it out: `git branch <branch> <base>`. git
    /// refuses an existing branch, and nothing is changed then.
    pub(crate) async fn create_branch(
        &self,
        root: &Path,
        branch: &str,
        base: &str,
    ) -> Result<(), GitError> {
        self.mutate(root, &["branch", "--", branch, base]).await
    }

    /// Check an existing `branch` out in a new worktree at `path`: `git worktree add <path>
    /// <branch>`. git refuses a branch that is checked out elsewhere and a non-empty path. The
    /// repository's `post-checkout` hook runs.
    pub(crate) async fn add_worktree_on_branch(
        &self,
        root: &Path,
        path: &Path,
        branch: &str,
    ) -> Result<(), GitError> {
        let args = [
            OsStr::new("worktree"),
            OsStr::new("add"),
            path.as_os_str(),
            OsStr::new(branch),
        ];
        let output = self.run(Some(root), &args, false).await?;
        if output.success() {
            Ok(())
        } else {
            Err(output.failed())
        }
    }

    /// The commit the local `branch` points at, or `None` when the branch does not exist.
    pub(crate) async fn branch_tip(
        &self,
        root: &Path,
        branch: &str,
    ) -> Result<Option<String>, GitError> {
        let spec = format!("{}^{{commit}}", branch_ref(branch));
        let args = ["rev-parse", "--verify", "--quiet", spec.as_str()].map(OsStr::new);
        let output = self.run(Some(root), &args, true).await?;
        match output.status {
            Some(0) => Ok(Some(output.line()?)),
            Some(1) => Ok(None),
            _ => Err(output.failed()),
        }
    }

    /// Commit whatever is uncommitted in `worktree` (rule 17): modified, deleted and untracked
    /// files (ignored files are not). Returns the new commit, or `None` when the worktree was
    /// clean. The repository's hooks are skipped (`--no-verify`) and signing is off; the commit
    /// uses the configured identity or `Orquestra <orquestra@localhost>`.
    pub(crate) async fn commit_leftovers(
        &self,
        worktree: &Path,
        message: &str,
    ) -> Result<Option<String>, GitError> {
        let status = self
            .read(worktree, &["status", "--porcelain=v1", "-z"])
            .await?;
        if status.stdout.is_empty() {
            return Ok(None);
        }
        self.mutate(worktree, &["add", "-A"]).await?;
        // `add -A` can stage nothing new (for example a path that only differs in ignored
        // state): git would then refuse an empty commit.
        let staged = self
            .run(
                Some(worktree),
                &["diff", "--cached", "--quiet"].map(OsStr::new),
                true,
            )
            .await?;
        match staged.status {
            Some(0) => return Ok(None),
            Some(1) => {}
            _ => return Err(staged.failed()),
        }
        let mut args = self.identity_flags(worktree).await?;
        args.extend(["-c", "commit.gpgsign=false"].map(str::to_owned));
        args.extend(["commit", "--no-verify", "-m", message].map(str::to_owned));
        self.mutate(worktree, &args).await?;
        self.head_commit(worktree)
            .await?
            .map(Some)
            .ok_or_else(|| GitError::UnexpectedOutput {
                command: "git commit".to_owned(),
                detail: "no HEAD after the commit".to_owned(),
            })
    }

    /// How many commits `branch` has that `base` does not: `git rev-list --count
    /// <base>..<branch>`.
    pub(crate) async fn commits_ahead(
        &self,
        root: &Path,
        base: &str,
        branch: &str,
    ) -> Result<u64, GitError> {
        let range = format!("{base}..{}", branch_ref(branch));
        let output = self
            .read(root, &["rev-list", "--count", range.as_str()])
            .await?;
        let text = output.line()?;
        text.trim()
            .parse()
            .map_err(|_| output.unexpected(format!("expected a count, got {text:?}")))
    }

    /// Lines added and removed per file between `base` and `branch`, sorted by path as git
    /// prints them. Renames are not detected (a rename is a delete plus an add).
    pub(crate) async fn numstat(
        &self,
        root: &Path,
        base: &str,
        branch: &str,
    ) -> Result<Vec<NumstatEntry>, GitError> {
        let branch = branch_ref(branch);
        let output = self
            .read(
                root,
                &[
                    "diff",
                    "--numstat",
                    "-z",
                    "--no-renames",
                    "--no-ext-diff",
                    base,
                    branch.as_str(),
                    "--",
                ],
            )
            .await?;
        nul_fields(&output.stdout)?
            .into_iter()
            .map(|record| {
                let mut parts = record.splitn(3, '\t');
                let (Some(added), Some(removed), Some(path)) =
                    (parts.next(), parts.next(), parts.next())
                else {
                    return Err(output.unexpected(format!("malformed numstat {record:?}")));
                };
                let count = |text: &str| -> Result<Option<u64>, GitError> {
                    if text == "-" {
                        return Ok(None);
                    }
                    text.parse()
                        .map(Some)
                        .map_err(|_| output.unexpected(format!("malformed numstat {record:?}")))
                };
                Ok(NumstatEntry {
                    path: path.to_owned(),
                    added: count(added)?,
                    removed: count(removed)?,
                })
            })
            .collect()
    }

    /// The files that differ between the commit `base` and the tip of `branch`, sorted by path:
    /// `git diff --name-status` between the two commits, so untracked or ignored files in a
    /// worktree never show up. Renames are not detected.
    pub(crate) async fn changed_files_between(
        &self,
        root: &Path,
        base: &str,
        branch: &str,
    ) -> Result<Vec<ChangedFile>, GitError> {
        let branch = branch_ref(branch);
        let output = self
            .read(
                root,
                &[
                    "diff",
                    "--name-status",
                    "-z",
                    "--no-renames",
                    "--no-ext-diff",
                    base,
                    branch.as_str(),
                    "--",
                ],
            )
            .await?;
        let mut files = parse_name_status(&output)?;
        files.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(files)
    }

    /// The diff of one file between `base` and `branch`, cut to `max_bytes` (on a character
    /// boundary). `path` is taken literally: no pathspec magic or globs.
    pub(crate) async fn file_diff(
        &self,
        root: &Path,
        base: &str,
        branch: &str,
        path: &str,
        max_bytes: usize,
    ) -> Result<FileDiff, GitError> {
        let branch = branch_ref(branch);
        let output = self
            .read(
                root,
                &[
                    "--literal-pathspecs",
                    "diff",
                    "--no-ext-diff",
                    "--no-textconv",
                    base,
                    branch.as_str(),
                    "--",
                    path,
                ],
            )
            .await?;
        let truncated = output.stdout.len() > max_bytes;
        let mut end = output.stdout.len().min(max_bytes);
        // Never cut inside a UTF-8 sequence (continuation bytes are 0b10xx_xxxx).
        while end > 0 && end < output.stdout.len() && (output.stdout[end] & 0xC0) == 0x80 {
            end -= 1;
        }
        Ok(FileDiff {
            text: String::from_utf8_lossy(&output.stdout[..end]).into_owned(),
            truncated,
        })
    }

    /// Merge `branch` into what is checked out in `dir`: `git merge --no-ff --no-edit -m
    /// <message> <branch>` (spec 6.3 and 6.6).
    ///
    /// A conflict is not an error: the merge is aborted, `HEAD` is verified to be where it was,
    /// and the conflicted files are returned. Any other refusal (for example an untracked file
    /// in the way) is an `Err` with git's message, after the same abort and check. So on
    /// anything but [`MergeOutcome::Merged`] the branch and the working tree are unchanged.
    pub(crate) async fn merge_branch(
        &self,
        dir: &Path,
        branch: &str,
        message: &str,
        hooks: Hooks,
    ) -> Result<MergeOutcome, GitError> {
        let Some(before) = self.head_commit(dir).await? else {
            return Err(GitError::UnexpectedOutput {
                command: "git merge".to_owned(),
                detail: "the checkout has no commits".to_owned(),
            });
        };
        let target = branch_ref(branch);
        let mut args = self.identity_flags(dir).await?;
        // Orquestra's own merges never wait for a signing prompt; the user's branch follows the
        // user's configuration.
        if hooks == Hooks::Skip {
            args.extend(["-c", "commit.gpgsign=false"].map(str::to_owned));
        }
        args.extend(["merge", "--no-ff", "--no-edit"].map(str::to_owned));
        if hooks == Hooks::Skip {
            args.push("--no-verify".to_owned());
        }
        args.extend(["-m".to_owned(), message.to_owned(), target]);
        let refs: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
        let merge = self.run(Some(dir), &refs, false).await?;
        if merge.success() {
            let tip = self.head_commit(dir).await?;
            return tip
                .map(|tip| MergeOutcome::Merged { tip })
                .ok_or_else(|| merge.unexpected("no HEAD after the merge"));
        }

        let unmerged = self
            .read(dir, &["diff", "--name-only", "-z", "--diff-filter=U"])
            .await?;
        let files = nul_fields(&unmerged.stdout)?;
        let in_progress = self
            .run(
                Some(dir),
                &["rev-parse", "--quiet", "--verify", "MERGE_HEAD"].map(OsStr::new),
                true,
            )
            .await?;
        if in_progress.success() {
            self.mutate(dir, &["merge", "--abort"]).await?;
        }
        let after = self.head_commit(dir).await?;
        if after.as_deref() != Some(before.as_str()) {
            return Err(merge.unexpected(format!(
                "HEAD moved from {before} to {} during a refused merge",
                after.as_deref().unwrap_or("nothing")
            )));
        }
        if files.is_empty() {
            Err(merge.failed())
        } else {
            Ok(MergeOutcome::Conflicts { files })
        }
    }

    /// Remove the worktree at `path` even when it has changes, then prune stale worktree records.
    pub(crate) async fn remove_worktree(&self, root: &Path, path: &Path) -> Result<(), GitError> {
        let args = [
            OsStr::new("worktree"),
            OsStr::new("remove"),
            OsStr::new("--force"),
            path.as_os_str(),
        ];
        let output = self.run(Some(root), &args, false).await?;
        if !output.success() {
            return Err(output.failed());
        }
        self.mutate(root, &["worktree", "prune"]).await
    }

    /// Delete a local branch even when it is not merged: `git branch -D`.
    pub(crate) async fn delete_branch(&self, root: &Path, branch: &str) -> Result<(), GitError> {
        self.mutate(root, &["branch", "-D", "--", branch]).await
    }

    /// Run a write call and require exit 0.
    async fn mutate<S: AsRef<OsStr>>(&self, dir: &Path, args: &[S]) -> Result<(), GitError> {
        let args: Vec<&OsStr> = args.iter().map(AsRef::as_ref).collect();
        let output = self.run(Some(dir), &args, false).await?;
        if output.success() {
            Ok(())
        } else {
            Err(output.failed())
        }
    }

    /// `-c user.name=...` and `-c user.email=...` for each of the two that the repository (or the
    /// user's global configuration) does not set, so Orquestra's commits never fail for lack of
    /// an identity and never override one.
    async fn identity_flags(&self, dir: &Path) -> Result<Vec<String>, GitError> {
        let mut flags = Vec::new();
        for (key, fallback) in [("user.name", FALLBACK_NAME), ("user.email", FALLBACK_EMAIL)] {
            let args = ["config", "--get", key].map(OsStr::new);
            let output = self.run(Some(dir), &args, true).await?;
            match output.status {
                Some(0) if !output.line()?.trim().is_empty() => {}
                Some(0 | 1) => flags.extend(["-c".to_owned(), format!("{key}={fallback}")]),
                _ => return Err(output.failed()),
            }
        }
        Ok(flags)
    }
}

/// The full ref of a local branch, so a tag with the same name can never be picked instead.
fn branch_ref(branch: &str) -> String {
    format!("refs/heads/{branch}")
}

/// `exit 128` with "not a git repository" is the typed error; any other failure keeps git's text.
fn not_a_repository(output: Output, path: &Path) -> GitError {
    if output.status == Some(128) && output.stderr.contains("not a git repository") {
        GitError::NotARepository(path.to_owned())
    } else {
        output.failed()
    }
}

/// The command line as shown to the user.
fn describe(cmd: &std::process::Command) -> String {
    std::iter::once(cmd.get_program())
        .chain(cmd.get_args())
        .map(|part| part.to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::process::Command as StdCommand;

    use tempfile::TempDir;

    use super::*;

    const IDENTITY: [&str; 4] = ["-c", "user.name=Test", "-c", "user.email=test@example.com"];

    /// Run plain git for test setup; panics on failure.
    fn git(dir: &Path, args: &[&str]) -> String {
        let output = StdCommand::new("git")
            .args(IDENTITY)
            .args([
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("LC_ALL", "C")
            .output()
            .expect("git runs");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).expect("utf-8 output")
    }

    fn write(dir: &Path, name: &str, content: &str) {
        let path = dir.join(name);
        fs::create_dir_all(path.parent().expect("has parent")).expect("mkdir");
        fs::write(path, content).expect("write");
    }

    /// A repository on `main` with one commit containing `a.txt`.
    fn repo() -> (TempDir, PathBuf) {
        let tmp = TempDir::new().expect("tempdir");
        let root = tmp.path().join("repo");
        fs::create_dir(&root).expect("mkdir");
        git(&root, &["init", "--initial-branch=main"]);
        write(&root, "a.txt", "one\n");
        git(&root, &["add", "."]);
        git(&root, &["commit", "-m", "first"]);
        let root = root.canonicalize().expect("canonical");
        (tmp, root)
    }

    fn head(root: &Path) -> String {
        git(root, &["rev-parse", "HEAD"]).trim().to_owned()
    }

    fn file(path: &str, status: ChangedFileStatus) -> ChangedFile {
        ChangedFile {
            path: path.to_owned(),
            status,
        }
    }

    #[tokio::test]
    async fn version_reports_git() {
        let version = Git::default().version().await.expect("version");
        assert!(version.starts_with("git version"), "{version}");
    }

    #[tokio::test]
    async fn missing_program_is_a_spawn_error() {
        let err = Git::new("/nonexistent/git-binary")
            .version()
            .await
            .expect_err("must fail");
        assert!(matches!(err, GitError::Spawn { .. }), "{err:?}");
    }

    #[tokio::test]
    async fn repo_root_missing_path() {
        let tmp = TempDir::new().expect("tempdir");
        let err = Git::default()
            .repo_root(&tmp.path().join("nope"))
            .await
            .expect_err("must fail");
        assert!(matches!(err, GitError::NotFound(_)), "{err:?}");
    }

    #[tokio::test]
    async fn repo_root_not_a_repository() {
        let tmp = TempDir::new().expect("tempdir");
        let err = Git::default()
            .repo_root(tmp.path())
            .await
            .expect_err("must fail");
        assert!(matches!(err, GitError::NotARepository(_)), "{err:?}");
    }

    #[tokio::test]
    async fn repo_root_bare() {
        let tmp = TempDir::new().expect("tempdir");
        git(tmp.path(), &["init", "--bare", "--initial-branch=main"]);
        let err = Git::default()
            .repo_root(tmp.path())
            .await
            .expect_err("must fail");
        assert!(matches!(err, GitError::Bare(_)), "{err:?}");
    }

    #[tokio::test]
    async fn repo_root_inside_git_dir_is_bare() {
        let (_tmp, root) = repo();
        let err = Git::default()
            .repo_root(&root.join(".git"))
            .await
            .expect_err("must fail");
        assert!(matches!(err, GitError::Bare(_)), "{err:?}");
    }

    #[tokio::test]
    async fn repo_root_from_subdirectory() {
        let (_tmp, root) = repo();
        let sub = root.join("deep").join("er");
        fs::create_dir_all(&sub).expect("mkdir");
        let found = Git::default().repo_root(&sub).await.expect("root");
        assert_eq!(found.canonicalize().expect("canonical"), root);
    }

    #[tokio::test]
    async fn repo_root_with_spaces_and_non_ascii() {
        let tmp = TempDir::new().expect("tempdir");
        let root = tmp.path().join("my répo dir");
        fs::create_dir(&root).expect("mkdir");
        git(&root, &["init", "--initial-branch=main"]);
        let found = Git::default().repo_root(&root).await.expect("root");
        assert_eq!(
            found.canonicalize().expect("canonical"),
            root.canonicalize().expect("canonical")
        );
    }

    #[tokio::test]
    async fn head_commit_none_without_commits() {
        let tmp = TempDir::new().expect("tempdir");
        git(tmp.path(), &["init", "--initial-branch=main"]);
        let git_client = Git::default();
        assert_eq!(
            git_client.head_commit(tmp.path()).await.expect("head"),
            None
        );
        // The repository itself is accepted; the caller refuses it (rule 2).
        assert!(git_client.repo_root(tmp.path()).await.is_ok());
    }

    #[tokio::test]
    async fn head_commit_and_ref_on_branch() {
        let (_tmp, root) = repo();
        let g = Git::default();
        assert_eq!(g.head_commit(&root).await.expect("head"), Some(head(&root)));
        assert_eq!(
            g.head_ref(&root).await.expect("ref"),
            Some("main".to_owned())
        );
    }

    #[tokio::test]
    async fn head_ref_none_when_detached() {
        let (_tmp, root) = repo();
        git(&root, &["checkout", "--detach"]);
        let g = Git::default();
        assert_eq!(g.head_ref(&root).await.expect("ref"), None);
        assert!(g.head_commit(&root).await.expect("head").is_some());
    }

    #[tokio::test]
    async fn dirty_clean_repo() {
        let (_tmp, root) = repo();
        let result = Git::default().dirty_paths(&root, 10).await.expect("dirty");
        assert_eq!(result, (0, vec![]));
    }

    #[tokio::test]
    async fn dirty_modified_staged_untracked() {
        let (_tmp, root) = repo();
        write(&root, "b.txt", "b\n");
        git(&root, &["add", "b.txt"]);
        write(&root, "a.txt", "changed\n");
        write(&root, "new dir/ü file.txt", "x\n");
        let (total, mut paths) = Git::default().dirty_paths(&root, 10).await.expect("dirty");
        paths.sort();
        assert_eq!(total, 3);
        assert_eq!(paths, ["a.txt", "b.txt", "new dir/"]);
    }

    #[tokio::test]
    async fn dirty_ignored_files_do_not_count() {
        let (_tmp, root) = repo();
        write(&root, ".gitignore", "*.log\n");
        git(&root, &["add", ".gitignore"]);
        git(&root, &["commit", "-m", "ignore"]);
        write(&root, "debug.log", "noise\n");
        let result = Git::default().dirty_paths(&root, 10).await.expect("dirty");
        assert_eq!(result, (0, vec![]));
    }

    #[tokio::test]
    async fn dirty_rename_counts_once_with_new_path() {
        let (_tmp, root) = repo();
        git(&root, &["mv", "a.txt", "renamed file.txt"]);
        write(&root, "z.txt", "z\n");
        let status = git(&root, &["status", "--porcelain=v1"]);
        assert!(status.contains("R  a.txt -> "), "{status}");
        let (total, paths) = Git::default().dirty_paths(&root, 10).await.expect("dirty");
        assert_eq!(total, 2);
        assert_eq!(paths, ["renamed file.txt", "z.txt"]);
    }

    #[tokio::test]
    async fn dirty_limit_keeps_total_exact() {
        let (_tmp, root) = repo();
        for i in 0..5 {
            write(&root, &format!("f{i}.txt"), "x\n");
        }
        let g = Git::default();
        let (total, paths) = g.dirty_paths(&root, 2).await.expect("dirty");
        assert_eq!((total, paths.len()), (5, 2));
        let (total, paths) = g.dirty_paths(&root, 0).await.expect("dirty");
        assert_eq!((total, paths.len()), (5, 0));
    }

    #[tokio::test]
    async fn branch_exists_reports_local_branches() {
        let (_tmp, root) = repo();
        git(&root, &["branch", "orquestra/abc/fix"]);
        let g = Git::default();
        assert!(g.branch_exists(&root, "main").await.expect("exists"));
        assert!(
            g.branch_exists(&root, "orquestra/abc/fix")
                .await
                .expect("exists")
        );
        assert!(
            !g.branch_exists(&root, "orquestra/abc/other")
                .await
                .expect("exists")
        );
        // A prefix of an existing branch is not a branch.
        assert!(
            !g.branch_exists(&root, "orquestra/abc")
                .await
                .expect("exists")
        );
    }

    #[tokio::test]
    async fn add_worktree_leaves_the_users_checkout_untouched() {
        let (tmp, root) = repo();
        write(&root, "wip.txt", "uncommitted\n");
        let before_status = git(&root, &["status", "--porcelain=v1"]);
        let before_head = head(&root);
        let base = before_head.clone();
        let wt = tmp
            .path()
            .join("data")
            .join("worktrees")
            .join("ab12")
            .join("fix");

        let g = Git::default();
        g.add_worktree(&root, &wt, "orquestra/ab12/fix", &base)
            .await
            .expect("add");

        // Parent directories that did not exist were created by git.
        assert!(wt.join("a.txt").is_file());
        assert!(!wt.starts_with(&root));
        assert_eq!(git(&wt, &["rev-parse", "HEAD"]).trim(), base);
        assert_eq!(
            git(&root, &["rev-parse", "orquestra/ab12/fix"]).trim(),
            base
        );
        assert_eq!(
            git(&wt, &["symbolic-ref", "--short", "HEAD"]).trim(),
            "orquestra/ab12/fix"
        );
        assert!(
            g.branch_exists(&root, "orquestra/ab12/fix")
                .await
                .expect("exists")
        );
        // The user's branch, HEAD, index and status are unchanged.
        assert_eq!(head(&root), before_head);
        assert_eq!(
            g.head_ref(&root).await.expect("ref"),
            Some("main".to_owned())
        );
        assert_eq!(git(&root, &["status", "--porcelain=v1"]), before_status);
        assert!(root.join("wip.txt").is_file());
    }

    #[tokio::test]
    async fn add_worktree_stays_at_base_after_a_new_user_commit() {
        let (tmp, root) = repo();
        let base = head(&root);
        write(&root, "later.txt", "later\n");
        git(&root, &["add", "."]);
        git(&root, &["commit", "-m", "second"]);
        assert_ne!(head(&root), base);

        let wt = tmp.path().join("wt");
        Git::default()
            .add_worktree(&root, &wt, "orquestra/ab12/fix", &base)
            .await
            .expect("add");
        assert_eq!(git(&wt, &["rev-parse", "HEAD"]).trim(), base);
        assert!(!wt.join("later.txt").exists());
    }

    #[tokio::test]
    async fn add_worktree_refuses_an_existing_branch() {
        let (tmp, root) = repo();
        let base = head(&root);
        git(&root, &["branch", "orquestra/ab12/fix"]);
        write(&root, "later.txt", "later\n");
        git(&root, &["add", "."]);
        git(&root, &["commit", "-m", "second"]);
        let branch_tip = git(&root, &["rev-parse", "orquestra/ab12/fix"]);

        let wt = tmp.path().join("wt");
        let err = Git::default()
            .add_worktree(&root, &wt, "orquestra/ab12/fix", &base)
            .await
            .expect_err("must fail");
        let GitError::Failed {
            command, stderr, ..
        } = &err
        else {
            panic!("expected Failed, got {err:?}");
        };
        assert!(
            command.contains("worktree add -b orquestra/ab12/fix"),
            "{command}"
        );
        assert!(stderr.contains("already exists"), "{stderr}");
        assert!(!wt.exists());
        assert_eq!(git(&root, &["rev-parse", "orquestra/ab12/fix"]), branch_tip);
    }

    #[tokio::test]
    async fn add_worktree_refuses_a_non_empty_path() {
        let (tmp, root) = repo();
        let base = head(&root);
        let wt = tmp.path().join("wt");
        write(&wt, "precious.txt", "keep me\n");

        let g = Git::default();
        let err = g
            .add_worktree(&root, &wt, "orquestra/ab12/fix", &base)
            .await
            .expect_err("must fail");
        assert!(matches!(err, GitError::Failed { .. }), "{err:?}");
        assert_eq!(
            fs::read_to_string(wt.join("precious.txt")).expect("read"),
            "keep me\n"
        );
        assert_eq!(fs::read_dir(&wt).expect("dir").count(), 1);
        // Observed with git 2.55: the branch is created before the path check, so it is left
        // behind. Not asserted either way; the runner pre-checks the path under its mutex.
        let _ = g
            .branch_exists(&root, "orquestra/ab12/fix")
            .await
            .expect("exists");
    }

    #[tokio::test]
    async fn add_worktree_accepts_an_existing_empty_directory() {
        let (tmp, root) = repo();
        let base = head(&root);
        let wt = tmp.path().join("wt");
        fs::create_dir(&wt).expect("mkdir");
        Git::default()
            .add_worktree(&root, &wt, "orquestra/ab12/fix", &base)
            .await
            .expect("git reuses an empty directory");
        assert!(wt.join("a.txt").is_file());
    }

    /// A worktree on a new branch from the first commit.
    async fn worktree() -> (TempDir, PathBuf, PathBuf, String) {
        let (tmp, root) = repo();
        let base = head(&root);
        let wt = tmp.path().join("wt");
        Git::default()
            .add_worktree(&root, &wt, "orquestra/ab12/fix", &base)
            .await
            .expect("add");
        (tmp, root, wt, base)
    }

    #[tokio::test]
    async fn changed_files_empty_for_an_untouched_worktree() {
        let (_tmp, _root, wt, base) = worktree().await;
        let files = Git::default()
            .changed_files(&wt, &base)
            .await
            .expect("changed");
        assert_eq!(files, []);
    }

    #[tokio::test]
    async fn changed_files_sees_commits_staged_unstaged_untracked_and_deleted() {
        let (_tmp, _root, wt, base) = worktree().await;
        write(&wt, "committed.txt", "c\n");
        git(&wt, &["add", "."]);
        git(&wt, &["commit", "-m", "on branch"]);
        write(&wt, "staged.txt", "s\n");
        git(&wt, &["add", "staged.txt"]);
        write(&wt, "a.txt", "modified, not staged\n");
        write(&wt, "untracked.txt", "u\n");
        write(&wt, "dir/nested.txt", "n\n");

        let files = Git::default()
            .changed_files(&wt, &base)
            .await
            .expect("changed");
        assert_eq!(
            files,
            [
                file("a.txt", ChangedFileStatus::Modified),
                file("committed.txt", ChangedFileStatus::Added),
                file("dir/nested.txt", ChangedFileStatus::Added),
                file("staged.txt", ChangedFileStatus::Added),
                file("untracked.txt", ChangedFileStatus::Added),
            ]
        );
    }

    #[tokio::test]
    async fn changed_files_deleted_file_and_rename_as_delete_plus_add() {
        let (_tmp, _root, wt, base) = worktree().await;
        write(&wt, "b.txt", "b\n");
        git(&wt, &["add", "."]);
        git(&wt, &["commit", "-m", "b"]);
        // Use a new base that includes b.txt so the deletion is of a tracked file.
        let base2 = git(&wt, &["rev-parse", "HEAD"]).trim().to_owned();
        fs::remove_file(wt.join("b.txt")).expect("rm");
        git(&wt, &["mv", "a.txt", "moved.txt"]);

        let g = Git::default();
        let files = g.changed_files(&wt, &base2).await.expect("changed");
        assert_eq!(
            files,
            [
                file("a.txt", ChangedFileStatus::Deleted),
                file("b.txt", ChangedFileStatus::Deleted),
                file("moved.txt", ChangedFileStatus::Added),
            ]
        );
        // Against the first base, b.txt was never there.
        let files = g.changed_files(&wt, &base).await.expect("changed");
        assert_eq!(
            files,
            [
                file("a.txt", ChangedFileStatus::Deleted),
                file("moved.txt", ChangedFileStatus::Added),
            ]
        );
    }

    #[tokio::test]
    async fn changed_files_sees_a_file_just_written_to_disk() {
        let (_tmp, _root, wt, base) = worktree().await;
        // No git command and no agent event involved: only the filesystem.
        fs::write(wt.join("silent.txt"), "no event\n").expect("write");
        let files = Git::default()
            .changed_files(&wt, &base)
            .await
            .expect("changed");
        assert_eq!(files, [file("silent.txt", ChangedFileStatus::Added)]);
    }

    #[tokio::test]
    async fn changed_files_ignores_ignored_files() {
        let (_tmp, _root, wt, base) = worktree().await;
        write(&wt, ".gitignore", "target/\n");
        write(&wt, "target/out.bin", "x\n");
        let files = Git::default()
            .changed_files(&wt, &base)
            .await
            .expect("changed");
        assert_eq!(files, [file(".gitignore", ChangedFileStatus::Added)]);
    }

    // Symlinks and non-UTF-8 file names are Unix APIs.
    #[cfg(unix)]
    #[tokio::test]
    async fn changed_files_type_change() {
        let (_tmp, _root, wt, base) = worktree().await;
        fs::remove_file(wt.join("a.txt")).expect("rm");
        std::os::unix::fs::symlink("elsewhere", wt.join("a.txt")).expect("symlink");
        let files = Git::default()
            .changed_files(&wt, &base)
            .await
            .expect("changed");
        assert_eq!(files, [file("a.txt", ChangedFileStatus::TypeChanged)]);
    }

    #[tokio::test]
    async fn changed_files_paths_with_spaces_and_non_ascii() {
        let (_tmp, _root, wt, base) = worktree().await;
        write(&wt, "my file.txt", "1\n");
        write(&wt, "dir with space/ünï.txt", "2\n");
        write(&wt, "日本語/ファイル.md", "3\n");
        write(&wt, "quote\"d.txt", "4\n");
        git(&wt, &["add", "my file.txt"]);
        let files = Git::default()
            .changed_files(&wt, &base)
            .await
            .expect("changed");
        let paths: Vec<&str> = files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(
            paths,
            [
                "dir with space/ünï.txt",
                "my file.txt",
                "quote\"d.txt",
                "日本語/ファイル.md"
            ]
        );
        assert!(files.iter().all(|f| f.status == ChangedFileStatus::Added));
    }

    // Symlinks and non-UTF-8 file names are Unix APIs.
    #[cfg(unix)]
    #[tokio::test]
    async fn non_utf8_paths_are_a_typed_error() {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;

        let (_tmp, root) = repo();
        let name = OsString::from_vec(b"bad-\xff-name.txt".to_vec());
        if fs::write(root.join(&name), "x").is_err() {
            return; // The filesystem refuses non-UTF-8 names; nothing to test.
        }
        let g = Git::default();
        let err = g.dirty_paths(&root, 10).await.expect_err("must fail");
        assert!(matches!(err, GitError::NonUtf8Path(_)), "{err:?}");
        let err = g
            .changed_files(&root, &head(&root))
            .await
            .expect_err("must fail");
        assert!(matches!(err, GitError::NonUtf8Path(_)), "{err:?}");
    }

    #[tokio::test]
    async fn changed_files_with_a_bad_base_keeps_command_and_stderr() {
        let (_tmp, root) = repo();
        let err = Git::default()
            .changed_files(&root, "no-such-ref")
            .await
            .expect_err("must fail");
        let message = err.to_string();
        assert!(
            message.contains("diff --name-status -z --no-renames"),
            "{message}"
        );
        assert!(message.contains("no-such-ref"), "{message}");
        assert!(message.contains("exit code 128"), "{message}");
    }

    #[test]
    fn command_scrubs_repository_variables_and_sets_the_standard_ones() {
        let git = Git::default();
        let cmd = git.command(Some(Path::new("/x")), &[OsStr::new("status")], true);
        let cmd = cmd.as_std();
        let envs: std::collections::HashMap<_, _> = cmd.get_envs().collect();
        for name in REPOSITORY_ENV {
            assert_eq!(
                envs.get(OsStr::new(name)),
                Some(&None),
                "{name} must be removed"
            );
        }
        let get = |name: &str| envs.get(OsStr::new(name)).copied().flatten();
        assert_eq!(get("GIT_TERMINAL_PROMPT"), Some(OsStr::new("0")));
        assert_eq!(get("LC_ALL"), Some(OsStr::new("C")));
        assert_eq!(get("GIT_OPTIONAL_LOCKS"), Some(OsStr::new("0")));
        let args: Vec<_> = cmd.get_args().collect();
        assert_eq!(
            args,
            ["-c", "color.ui=false", "-C", "/x", "status"].map(OsStr::new)
        );

        let write_cmd = git.command(Some(Path::new("/x")), &[OsStr::new("worktree")], false);
        assert!(
            write_cmd
                .as_std()
                .get_envs()
                .all(|(name, _)| name != "GIT_OPTIONAL_LOCKS")
        );
    }

    /// The test binary re-runs itself as a child with a bogus `GIT_DIR` (and friends) in its
    /// environment, which a hook or wrapper could have set; the parent's environment cannot be
    /// changed without `unsafe`. The child half is `child_probe`.
    #[test]
    fn inherited_repository_variables_cannot_redirect_a_call() {
        let (_tmp, root) = repo();
        let other = TempDir::new().expect("tempdir");
        let output = StdCommand::new(std::env::current_exe().expect("test binary"))
            .args(["--exact", "git::tests::child_probe", "--nocapture"])
            .env("ORQUESTRA_GIT_PROBE", &root)
            .env("GIT_DIR", other.path().join("bogus.git"))
            .env("GIT_WORK_TREE", other.path())
            .env("GIT_INDEX_FILE", other.path().join("index"))
            .env("GIT_CEILING_DIRECTORIES", &root)
            .output()
            .expect("child runs");
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success(),
            "{stdout}{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            stdout.contains("probe-ok"),
            "child did not run the probe: {stdout}"
        );
    }

    /// Child half of the test above; a no-op unless the parent set `ORQUESTRA_GIT_PROBE`.
    #[tokio::test]
    async fn child_probe() {
        let Some(root) = std::env::var_os("ORQUESTRA_GIT_PROBE") else {
            return;
        };
        let root = PathBuf::from(root);
        assert!(
            std::env::var_os("GIT_DIR").is_some(),
            "the parent must have set GIT_DIR"
        );
        let g = Git::default();
        let sub = root.join("sub");
        fs::create_dir_all(&sub).expect("mkdir");
        assert_eq!(g.repo_root(&sub).await.expect("root"), root);
        assert_eq!(
            g.head_ref(&root).await.expect("ref"),
            Some("main".to_owned())
        );
        assert!(g.head_commit(&root).await.expect("head").is_some());
        println!("probe-ok");
    }
    // ---- phase 2a: branches, leftovers, merges, cleanup (spec 6.2, 6.3, 6.6) ----

    /// A client that sees no global or system git configuration: no identity, no hooks path, no
    /// signing. `home` is any empty directory.
    fn isolated(home: &Path) -> Git {
        Git::default().with_env(&[
            ("HOME", home.as_os_str()),
            ("XDG_CONFIG_HOME", home.as_os_str()),
            ("GIT_CONFIG_GLOBAL", OsStr::new("/dev/null")),
            ("GIT_CONFIG_SYSTEM", OsStr::new("/dev/null")),
            ("GIT_CONFIG_NOSYSTEM", OsStr::new("1")),
        ])
    }

    /// Commit everything in `dir` with the test identity.
    fn commit_all(dir: &Path, message: &str) -> String {
        git(dir, &["add", "-A"]);
        git(dir, &["commit", "-m", message]);
        head(dir)
    }

    /// A repository with an orchestration branch checked out in its own worktree.
    /// Returns (tmp, repo root, orchestration worktree).
    async fn orchestration() -> (TempDir, PathBuf, PathBuf) {
        let (tmp, root) = repo();
        let g = Git::default();
        let base = head(&root);
        g.create_branch(&root, "orq/main-1234abcd", &base)
            .await
            .expect("branch");
        let wt = tmp.path().join("orch-wt");
        g.add_worktree_on_branch(&root, &wt, "orq/main-1234abcd")
            .await
            .expect("worktree");
        (tmp, root, wt)
    }

    /// A worker branch with one commit changing `path`, created from `from`.
    async fn worker_branch(
        tmp: &TempDir,
        root: &Path,
        name: &str,
        from: &str,
        path: &str,
        content: &str,
    ) -> PathBuf {
        let wt = tmp.path().join(format!("wt-{}", name.replace('/', "-")));
        Git::default()
            .add_worktree(root, &wt, name, from)
            .await
            .expect("worker worktree");
        write(&wt, path, content);
        commit_all(&wt, "work");
        wt
    }

    #[tokio::test]
    async fn create_branch_and_worktree_on_it() {
        let (tmp, root) = repo();
        let g = Git::default();
        let base = head(&root);
        assert_eq!(g.branch_tip(&root, "orq/x").await.expect("tip"), None);

        g.create_branch(&root, "orq/x", &base)
            .await
            .expect("branch");
        assert_eq!(
            g.branch_tip(&root, "orq/x").await.expect("tip"),
            Some(base.clone())
        );
        // The user's checkout is untouched.
        assert_eq!(
            g.head_ref(&root).await.expect("ref"),
            Some("main".to_owned())
        );

        let wt = tmp.path().join("deep").join("wt");
        g.add_worktree_on_branch(&root, &wt, "orq/x")
            .await
            .expect("worktree");
        assert_eq!(
            g.head_ref(&wt).await.expect("ref"),
            Some("orq/x".to_owned())
        );
        assert_eq!(head(&wt), base);
        assert!(wt.join("a.txt").is_file());
    }

    #[tokio::test]
    async fn create_branch_refuses_an_existing_branch_and_changes_nothing() {
        let (_tmp, root) = repo();
        let g = Git::default();
        let first = head(&root);
        g.create_branch(&root, "orq/x", &first)
            .await
            .expect("branch");
        write(&root, "b.txt", "two\n");
        let second = commit_all(&root, "second");

        let err = g
            .create_branch(&root, "orq/x", &second)
            .await
            .expect_err("must refuse");
        assert!(matches!(err, GitError::Failed { .. }), "{err:?}");
        assert_eq!(
            g.branch_tip(&root, "orq/x").await.expect("tip"),
            Some(first)
        );
    }

    #[tokio::test]
    async fn add_worktree_on_branch_refuses_a_checked_out_branch_and_a_missing_one() {
        let (tmp, root, _wt) = orchestration().await;
        let g = Git::default();
        let err = g
            .add_worktree_on_branch(&root, &tmp.path().join("again"), "orq/main-1234abcd")
            .await
            .expect_err("checked out elsewhere");
        assert!(matches!(err, GitError::Failed { .. }), "{err:?}");
        let err = g
            .add_worktree_on_branch(&root, &tmp.path().join("none"), "orq/absent")
            .await
            .expect_err("missing branch");
        assert!(matches!(err, GitError::Failed { .. }), "{err:?}");
    }

    #[tokio::test]
    async fn branch_tip_ignores_a_tag_with_the_same_name() {
        let (_tmp, root) = repo();
        let g = Git::default();
        git(&root, &["tag", "same"]);
        assert_eq!(g.branch_tip(&root, "same").await.expect("tip"), None);
    }

    #[tokio::test]
    async fn commit_leftovers_commits_untracked_modified_and_deleted_files() {
        let (tmp, root) = repo();
        write(&root, "gone.txt", "bye\n");
        commit_all(&root, "add gone");
        let home = tmp.path().join("home");
        fs::create_dir(&home).expect("home");
        let g = isolated(&home);
        let wt = tmp.path().join("wt");
        g.add_worktree(&root, &wt, "orq/w/x", &head(&root))
            .await
            .expect("worktree");
        let base = head(&wt);

        write(&wt, "a.txt", "changed\n");
        write(&wt, "new/dir/n.txt", "new\n");
        fs::remove_file(wt.join("gone.txt")).expect("delete");
        let commit = g
            .commit_leftovers(&wt, "Orquestra: uncommitted work of s1 Title")
            .await
            .expect("commit")
            .expect("something to commit");

        assert_eq!(head(&wt), commit);
        assert_eq!(
            git(&wt, &["log", "-1", "--format=%s"]).trim(),
            "Orquestra: uncommitted work of s1 Title"
        );
        assert_eq!(
            g.changed_files(&wt, &base).await.expect("changed"),
            [
                file("a.txt", ChangedFileStatus::Modified),
                file("gone.txt", ChangedFileStatus::Deleted),
                file("new/dir/n.txt", ChangedFileStatus::Added),
            ]
        );
        // Nothing is left over now.
        assert_eq!(g.dirty_paths(&wt, 10).await.expect("dirty").0, 0);
    }

    #[tokio::test]
    async fn commit_leftovers_does_nothing_on_a_clean_worktree() {
        let (tmp, root) = repo();
        let home = tmp.path().join("home");
        fs::create_dir(&home).expect("home");
        let g = isolated(&home);
        let before = head(&root);
        assert_eq!(g.commit_leftovers(&root, "msg").await.expect("ok"), None);
        assert_eq!(head(&root), before);
        // Ignored files do not count as leftovers either.
        write(&root, ".gitignore", "*.log\n");
        commit_all(&root, "ignore logs");
        let before = head(&root);
        write(&root, "debug.log", "noise\n");
        assert_eq!(g.commit_leftovers(&root, "msg").await.expect("ok"), None);
        assert_eq!(head(&root), before);
    }

    #[cfg(unix)]
    fn install_hook(root: &Path, name: &str) {
        use std::os::unix::fs::PermissionsExt;
        let hooks = root.join(".git").join("hooks");
        fs::create_dir_all(&hooks).expect("hooks dir");
        let hook = hooks.join(name);
        fs::write(&hook, "#!/bin/sh\necho hook refused >&2\nexit 1\n").expect("hook");
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).expect("chmod");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn commit_leftovers_skips_a_failing_pre_commit_hook() {
        let (tmp, root) = repo();
        let home = tmp.path().join("home");
        fs::create_dir(&home).expect("home");
        let g = isolated(&home);
        install_hook(&root, "pre-commit");
        write(&root, "w.txt", "work\n");

        // Control: a plain commit is stopped by the hook.
        let plain = StdCommand::new("git")
            .args(IDENTITY)
            .arg("-C")
            .arg(&root)
            .args(["commit", "--allow-empty", "-m", "plain"])
            .output()
            .expect("git runs");
        assert!(
            !plain.status.success(),
            "the hook must block a plain commit"
        );

        let commit = g
            .commit_leftovers(&root, "Orquestra: work")
            .await
            .expect("commit")
            .expect("committed");
        assert_eq!(head(&root), commit);
    }

    #[tokio::test]
    async fn commits_use_the_configured_identity() {
        let (tmp, root) = repo();
        let home = tmp.path().join("home");
        fs::create_dir(&home).expect("home");
        let g = isolated(&home);
        git(&root, &["config", "user.name", "Ada"]);
        git(&root, &["config", "user.email", "ada@example.com"]);
        write(&root, "w.txt", "work\n");
        g.commit_leftovers(&root, "msg").await.expect("commit");
        assert_eq!(
            git(&root, &["log", "-1", "--format=%an <%ae> %cn <%ce>"]).trim(),
            "Ada <ada@example.com> Ada <ada@example.com>"
        );
    }

    #[tokio::test]
    async fn commits_fall_back_to_the_orquestra_identity_when_none_is_configured() {
        let (tmp, root) = repo();
        let home = tmp.path().join("home");
        fs::create_dir(&home).expect("home");
        let g = isolated(&home);
        write(&root, "w.txt", "work\n");
        g.commit_leftovers(&root, "msg").await.expect("commit");
        assert_eq!(
            git(&root, &["log", "-1", "--format=%an <%ae> %cn <%ce>"]).trim(),
            "Orquestra <orquestra@localhost> Orquestra <orquestra@localhost>"
        );
        // Only the missing half is replaced.
        git(&root, &["config", "user.name", "Ada"]);
        write(&root, "w2.txt", "more\n");
        g.commit_leftovers(&root, "msg").await.expect("commit");
        assert_eq!(
            git(&root, &["log", "-1", "--format=%an <%ae>"]).trim(),
            "Ada <orquestra@localhost>"
        );
    }

    #[tokio::test]
    async fn commits_ahead_counts_only_the_branch() {
        let (tmp, root) = repo();
        let g = Git::default();
        let base = head(&root);
        assert_eq!(g.commits_ahead(&root, &base, "main").await.expect("n"), 0);
        let wt = worker_branch(&tmp, &root, "orq/w/one", &base, "one.txt", "1\n").await;
        write(&wt, "two.txt", "2\n");
        commit_all(&wt, "second");
        assert_eq!(
            g.commits_ahead(&root, &base, "orq/w/one").await.expect("n"),
            2
        );
        // Commits on the base side do not count.
        write(&root, "main.txt", "m\n");
        let moved = commit_all(&root, "main moves");
        assert_eq!(
            g.commits_ahead(&root, &moved, "orq/w/one")
                .await
                .expect("n"),
            2
        );
        assert!(g.commits_ahead(&root, &base, "orq/absent").await.is_err());
    }

    #[tokio::test]
    async fn numstat_lists_added_removed_and_binary_files() {
        let (tmp, root) = repo();
        let g = Git::default();
        let base = head(&root);
        let wt = tmp.path().join("wt");
        g.add_worktree(&root, &wt, "orq/w/n", &base)
            .await
            .expect("worktree");
        write(&wt, "a.txt", "one\ntwo\nthree\n");
        write(&wt, "dir/sp ace é.txt", "x\n");
        fs::write(wt.join("bin.dat"), [0_u8, 159, 146, 150, 0, 1]).expect("binary");
        commit_all(&wt, "work");

        let stats = g.numstat(&root, &base, "orq/w/n").await.expect("numstat");
        assert_eq!(
            stats,
            [
                NumstatEntry {
                    path: "a.txt".to_owned(),
                    added: Some(2),
                    removed: Some(0)
                },
                NumstatEntry {
                    path: "bin.dat".to_owned(),
                    added: None,
                    removed: None
                },
                NumstatEntry {
                    path: "dir/sp ace é.txt".to_owned(),
                    added: Some(1),
                    removed: Some(0)
                },
            ]
        );
        assert!(
            g.numstat(&root, &base, "main")
                .await
                .expect("empty")
                .is_empty()
        );
    }

    #[tokio::test]
    async fn file_diff_shows_one_file_and_cuts_long_diffs() {
        let (tmp, root) = repo();
        let g = Git::default();
        let base = head(&root);
        let wt = tmp.path().join("wt");
        g.add_worktree(&root, &wt, "orq/w/d", &base)
            .await
            .expect("worktree");
        write(&wt, "a.txt", "one\nchanged\n");
        write(&wt, "other.txt", "other\n");
        write(&wt, "é.txt", &"é".repeat(100));
        commit_all(&wt, "work");

        let diff = g
            .file_diff(&root, &base, "orq/w/d", "a.txt", 10_000)
            .await
            .expect("diff");
        assert!(!diff.truncated);
        assert!(diff.text.contains("+changed"), "{}", diff.text);
        assert!(!diff.text.contains("other"), "{}", diff.text);

        // Cut inside a multi-byte character: the cut moves back to a boundary.
        let diff = g
            .file_diff(&root, &base, "orq/w/d", "é.txt", 300)
            .await
            .expect("diff");
        assert!(diff.truncated);
        assert!(diff.text.len() <= 300);
        assert!(!diff.text.contains('\u{fffd}'));

        // The path is literal: a glob matches nothing.
        let diff = g
            .file_diff(&root, &base, "orq/w/d", "*.txt", 10_000)
            .await
            .expect("diff");
        assert_eq!(diff.text, "");
    }

    #[tokio::test]
    async fn merge_clean_makes_a_merge_commit_with_the_message() {
        let (tmp, root, orch) = orchestration().await;
        let g = Git::default();
        let base = head(&orch);
        worker_branch(&tmp, &root, "orq/w/a", &base, "a2.txt", "a\n").await;

        let outcome = g
            .merge_branch(&orch, "orq/w/a", "Orquestra: merge s1", Hooks::Skip)
            .await
            .expect("merge");
        let MergeOutcome::Merged { tip } = outcome else {
            panic!("expected a merge, got {outcome:?}");
        };
        assert_eq!(head(&orch), tip);
        assert_ne!(tip, base);
        assert!(orch.join("a2.txt").is_file());
        // --no-ff: a real merge commit with two parents, even for a fast-forwardable branch.
        assert_eq!(
            git(&orch, &["log", "-1", "--format=%s|%P"])
                .trim()
                .split('|')
                .next(),
            Some("Orquestra: merge s1")
        );
        assert_eq!(
            git(&orch, &["log", "-1", "--format=%P"])
                .split_whitespace()
                .count(),
            2
        );
        assert_eq!(
            g.branch_tip(&root, "orq/main-1234abcd").await.expect("tip"),
            Some(tip)
        );
    }

    #[tokio::test]
    async fn merge_of_an_already_merged_branch_leaves_the_tip() {
        let (tmp, root, orch) = orchestration().await;
        let g = Git::default();
        let base = head(&orch);
        worker_branch(&tmp, &root, "orq/w/a", &base, "a2.txt", "a\n").await;
        g.merge_branch(&orch, "orq/w/a", "merge", Hooks::Skip)
            .await
            .expect("merge");
        let tip = head(&orch);
        let again = g
            .merge_branch(&orch, "orq/w/a", "merge", Hooks::Skip)
            .await
            .expect("merge");
        assert_eq!(again, MergeOutcome::Merged { tip: tip.clone() });
        assert_eq!(head(&orch), tip);
    }

    #[tokio::test]
    async fn merge_conflict_lists_files_and_leaves_branch_and_worktree_unchanged() {
        let (tmp, root, orch) = orchestration().await;
        let g = Git::default();
        let base = head(&orch);
        worker_branch(&tmp, &root, "orq/w/a", &base, "a.txt", "from a\n").await;
        worker_branch(&tmp, &root, "orq/w/b", &base, "a.txt", "from b\n").await;
        g.merge_branch(&orch, "orq/w/a", "merge a", Hooks::Skip)
            .await
            .expect("first merge");
        let tip = head(&orch);

        let outcome = g
            .merge_branch(&orch, "orq/w/b", "merge b", Hooks::Skip)
            .await
            .expect("conflict is an outcome");
        assert_eq!(
            outcome,
            MergeOutcome::Conflicts {
                files: vec!["a.txt".to_owned()]
            }
        );
        assert_eq!(head(&orch), tip);
        assert_eq!(
            fs::read_to_string(orch.join("a.txt")).expect("read"),
            "from a\n"
        );
        assert_eq!(git(&orch, &["status", "--porcelain=v1"]), "");
        assert!(
            !root
                .join(".git")
                .join("worktrees")
                .join("orch-wt")
                .join("MERGE_HEAD")
                .exists()
        );
        assert_eq!(
            g.branch_tip(&root, "orq/main-1234abcd").await.expect("tip"),
            Some(tip)
        );
    }

    #[tokio::test]
    async fn merge_conflict_lists_every_kind_of_unmerged_file() {
        let (tmp, root, orch) = orchestration().await;
        let g = Git::default();
        write(&orch, "keep.txt", "keep\n");
        write(&orch, "del.txt", "del\n");
        let base = commit_all(&orch, "more files");
        let a = worker_branch(&tmp, &root, "orq/w/a", &base, "keep.txt", "a\n").await;
        fs::remove_file(a.join("del.txt")).expect("delete");
        commit_all(&a, "delete");
        write(&a, "both.txt", "a\n");
        commit_all(&a, "both a");
        let b = worker_branch(&tmp, &root, "orq/w/b", &base, "keep.txt", "b\n").await;
        write(&b, "del.txt", "changed\n");
        write(&b, "both.txt", "b\n");
        commit_all(&b, "both b");
        g.merge_branch(&orch, "orq/w/a", "merge a", Hooks::Skip)
            .await
            .expect("first");
        let tip = head(&orch);

        let MergeOutcome::Conflicts { mut files } = g
            .merge_branch(&orch, "orq/w/b", "merge b", Hooks::Skip)
            .await
            .expect("outcome")
        else {
            panic!("expected conflicts");
        };
        files.sort();
        assert_eq!(files, ["both.txt", "del.txt", "keep.txt"]);
        assert_eq!(head(&orch), tip);
        assert_eq!(git(&orch, &["status", "--porcelain=v1"]), "");
    }

    #[tokio::test]
    async fn merge_blocked_by_an_untracked_file_is_an_error_and_changes_nothing() {
        let (tmp, root, orch) = orchestration().await;
        let g = Git::default();
        let base = head(&orch);
        worker_branch(&tmp, &root, "orq/w/a", &base, "new.txt", "from branch\n").await;
        write(&orch, "new.txt", "untracked in the way\n");

        let err = g
            .merge_branch(&orch, "orq/w/a", "merge", Hooks::Skip)
            .await
            .expect_err("must be refused");
        let GitError::Failed { stderr, .. } = &err else {
            panic!("expected a git failure, got {err:?}");
        };
        assert!(stderr.contains("new.txt"), "{stderr}");
        assert_eq!(head(&orch), base);
        assert_eq!(
            fs::read_to_string(orch.join("new.txt")).expect("read"),
            "untracked in the way\n"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn merge_hooks_are_skipped_for_orquestra_and_run_for_the_user_branch() {
        let (tmp, root) = repo();
        let home = tmp.path().join("home");
        fs::create_dir(&home).expect("home");
        let g = isolated(&home);
        let base = head(&root);
        worker_branch(&tmp, &root, "orq/x/a", &base, "a2.txt", "a\n").await;
        // Make `main` diverge so the merge needs a merge commit (and so the hook).
        write(&root, "m.txt", "m\n");
        let tip = commit_all(&root, "main moves");
        install_hook(&root, "pre-merge-commit");

        let err = g
            .merge_branch(&root, "orq/x/a", "user merge", Hooks::Run)
            .await
            .expect_err("the hook refuses the merge");
        assert!(matches!(err, GitError::Failed { .. }), "{err:?}");
        assert_eq!(head(&root), tip, "a refused merge leaves HEAD alone");
        assert_eq!(git(&root, &["status", "--porcelain=v1"]), "");

        let outcome = g
            .merge_branch(&root, "orq/x/a", "orquestra merge", Hooks::Skip)
            .await
            .expect("merge");
        assert!(
            matches!(outcome, MergeOutcome::Merged { .. }),
            "{outcome:?}"
        );
    }

    #[tokio::test]
    async fn remove_worktree_and_delete_branch() {
        let (tmp, root) = repo();
        let g = Git::default();
        let base = head(&root);
        let wt = worker_branch(&tmp, &root, "orq/w/gone", &base, "w.txt", "w\n").await;
        // Uncommitted changes do not stop the removal.
        write(&wt, "dirty.txt", "dirty\n");

        g.remove_worktree(&root, &wt).await.expect("remove");
        assert!(!wt.exists());
        assert!(!git(&root, &["worktree", "list", "--porcelain"]).contains("gone"));

        // The branch is unmerged, so only -D can delete it.
        assert!(g.branch_exists(&root, "orq/w/gone").await.expect("exists"));
        g.delete_branch(&root, "orq/w/gone").await.expect("delete");
        assert!(!g.branch_exists(&root, "orq/w/gone").await.expect("exists"));

        assert!(g.delete_branch(&root, "orq/w/gone").await.is_err());
        assert!(g.remove_worktree(&root, &wt).await.is_err());
    }

    #[tokio::test]
    async fn removing_a_worktree_prunes_a_directory_deleted_by_hand() {
        let (tmp, root) = repo();
        let g = Git::default();
        let wt = tmp.path().join("wt");
        g.add_worktree(&root, &wt, "orq/w/h", &head(&root))
            .await
            .expect("worktree");
        let other = tmp.path().join("other");
        g.add_worktree(&root, &other, "orq/w/o", &head(&root))
            .await
            .expect("worktree");
        fs::remove_dir_all(&wt).expect("rm");
        g.remove_worktree(&root, &other).await.expect("remove");
        // The prune dropped the record of the worktree removed by hand, so its branch can go.
        g.delete_branch(&root, "orq/w/h").await.expect("delete");
    }
}
