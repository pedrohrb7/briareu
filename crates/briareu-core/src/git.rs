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
/// a git hook (or wrapper) that runs Briareu cannot redirect its calls to another repository.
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
pub(crate) struct Output {
    pub(crate) status: Option<i32>,
    pub(crate) stdout: Vec<u8>,
    pub(crate) stderr: String,
    pub(crate) command: String,
}

impl Output {
    pub(crate) fn success(&self) -> bool {
        self.status == Some(0)
    }

    pub(crate) fn failed(self) -> GitError {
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
    pub(crate) fn line(&self) -> Result<String, GitError> {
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
    pub(crate) fn with_env(mut self, env: &[(&str, &OsStr)]) -> Self {
        self.env = env
            .iter()
            .map(|(name, value)| (OsString::from(name), (*value).to_owned()))
            .collect();
        self
    }

    /// The command for one call: no shell, no color, never prompting, `C` locale, and without the
    /// inherited variables that select a repository. `read_only` adds `GIT_OPTIONAL_LOCKS=0` so
    /// Briareu never contends with a worker's own git use.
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

    /// The full name `HEAD` points at (`refs/heads/main`), even when that branch has no commit
    /// yet, or `None` when `HEAD` is detached. Unlike [`Self::head_ref`] it keeps the whole
    /// reference, so a `HEAD` outside `refs/heads/` can still be updated or deleted.
    pub(crate) async fn head_symbolic_ref(&self, root: &Path) -> Result<Option<String>, GitError> {
        let args = ["symbolic-ref", "--quiet", "HEAD"].map(OsStr::new);
        let output = self.run(Some(root), &args, true).await?;
        match output.status {
            Some(0) => Ok(Some(output.line()?)),
            Some(1) => Ok(None),
            _ => Err(output.failed()),
        }
    }

    /// Whether commit `ancestor` is reachable from `descendant` (`git merge-base
    /// --is-ancestor`; a commit is its own ancestor).
    pub(crate) async fn is_ancestor(
        &self,
        root: &Path,
        ancestor: &str,
        descendant: &str,
    ) -> Result<bool, GitError> {
        let args = ["merge-base", "--is-ancestor", ancestor, descendant].map(OsStr::new);
        let output = self.run(Some(root), &args, true).await?;
        match output.status {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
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

    /// Whether the worktree holds changes beyond its `HEAD`: `git status --porcelain=v1 -z
    /// --untracked-files=normal` prints anything (ignored files do not count).
    pub(crate) async fn has_uncommitted(&self, dir: &Path) -> Result<bool, GitError> {
        let output = self
            .read(
                dir,
                &["status", "--porcelain=v1", "-z", "--untracked-files=normal"],
            )
            .await?;
        Ok(!output.stdout.is_empty())
    }

    /// The mode and object id of `path` (taken literally) in the tree of `commit`: `git
    /// ls-tree -z <commit> -- <path>`. `None` when the commit has nothing at that path. Mode
    /// `0o160000` is a submodule, `0o120000` a symbolic link.
    pub(crate) async fn tree_entry(
        &self,
        dir: &Path,
        commit: &str,
        path: &str,
    ) -> Result<Option<(u32, String)>, GitError> {
        let output = self
            .read(
                dir,
                &["--literal-pathspecs", "ls-tree", "-z", commit, "--", path],
            )
            .await?;
        for record in nul_fields(&output.stdout)? {
            let bad = || output.unexpected(format!("malformed tree entry {record:?}"));
            let (meta, name) = record.split_once('\t').ok_or_else(bad)?;
            if name != path {
                continue;
            }
            let parts: Vec<&str> = meta.split(' ').collect();
            let [mode, _kind, oid] = parts[..] else {
                return Err(bad());
            };
            let mode = u32::from_str_radix(mode, 8).map_err(|_| bad())?;
            return Ok(Some((mode, oid.to_owned())));
        }
        Ok(None)
    }

    /// The size in bytes of the object `oid`: `git cat-file -s`. Lets a caller refuse to read a
    /// blob that is too large.
    pub(crate) async fn object_size(&self, dir: &Path, oid: &str) -> Result<u64, GitError> {
        let output = self.read(dir, &["cat-file", "-s", oid]).await?;
        let text = output.line()?;
        text.trim()
            .parse()
            .map_err(|_| output.unexpected(format!("malformed object size {text:?}")))
    }

    /// Whether the repository has the commit `commit` (`git cat-file -e <commit>^{commit}`):
    /// false for a missing object, one that is not a commit, or a name git cannot resolve.
    pub(crate) async fn commit_exists(&self, dir: &Path, commit: &str) -> Result<bool, GitError> {
        let spec = format!("{commit}^{{commit}}");
        let args = ["cat-file", "-e", spec.as_str()].map(OsStr::new);
        let output = self.run(Some(dir), &args, true).await?;
        Ok(output.success())
    }

    /// The second parent of the merge commit `commit`; `None` when it has none or is not in
    /// the repository.
    pub(crate) async fn second_parent(
        &self,
        dir: &Path,
        commit: &str,
    ) -> Result<Option<String>, GitError> {
        let spec = format!("{commit}^2");
        let args = ["rev-parse", "--verify", "--quiet", spec.as_str()].map(OsStr::new);
        let output = self.run(Some(dir), &args, true).await?;
        if output.success() {
            Ok(Some(output.line()?))
        } else {
            Ok(None)
        }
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
    /// changes (a tracked move is one `renamed` row), plus untracked files (reported as added;
    /// ignored files are not). Sorted by path.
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
                    "-M",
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
                old_path: None,
            });
        }
        files.sort_by(|a, b| a.path.cmp(&b.path));
        files.dedup_by(|a, b| a.path == b.path);
        Ok(files)
    }
}

/// Parses `git diff --name-status -z -M` output. A rename is `R<score>`, old path, new path
/// (the score is dropped); a copy (`C<score>`, which `-M` does not ask for but a configuration
/// could add) reads as the new path added.
fn parse_name_status(output: &Output) -> Result<Vec<ChangedFile>, GitError> {
    let mut files = Vec::new();
    let mut fields = nul_fields(&output.stdout)?.into_iter();
    while let Some(letter) = fields.next() {
        let (status, two_paths) = match name_status_letter(&letter) {
            Some(('A', None)) => (ChangedFileStatus::Added, false),
            Some(('M', None)) => (ChangedFileStatus::Modified, false),
            Some(('D', None)) => (ChangedFileStatus::Deleted, false),
            Some(('T', None)) => (ChangedFileStatus::TypeChanged, false),
            Some(('R', Some(_))) => (ChangedFileStatus::Renamed, true),
            Some(('C', Some(_))) => (ChangedFileStatus::Added, true),
            _ => {
                return Err(output.unexpected(format!("unknown status letter {letter:?}")));
            }
        };
        let first = fields
            .next()
            .ok_or_else(|| output.unexpected("status letter without a path"))?;
        let (path, old_path) = if two_paths {
            let second = fields
                .next()
                .ok_or_else(|| output.unexpected("rename or copy without a second path"))?;
            let old = (status == ChangedFileStatus::Renamed).then_some(first);
            (second, old)
        } else {
            (first, None)
        };
        files.push(ChangedFile {
            path,
            status,
            old_path,
        });
    }
    Ok(files)
}

/// Splits a name-status field into its letter and, for `R` and `C`, the similarity score:
/// `M` is `(M, None)`, `R087` is `(R, Some(87))`. `None` when the field is neither.
fn name_status_letter(field: &str) -> Option<(char, Option<u32>)> {
    let mut chars = field.chars();
    let letter = chars.next()?;
    let rest = chars.as_str();
    if rest.is_empty() {
        return Some((letter, None));
    }
    if rest.bytes().all(|b| b.is_ascii_digit()) {
        return Some((letter, Some(rest.parse().ok()?)));
    }
    None
}

/// The identity Briareu commits with when the repository has none configured (spec 6.2).
const FALLBACK_NAME: &str = "Briareu";
const FALLBACK_EMAIL: &str = "briareu@localhost";

/// How one file changed between two commits (`git diff --numstat`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct NumstatEntry {
    pub(crate) path: String,
    /// The path before, for a rename (matched by the new `path`).
    pub(crate) old_path: Option<String>,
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
    /// uses the configured identity or `Briareu <briareu@localhost>`.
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
    /// prints them. Renames are detected (`-M`): the entry is the new path with its `old_path`.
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
                    "-M",
                    "--no-ext-diff",
                    base,
                    branch.as_str(),
                    "--",
                ],
            )
            .await?;
        let count = |text: &str, record: &str| -> Result<Option<u64>, GitError> {
            if text == "-" {
                return Ok(None);
            }
            text.parse()
                .map(Some)
                .map_err(|_| output.unexpected(format!("malformed numstat {record:?}")))
        };
        let mut fields = nul_fields(&output.stdout)?.into_iter();
        let mut entries = Vec::new();
        while let Some(record) = fields.next() {
            let mut parts = record.splitn(3, '\t');
            let (Some(added), Some(removed), Some(path)) =
                (parts.next(), parts.next(), parts.next())
            else {
                return Err(output.unexpected(format!("malformed numstat {record:?}")));
            };
            let (added, removed) = (count(added, &record)?, count(removed, &record)?);
            // A rename record has an empty path field, then the old and the new path.
            let (path, old_path) = if path.is_empty() {
                let (Some(old), Some(new)) = (fields.next(), fields.next()) else {
                    return Err(output.unexpected(format!("malformed numstat {record:?}")));
                };
                (new, Some(old))
            } else {
                (path.to_owned(), None)
            };
            entries.push(NumstatEntry {
                path,
                old_path,
                added,
                removed,
            });
        }
        Ok(entries)
    }

    /// The files that differ between the commit `base` and the tip of `branch`, sorted by path:
    /// `git diff --name-status` between the two commits, so untracked or ignored files in a
    /// worktree never show up. Renames are detected (`-M`).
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
                    "-M",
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
    /// boundary). `path` is taken literally: no pathspec magic or globs. With `old_path` (a
    /// renamed file) both paths are listed and `-M` pairs them, so the diff shows the rename
    /// and the content change.
    pub(crate) async fn file_diff(
        &self,
        root: &Path,
        base: &str,
        branch: &str,
        path: &str,
        old_path: Option<&str>,
        max_bytes: usize,
    ) -> Result<FileDiff, GitError> {
        let branch = branch_ref(branch);
        let mut args = vec![
            "--literal-pathspecs",
            "diff",
            "-M",
            "--no-ext-diff",
            "--no-textconv",
            base,
            branch.as_str(),
            "--",
        ];
        args.extend(old_path);
        args.push(path);
        let output = self.read(root, &args).await?;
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
    ) -> Result<MergeOutcome, GitError> {
        let Some(before) = self.head_commit(dir).await? else {
            return Err(GitError::UnexpectedOutput {
                command: "git merge".to_owned(),
                detail: "the checkout has no commits".to_owned(),
            });
        };
        let target = branch_ref(branch);
        let mut args = self.identity_flags(dir).await?;
        // Briareu's own merges never wait for a signing prompt and never run the user's hooks.
        args.extend(["-c", "commit.gpgsign=false"].map(str::to_owned));
        args.extend(["merge", "--no-ff", "--no-edit", "--no-verify"].map(str::to_owned));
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
    /// user's global configuration) does not set, so Briareu's commits never fail for lack of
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

// ---------------------------------------------------------------------------------------------
// Plumbing for applies (spec "apply-to-my-folder", design 2). Read-only: nothing here writes to
// a repository, an index or a ref.
// ---------------------------------------------------------------------------------------------

/// Paths per git call when a list is passed as arguments (keeps the command line short).
const PATH_CHUNK: usize = 256;

/// How one path changed in a raw diff.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RawStatus {
    Added,
    Modified,
    Deleted,
    TypeChanged,
    /// Only with rename detection.
    Renamed,
    /// Only with copy detection (never requested here, parsed for completeness).
    Copied,
    Unmerged,
}

/// One record of `git diff --raw -z --no-abbrev`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RawChange {
    pub(crate) status: RawStatus,
    /// Git file mode before (octal value, for example `0o100644`); `0` when absent.
    pub(crate) old_mode: u32,
    /// Git file mode after; `0` when absent.
    pub(crate) new_mode: u32,
    /// Full blob id before; all zeros when absent.
    pub(crate) old_oid: String,
    /// Full blob id after; all zeros when absent, and also for a working-tree side that git did
    /// not hash (an unstaged edit).
    pub(crate) new_oid: String,
    /// The path (the new path of a rename).
    pub(crate) path: String,
    /// The previous path of a rename or copy.
    pub(crate) old_path: Option<String>,
}

/// One entry of the index (`git ls-files -s`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct IndexEntry {
    pub(crate) mode: u32,
    pub(crate) oid: String,
    /// 0 for a normal entry, 1 to 3 while a merge is unresolved.
    pub(crate) stage: u8,
    pub(crate) path: String,
}

/// How `git merge-file` writes conflicts (`merge.conflictStyle`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum ConflictStyle {
    #[default]
    Merge,
    Diff3,
    /// Needs git 2.35 or newer.
    Zdiff3,
}

impl ConflictStyle {
    /// The style a `merge.conflictStyle` value names; anything else is the default style.
    pub(crate) fn from_config(value: Option<&str>) -> Self {
        match value.map(str::trim) {
            Some(v) if v.eq_ignore_ascii_case("diff3") => Self::Diff3,
            Some(v) if v.eq_ignore_ascii_case("zdiff3") => Self::Zdiff3,
            _ => Self::Merge,
        }
    }
}

/// The result of `git merge-file -p`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MergeFileOutcome {
    /// Merged without conflicts; the merged bytes.
    Clean(Vec<u8>),
    /// `conflicts` conflicts (git caps the count at 127); `content` has the markers.
    Conflicted { conflicts: u32, content: Vec<u8> },
    /// git refused: an input is binary.
    Binary,
}

/// An operation that leaves state in the repository and must finish first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GitOperation {
    Merge,
    CherryPick,
    Revert,
    /// A rebase (also `git am`, which shares `rebase-apply/`).
    Rebase,
}

impl GitOperation {
    /// Stable wire name.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Merge => "merge",
            Self::CherryPick => "cherry_pick",
            Self::Revert => "revert",
            Self::Rebase => "rebase",
        }
    }
}

/// Parses `git diff --raw -z --no-abbrev` (and `diff-tree`) output.
fn parse_raw(output: &Output) -> Result<Vec<RawChange>, GitError> {
    let mut changes = Vec::new();
    let mut fields = nul_fields(&output.stdout)?.into_iter();
    while let Some(meta) = fields.next() {
        let bad = || output.unexpected(format!("malformed raw record {meta:?}"));
        let body = meta.strip_prefix(':').ok_or_else(bad)?;
        let parts: Vec<&str> = body.split(' ').collect();
        let [old_mode, new_mode, old_oid, new_oid, status] = parts[..] else {
            return Err(bad());
        };
        let mode = |text: &str| u32::from_str_radix(text, 8).map_err(|_| bad());
        let status = match status.chars().next() {
            Some('A') => RawStatus::Added,
            Some('M') => RawStatus::Modified,
            Some('D') => RawStatus::Deleted,
            Some('T') => RawStatus::TypeChanged,
            Some('R') => RawStatus::Renamed,
            Some('C') => RawStatus::Copied,
            Some('U') => RawStatus::Unmerged,
            _ => return Err(bad()),
        };
        let first = fields
            .next()
            .ok_or_else(|| output.unexpected("raw record without a path"))?;
        let (path, old_path) = if matches!(status, RawStatus::Renamed | RawStatus::Copied) {
            let second = fields
                .next()
                .ok_or_else(|| output.unexpected("rename without its new path"))?;
            (second, Some(first))
        } else {
            (first, None)
        };
        changes.push(RawChange {
            status,
            old_mode: mode(old_mode)?,
            new_mode: mode(new_mode)?,
            old_oid: old_oid.to_owned(),
            new_oid: new_oid.to_owned(),
            path,
            old_path,
        });
    }
    Ok(changes)
}

impl Git {
    /// What changed between two commits: `git diff-tree -r -z --raw --no-abbrev [--no-renames |
    /// -M] <base> <tip>`, with modes and full blob ids on both sides. Without `renames` a rename
    /// is a delete plus an add. Sorted as git prints them (by path).
    pub(crate) async fn diff_commits_raw(
        &self,
        dir: &Path,
        base: &str,
        tip: &str,
        renames: bool,
    ) -> Result<Vec<RawChange>, GitError> {
        let rename_flag = if renames { "-M" } else { "--no-renames" };
        let output = self
            .read(
                dir,
                &[
                    "diff-tree",
                    "-r",
                    "-z",
                    "--raw",
                    "--no-abbrev",
                    "--no-ext-diff",
                    rename_flag,
                    base,
                    tip,
                    "--",
                ],
            )
            .await?;
        parse_raw(&output)
    }

    /// What differs between the commit `base` and the working tree of `dir`, through the index:
    /// `git diff --raw -z --no-abbrev [--no-renames | -M] <base> --`. Staged and unstaged edits
    /// both show (an unstaged edit has the all-zero new blob id), and so does a path removed from
    /// the index but still on disk (as deleted). Untracked files do not (see
    /// [`Self::untracked_files`]). A mode-only change counts only when the bit changed on disk.
    pub(crate) async fn diff_worktree_raw(
        &self,
        dir: &Path,
        base: &str,
        renames: bool,
    ) -> Result<Vec<RawChange>, GitError> {
        let rename_flag = if renames { "-M" } else { "--no-renames" };
        let output = self
            .read(
                dir,
                &[
                    "diff",
                    "--raw",
                    "-z",
                    "--no-abbrev",
                    "--no-ext-diff",
                    rename_flag,
                    base,
                    "--",
                ],
            )
            .await?;
        parse_raw(&output)
    }

    /// Files that are neither tracked nor ignored: `git ls-files --others --exclude-standard
    /// -z`, in git's order.
    pub(crate) async fn untracked_files(&self, dir: &Path) -> Result<Vec<String>, GitError> {
        let output = self
            .read(dir, &["ls-files", "--others", "--exclude-standard", "-z"])
            .await?;
        nul_fields(&output.stdout)
    }

    /// Files git does not track, ignored ones included, that match one of `pathspecs` (glob
    /// pathspec magic, `:(glob)...`): `git ls-files --others -z -- <pathspecs>`, relative to
    /// `dir` (the repository root), in git's order. Without `--exclude-standard` git lists the
    /// ignored files too. Nothing is listed for an empty `pathspecs`.
    pub(crate) async fn untracked_matching(
        &self,
        dir: &Path,
        pathspecs: &[&str],
    ) -> Result<Vec<String>, GitError> {
        self.ls_files_matching(dir, &["ls-files", "--others", "-z", "--"], pathspecs)
            .await
    }

    /// [`Git::untracked_matching`] without the ignored files (`--exclude-standard`).
    pub(crate) async fn untracked_unignored_matching(
        &self,
        dir: &Path,
        pathspecs: &[&str],
    ) -> Result<Vec<String>, GitError> {
        self.ls_files_matching(
            dir,
            &["ls-files", "--others", "--exclude-standard", "-z", "--"],
            pathspecs,
        )
        .await
    }

    /// Files git tracks that match one of `pathspecs` (glob pathspec magic): `git ls-files -z
    /// -- <pathspecs>`, relative to `dir`. Nothing is listed for an empty `pathspecs`.
    pub(crate) async fn tracked_matching(
        &self,
        dir: &Path,
        pathspecs: &[&str],
    ) -> Result<Vec<String>, GitError> {
        self.ls_files_matching(dir, &["ls-files", "-z", "--"], pathspecs)
            .await
    }

    async fn ls_files_matching(
        &self,
        dir: &Path,
        head: &[&str],
        pathspecs: &[&str],
    ) -> Result<Vec<String>, GitError> {
        if pathspecs.is_empty() {
            return Ok(Vec::new());
        }
        let mut args = head.to_vec();
        args.extend_from_slice(pathspecs);
        let output = self.read(dir, &args).await?;
        nul_fields(&output.stdout)
    }

    /// The index entries of `paths` (taken literally): `git ls-files -s -z`. A path that is not
    /// in the index has no entry; a path with an unresolved merge has one per stage.
    pub(crate) async fn index_entries(
        &self,
        dir: &Path,
        paths: &[String],
    ) -> Result<Vec<IndexEntry>, GitError> {
        let mut entries = Vec::new();
        for chunk in paths.chunks(PATH_CHUNK) {
            let mut args = vec!["--literal-pathspecs", "ls-files", "-s", "-z", "--"];
            args.extend(chunk.iter().map(String::as_str));
            let output = self.read(dir, &args).await?;
            for record in nul_fields(&output.stdout)? {
                let bad = || output.unexpected(format!("malformed index entry {record:?}"));
                let (meta, path) = record.split_once('\t').ok_or_else(bad)?;
                let parts: Vec<&str> = meta.split(' ').collect();
                let [mode, oid, stage] = parts[..] else {
                    return Err(bad());
                };
                entries.push(IndexEntry {
                    mode: u32::from_str_radix(mode, 8).map_err(|_| bad())?,
                    oid: oid.to_owned(),
                    stage: stage.parse().map_err(|_| bad())?,
                    path: path.to_owned(),
                });
            }
        }
        Ok(entries)
    }

    /// Which of `paths` (taken literally) have the skip-worktree bit (sparse checkout):
    /// `git ls-files -t -z`, tag `S`.
    pub(crate) async fn skip_worktree_paths(
        &self,
        dir: &Path,
        paths: &[String],
    ) -> Result<Vec<String>, GitError> {
        let mut skipped = Vec::new();
        for chunk in paths.chunks(PATH_CHUNK) {
            let mut args = vec!["--literal-pathspecs", "ls-files", "-t", "-z", "--"];
            args.extend(chunk.iter().map(String::as_str));
            let output = self.read(dir, &args).await?;
            for record in nul_fields(&output.stdout)? {
                if let Some(path) = record.strip_prefix("S ") {
                    skipped.push(path.to_owned());
                }
            }
        }
        Ok(skipped)
    }

    /// The blob `oid` in working-tree form, as `path` would be checked out in `dir` (its
    /// `.gitattributes`, end-of-line settings and smudge filters apply): `git cat-file --filters
    /// --path=<path> <oid>`, read to the end. One call per file, because with `--batch` the
    /// header carries the stored size, not the converted one.
    pub(crate) async fn filtered_blob(
        &self,
        dir: &Path,
        oid: &str,
        path: &str,
    ) -> Result<Vec<u8>, GitError> {
        let path_flag = format!("--path={path}");
        let args = ["cat-file", "--filters", path_flag.as_str(), oid].map(OsStr::new);
        let output = self.run(Some(dir), &args, true).await?;
        if output.success() {
            Ok(output.stdout)
        } else {
            Err(output.failed())
        }
    }

    /// The stored bytes of `path` in the commit `rev` (no conversion): `git cat-file blob
    /// <rev>:<path>`.
    pub(crate) async fn show_file(
        &self,
        dir: &Path,
        rev: &str,
        path: &str,
    ) -> Result<Vec<u8>, GitError> {
        let spec = format!("{rev}:{path}");
        let args = ["cat-file", "blob", spec.as_str()].map(OsStr::new);
        let output = self.run(Some(dir), &args, true).await?;
        if output.success() {
            Ok(output.stdout)
        } else {
            Err(output.failed())
        }
    }

    /// Three-way merge of three files on disk, printed instead of written: `git merge-file -p
    /// -L <ours> -L <base> -L <theirs> [--diff3|--zdiff3] [--marker-size=<n>] <ours> <base>
    /// <theirs>`. `marker_size` is the length of the marker runs (git's default is 7); the engine
    /// passes `None` for what it writes and another size to tell marker lines from content. Exit 0 is
    /// clean, a count up to 127 is the number of conflicts, 255 with a "binary" message is a
    /// refused binary input; anything else is an error.
    #[expect(
        clippy::too_many_arguments,
        reason = "three files, three labels, the style and the marker size are one git call"
    )]
    pub(crate) async fn merge_file(
        &self,
        dir: &Path,
        ours: &Path,
        base: &Path,
        theirs: &Path,
        labels: [&str; 3],
        style: ConflictStyle,
        marker_size: Option<u8>,
    ) -> Result<MergeFileOutcome, GitError> {
        let size_arg = marker_size.map(|n| format!("--marker-size={n}"));
        let mut args: Vec<&OsStr> = vec![OsStr::new("merge-file"), OsStr::new("-p")];
        for label in labels {
            args.extend([OsStr::new("-L"), OsStr::new(label)]);
        }
        match style {
            ConflictStyle::Merge => {}
            ConflictStyle::Diff3 => args.push(OsStr::new("--diff3")),
            ConflictStyle::Zdiff3 => args.push(OsStr::new("--zdiff3")),
        }
        if let Some(arg) = &size_arg {
            args.push(OsStr::new(arg));
        }
        args.extend([ours.as_os_str(), base.as_os_str(), theirs.as_os_str()]);
        let output = self.run(Some(dir), &args, true).await?;
        match output.status {
            Some(0) => Ok(MergeFileOutcome::Clean(output.stdout)),
            Some(count @ 1..=127) => Ok(MergeFileOutcome::Conflicted {
                conflicts: u32::try_from(count).unwrap_or(127),
                content: output.stdout,
            }),
            Some(255)
                if output.stdout.is_empty() && output.stderr.to_lowercase().contains("binary") =>
            {
                Ok(MergeFileOutcome::Binary)
            }
            _ => Err(output.failed()),
        }
    }

    /// Which of `paths` an ignore rule matches, in input order: `git check-ignore --no-index
    /// -z --stdin`. `--no-index` also reports a tracked path that a rule matches, and a path
    /// that does not exist yet.
    pub(crate) async fn ignored_paths(
        &self,
        dir: &Path,
        paths: &[String],
    ) -> Result<Vec<String>, GitError> {
        if paths.is_empty() {
            return Ok(Vec::new());
        }
        let args = ["check-ignore", "--no-index", "-z", "--stdin"].map(OsStr::new);
        let output = self
            .run_with_input(Some(dir), &args, &nul_joined(paths), true)
            .await?;
        match output.status {
            Some(0 | 1) => nul_fields(&output.stdout),
            _ => Err(output.failed()),
        }
    }

    /// Which of `paths` must never be merged as text because `.gitattributes` says `merge=binary`
    /// or `-merge` (also what the `binary` macro sets): `git check-attr -z --stdin merge`.
    pub(crate) async fn binary_merge_paths(
        &self,
        dir: &Path,
        paths: &[String],
    ) -> Result<Vec<String>, GitError> {
        if paths.is_empty() {
            return Ok(Vec::new());
        }
        let args = ["check-attr", "-z", "--stdin", "merge"].map(OsStr::new);
        let output = self
            .run_with_input(Some(dir), &args, &nul_joined(paths), true)
            .await?;
        if !output.success() {
            return Err(output.failed());
        }
        // Records: <path> NUL <attribute> NUL <value> NUL.
        let fields: Vec<String> = output
            .stdout
            .split(|b| *b == 0)
            .map(decode)
            .collect::<Result<_, _>>()?;
        let mut binary = Vec::new();
        for record in fields.chunks(3).filter(|r| r.len() == 3) {
            if matches!(record[2].as_str(), "unset" | "binary") {
                binary.push(record[0].clone());
            }
        }
        Ok(binary)
    }

    /// A configuration value as the repository in `dir` sees it, or `None` when unset:
    /// `git config --get <key>`.
    pub(crate) async fn config_get(
        &self,
        dir: &Path,
        key: &str,
    ) -> Result<Option<String>, GitError> {
        let args = ["config", "--get", key].map(OsStr::new);
        let output = self.run(Some(dir), &args, true).await?;
        match output.status {
            Some(0) => Ok(Some(output.line()?)),
            Some(1) => Ok(None),
            _ => Err(output.failed()),
        }
    }

    /// A boolean configuration value (`true`, `yes`, `on`, `1` and their opposites), `false`
    /// when unset: `git config --bool --get <key>`.
    pub(crate) async fn config_bool(&self, dir: &Path, key: &str) -> Result<bool, GitError> {
        let args = ["config", "--bool", "--get", key].map(OsStr::new);
        let output = self.run(Some(dir), &args, true).await?;
        match output.status {
            Some(0) => Ok(output.line()? == "true"),
            Some(1) => Ok(false),
            _ => Err(output.failed()),
        }
    }

    /// The folder's `merge.conflictStyle`.
    pub(crate) async fn conflict_style(&self, dir: &Path) -> Result<ConflictStyle, GitError> {
        let value = self.config_get(dir, "merge.conflictstyle").await?;
        Ok(ConflictStyle::from_config(value.as_deref()))
    }

    /// The operation in progress in the checkout `dir` (per worktree): `MERGE_HEAD`,
    /// `CHERRY_PICK_HEAD`, `REVERT_HEAD`, `rebase-merge/` or `rebase-apply/`, located with
    /// `git rev-parse --git-path`.
    pub(crate) async fn operation_in_progress(
        &self,
        dir: &Path,
    ) -> Result<Option<GitOperation>, GitError> {
        const MARKERS: [(&str, GitOperation); 5] = [
            ("MERGE_HEAD", GitOperation::Merge),
            ("CHERRY_PICK_HEAD", GitOperation::CherryPick),
            ("REVERT_HEAD", GitOperation::Revert),
            ("rebase-merge", GitOperation::Rebase),
            ("rebase-apply", GitOperation::Rebase),
        ];
        for (name, operation) in MARKERS {
            let output = self.read(dir, &["rev-parse", "--git-path", name]).await?;
            // Relative output is relative to `dir` (git ran with `-C dir`).
            let located = dir.join(output.line()?);
            if tokio::fs::try_exists(&located)
                .await
                .map_err(|source| GitError::Spawn {
                    program: located.display().to_string(),
                    source,
                })?
            {
                return Ok(Some(operation));
            }
        }
        Ok(None)
    }

    /// The shared git directory of the repository `dir` belongs to, absolute: the `.git` folder
    /// of the user's checkout, the same one from inside a linked worktree.
    /// `git rev-parse --path-format=absolute --git-common-dir`.
    pub(crate) async fn common_git_dir(&self, dir: &Path) -> Result<PathBuf, GitError> {
        let output = self
            .read(
                dir,
                &["rev-parse", "--path-format=absolute", "--git-common-dir"],
            )
            .await?;
        Ok(PathBuf::from(output.line()?))
    }

    /// The git directory of the checkout `dir` itself, absolute: for a linked worktree its
    /// administrative folder under `<common dir>/worktrees/`. `git rev-parse --absolute-git-dir`.
    pub(crate) async fn absolute_git_dir(&self, dir: &Path) -> Result<PathBuf, GitError> {
        let output = self.read(dir, &["rev-parse", "--absolute-git-dir"]).await?;
        Ok(PathBuf::from(output.line()?))
    }

    /// Whether the repository stores its refs as files (`refs/`, `packed-refs`), the only backend
    /// older git has. `git rev-parse --show-ref-format` (2.45 and later); a git that does not
    /// know the option has the files backend.
    pub(crate) async fn ref_storage_is_files(&self, dir: &Path) -> Result<bool, GitError> {
        let args = ["rev-parse", "--show-ref-format"].map(OsStr::new);
        let output = self.run(Some(dir), &args, true).await?;
        if output.success() {
            Ok(output.line()? == "files")
        } else {
            Ok(true)
        }
    }

    /// The repository's refs and `HEAD` as the repository check compares them (Design 8.2): every
    /// ref with its object id (`git for-each-ref`), the refs git names as broken on stderr, and
    /// `HEAD` (the full ref name when symbolic, an unborn branch included, else the object id).
    pub(crate) async fn ref_snapshot(&self, dir: &Path) -> Result<RefSnapshot, GitError> {
        let listing = self
            .read(
                dir,
                &["for-each-ref", "--format=%(refname)%00%(objectname)"],
            )
            .await?;
        let mut refs = std::collections::BTreeMap::new();
        for line in decode(&listing.stdout)?.lines() {
            let Some((name, oid)) = line.split_once('\0') else {
                return Err(listing.unexpected(format!("not a ref line: {line:?}")));
            };
            refs.insert(name.to_owned(), oid.to_owned());
        }
        let broken = listing
            .stderr
            .lines()
            .filter_map(|line| line.split_once("ignoring broken ref "))
            .map(|(_, name)| name.trim().to_owned())
            .collect();

        let symbolic = self
            .run(
                Some(dir),
                &["symbolic-ref", "-q", "HEAD"].map(OsStr::new),
                true,
            )
            .await?;
        let head = match symbolic.status {
            Some(0) => Some(symbolic.line()?),
            Some(1) => {
                let detached = self
                    .run(
                        Some(dir),
                        &["rev-parse", "-q", "--verify", "HEAD"].map(OsStr::new),
                        true,
                    )
                    .await?;
                match detached.status {
                    Some(0) => Some(detached.line()?),
                    Some(1) => None,
                    _ => return Err(detached.failed()),
                }
            }
            _ => return Err(symbolic.failed()),
        };
        Ok(RefSnapshot { refs, broken, head })
    }

    /// Like [`Self::run`] with `input` on stdin.
    async fn run_with_input(
        &self,
        dir: Option<&Path>,
        args: &[&OsStr],
        input: &[u8],
        read_only: bool,
    ) -> Result<Output, GitError> {
        use tokio::io::AsyncWriteExt;

        let mut cmd = self.command(dir, args, read_only);
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let command = describe(cmd.as_std());
        let spawn_error = |source| GitError::Spawn {
            program: self.program.display().to_string(),
            source,
        };
        let mut child = cmd.spawn().map_err(spawn_error)?;
        let stdin = child.stdin.take();
        // Written while the output is read, so a large input cannot deadlock on a full pipe.
        // git may stop reading early; a broken pipe is not an error here, the exit status is.
        let feed = async move {
            if let Some(mut stdin) = stdin {
                let _ = stdin.write_all(input).await;
            }
        };
        let (_, output) = tokio::join!(feed, child.wait_with_output());
        let output = output.map_err(spawn_error)?;
        Ok(Output {
            status: output.status.code(),
            stdout: output.stdout,
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
            command,
        })
    }
}

/// The refs and `HEAD` of a repository at one moment, as the repository check after a worker
/// compares them. Stored in `run/<worker id>-<attempt>.refs.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct RefSnapshot {
    /// Full ref name to full object id.
    pub(crate) refs: std::collections::BTreeMap<String, String>,
    /// Full names of the refs git reports as broken (`ignoring broken ref <name>`).
    pub(crate) broken: std::collections::BTreeSet<String>,
    /// A full ref name when `HEAD` is symbolic, a full object id when detached, `None` when
    /// neither can be read.
    pub(crate) head: Option<String>,
}

/// `paths` as NUL-terminated records, the input format of `-z --stdin`.
fn nul_joined(paths: &[String]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for path in paths {
        bytes.extend_from_slice(path.as_bytes());
        bytes.push(0);
    }
    bytes
}

// ---------------------------------------------------------------------------------------------
// The first commit (spec "apply-to-my-folder", addendum 2026-11-15, Design 17). The one place
// where the core commits outside a worktree in the data dir: `commit_first`, and the two ref
// calls that verify and roll back its result.
// ---------------------------------------------------------------------------------------------

/// Repository-selecting variables set on purpose for one call, after the scrub of
/// [`Git::command`]: the throwaway staging places of a first commit preview and the commit's
/// private index.
#[derive(Debug, Clone, Default)]
pub(crate) struct StageEnv {
    pub(crate) git_dir: Option<PathBuf>,
    pub(crate) work_tree: Option<PathBuf>,
    pub(crate) index_file: Option<PathBuf>,
    pub(crate) object_dir: Option<PathBuf>,
    pub(crate) alternates: Option<PathBuf>,
    /// `key=value` configuration for this call only (`GIT_CONFIG_COUNT`, git 2.31 and later).
    pub(crate) config: Vec<(String, String)>,
}

impl StageEnv {
    fn apply(&self, cmd: &mut Command) {
        if !self.config.is_empty() {
            cmd.env("GIT_CONFIG_COUNT", self.config.len().to_string());
            for (index, (key, value)) in self.config.iter().enumerate() {
                cmd.env(format!("GIT_CONFIG_KEY_{index}"), key);
                cmd.env(format!("GIT_CONFIG_VALUE_{index}"), value);
            }
        }
        let pairs = [
            ("GIT_DIR", &self.git_dir),
            ("GIT_WORK_TREE", &self.work_tree),
            ("GIT_INDEX_FILE", &self.index_file),
            ("GIT_OBJECT_DIRECTORY", &self.object_dir),
            ("GIT_ALTERNATE_OBJECT_DIRECTORIES", &self.alternates),
        ];
        for (name, value) in pairs {
            if let Some(value) = value {
                cmd.env(name, value);
            }
        }
    }
}

/// How much of a commit's output (hooks included) is kept.
pub(crate) const COMMIT_OUTPUT_LIMIT: usize = 64 * 1024;

/// The call of [`Git::commit_first`].
pub(crate) struct FirstCommitCall<'a> {
    /// The folder (its top level), where the commit and its hooks run.
    pub(crate) dir: &'a Path,
    /// The private index the commit is made from (`GIT_INDEX_FILE`).
    pub(crate) index_file: &'a Path,
    pub(crate) name: &'a str,
    pub(crate) email: &'a str,
    pub(crate) message: &'a str,
    pub(crate) allow_empty: bool,
    /// The process group is killed at this limit.
    pub(crate) timeout: std::time::Duration,
}

/// Why [`Git::commit_first`] did not make a commit.
#[derive(Debug, thiserror::Error)]
pub(crate) enum CommitFirstError {
    #[error("could not start git: {0}")]
    Spawn(String),
    /// git (or one of the user's hooks) refused: the exit status and what they printed.
    #[error("git commit failed ({status})")]
    Failed { status: String, output: String },
    /// The group was killed at the limit.
    #[error("git commit did not finish in time")]
    TimedOut { output: String },
}

/// Reads `reader` to its end, keeping the first `limit` bytes.
async fn read_capped<R: tokio::io::AsyncRead + Unpin>(mut reader: R, limit: usize) -> Vec<u8> {
    use tokio::io::AsyncReadExt;

    let mut kept = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match reader.read(&mut chunk).await {
            Ok(0) | Err(_) => return kept,
            Ok(read) => {
                let room = limit.saturating_sub(kept.len());
                kept.extend_from_slice(&chunk[..read.min(room)]);
            }
        }
    }
}

impl Git {
    /// Runs `git` with `stage` set after the scrub, optional stdin and a chosen locking mode.
    /// Returns the output whatever the status.
    pub(crate) async fn run_staged(
        &self,
        dir: &Path,
        stage: &StageEnv,
        args: &[&str],
        input: Option<&[u8]>,
        read_only: bool,
    ) -> Result<Output, GitError> {
        use tokio::io::AsyncWriteExt;

        let args: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
        let mut cmd = self.command(Some(dir), &args, read_only);
        stage.apply(&mut cmd);
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
        if input.is_some() {
            cmd.stdin(Stdio::piped());
        }
        let command = describe(cmd.as_std());
        let spawn_error = |source| GitError::Spawn {
            program: self.program.display().to_string(),
            source,
        };
        let mut child = cmd.spawn().map_err(spawn_error)?;
        let stdin = child.stdin.take();
        let feed = async move {
            if let (Some(mut stdin), Some(input)) = (stdin, input) {
                // git may stop reading early; the exit status tells.
                let _ = stdin.write_all(input).await;
            }
        };
        let (_, output) = tokio::join!(feed, child.wait_with_output());
        let output = output.map_err(spawn_error)?;
        Ok(Output {
            status: output.status.code(),
            stdout: output.stdout,
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
            command,
        })
    }

    /// The first commit of a folder: `git commit -q -m <message>` through the private index of
    /// `call`, with the typed identity as author and committer in the environment only (never
    /// in a config file), no editor, and with the user's hooks and signing (no `--no-verify`).
    /// It runs as the leader of its own process group (a job object on Windows) that is killed
    /// at `call.timeout`, so a hanging hook never outlives the call. Output is kept up to
    /// [`COMMIT_OUTPUT_LIMIT`]. It runs in the user's locale, not `LC_ALL=C` like the plumbing
    /// calls: hooks, signing and pinentry are the user's tools and speak the user's language.
    /// Nothing parses its output; it is only shown (cut) in a failure.
    pub(crate) async fn commit_first(
        &self,
        call: &FirstCommitCall<'_>,
    ) -> Result<(), CommitFirstError> {
        let mut command = process_wrap::tokio::CommandWrap::with_new(&self.program, |command| {
            command
                .arg("-c")
                .arg("color.ui=false")
                .arg("-C")
                .arg(call.dir)
                .arg("commit")
                .arg("-q")
                .arg("-m")
                .arg(call.message);
            if call.allow_empty {
                command.arg("--allow-empty");
            }
            for name in REPOSITORY_ENV {
                command.env_remove(name);
            }
            command
                .env("GIT_TERMINAL_PROMPT", "0")
                .envs(self.env.iter().map(|(name, value)| (name, value)))
                .env("GIT_INDEX_FILE", call.index_file)
                .env("GIT_AUTHOR_NAME", call.name)
                .env("GIT_AUTHOR_EMAIL", call.email)
                .env("GIT_COMMITTER_NAME", call.name)
                .env("GIT_COMMITTER_EMAIL", call.email)
                .env("GIT_EDITOR", ":")
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
        });
        #[cfg(unix)]
        command.wrap(process_wrap::tokio::ProcessGroup::leader());
        #[cfg(windows)]
        command.wrap(process_wrap::tokio::JobObject);
        command.wrap(process_wrap::tokio::KillOnDrop);
        let mut child = command
            .spawn()
            .map_err(|error| CommitFirstError::Spawn(error.to_string()))?;
        let mut pumps = Vec::new();
        if let Some(stdout) = child.stdout().take() {
            pumps.push(tokio::spawn(read_capped(stdout, COMMIT_OUTPUT_LIMIT)));
        }
        if let Some(stderr) = child.stderr().take() {
            pumps.push(tokio::spawn(read_capped(stderr, COMMIT_OUTPUT_LIMIT)));
        }
        let waited = tokio::time::timeout(call.timeout, child.wait()).await;
        let timed_out = waited.is_err();
        let status = match waited {
            Ok(status) => Some(status),
            Err(_) => {
                if let Err(error) = child.start_kill() {
                    tracing::debug!(%error, "killing the first commit's process group failed");
                }
                let _ = child.wait().await;
                None
            }
        };
        // The pipes close with the process; a hook's background child may keep them open.
        let mut output = Vec::new();
        let drain = async {
            for pump in &mut pumps {
                if let Ok(bytes) = pump.await {
                    output.extend_from_slice(&bytes);
                }
            }
        };
        if tokio::time::timeout(std::time::Duration::from_secs(2), drain)
            .await
            .is_err()
        {
            tracing::warn!("a process outside the commit's process group still holds its pipes");
        }
        if let Err(error) = child.start_kill() {
            tracing::debug!(%error, "killing the first commit's process group failed");
        }
        for pump in &pumps {
            pump.abort();
        }
        output.truncate(COMMIT_OUTPUT_LIMIT);
        let output = String::from_utf8_lossy(&output).trim().to_owned();
        if timed_out {
            return Err(CommitFirstError::TimedOut { output });
        }
        match status {
            Some(Ok(status)) if status.success() => Ok(()),
            Some(Ok(status)) => Err(CommitFirstError::Failed {
                status: status.code().map_or_else(
                    || "killed by a signal".to_owned(),
                    |code| format!("exit code {code}"),
                ),
                output,
            }),
            Some(Err(error)) => Err(CommitFirstError::Spawn(error.to_string())),
            None => Err(CommitFirstError::TimedOut { output }),
        }
    }

    /// Moves `reference` from `old` to `new` only if it still holds `old`: `git update-ref`.
    /// Puts back a user's commit that the first commit's verification found underneath its own.
    pub(crate) async fn update_ref_checked(
        &self,
        dir: &Path,
        reference: &str,
        new: &str,
        old: &str,
    ) -> Result<(), GitError> {
        self.mutate(dir, &["update-ref", reference, new, old]).await
    }

    /// Deletes `reference` only if it still holds `old`: `git update-ref -d`. Returns a
    /// repository to no commits when the first commit's verification rejects its own commit.
    pub(crate) async fn delete_ref_checked(
        &self,
        dir: &Path,
        reference: &str,
        old: &str,
    ) -> Result<(), GitError> {
        self.mutate(dir, &["update-ref", "-d", reference, old])
            .await
    }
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
            old_path: None,
        }
    }

    fn renamed(path: &str, old_path: &str) -> ChangedFile {
        ChangedFile {
            path: path.to_owned(),
            status: ChangedFileStatus::Renamed,
            old_path: Some(old_path.to_owned()),
        }
    }

    /// Ten distinct lines, so a rename with a small edit stays above git's 50% similarity.
    fn body(edit: Option<&str>) -> String {
        let mut text: String = (0..10).map(|n| format!("line {n}\n")).collect();
        if let Some(edit) = edit {
            text.push_str(edit);
            text.push('\n');
        }
        text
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
    async fn head_symbolic_ref_keeps_the_whole_name_even_unborn() {
        let tmp = TempDir::new().expect("tempdir");
        let root = tmp.path().join("unborn");
        fs::create_dir(&root).expect("mkdir");
        git(&root, &["init", "-q"]);
        git(&root, &["symbolic-ref", "HEAD", "refs/custom/main"]);
        let g = Git::default();
        assert_eq!(
            g.head_symbolic_ref(&root).await.expect("ref").as_deref(),
            Some("refs/custom/main")
        );
        let (_tmp, root) = repo();
        assert_eq!(
            g.head_symbolic_ref(&root).await.expect("ref").as_deref(),
            Some("refs/heads/main")
        );
        git(&root, &["checkout", "--detach"]);
        assert_eq!(g.head_symbolic_ref(&root).await.expect("ref"), None);
    }

    #[tokio::test]
    async fn is_ancestor_tells_ancestors_from_others() {
        let (_tmp, root) = repo();
        let first = head(&root);
        write(&root, "b.txt", "two\n");
        git(&root, &["add", "."]);
        git(&root, &["commit", "-m", "second"]);
        let second = head(&root);
        let g = Git::default();
        assert!(g.is_ancestor(&root, &first, &second).await.expect("ok"));
        assert!(g.is_ancestor(&root, &second, &second).await.expect("ok"));
        assert!(!g.is_ancestor(&root, &second, &first).await.expect("ok"));
        assert!(g.is_ancestor(&root, "nonsense", &second).await.is_err());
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
    async fn has_uncommitted_sees_untracked_and_modified_files_but_not_ignored_ones() {
        let (_tmp, root) = repo();
        let g = Git::default();
        assert!(!g.has_uncommitted(&root).await.expect("clean"));

        std::fs::write(root.join(".gitignore"), "ignored.txt\n").unwrap();
        git(&root, &["add", ".gitignore"]);
        git(&root, &["commit", "-q", "-m", "ignore"]);
        std::fs::write(root.join("ignored.txt"), "x").unwrap();
        assert!(!g.has_uncommitted(&root).await.expect("ignored only"));

        std::fs::write(root.join("new.txt"), "x").unwrap();
        assert!(g.has_uncommitted(&root).await.expect("untracked"));

        git(&root, &["add", "new.txt"]);
        git(&root, &["commit", "-q", "-m", "new"]);
        assert!(!g.has_uncommitted(&root).await.expect("committed"));

        std::fs::write(root.join("new.txt"), "changed").unwrap();
        assert!(g.has_uncommitted(&root).await.expect("modified"));
    }

    #[tokio::test]
    async fn tree_entry_reads_files_symlinks_gitlinks_and_misses() {
        let (_tmp, root) = repo();
        write(&root, "dir/b.txt", "b\n");
        write(&root, "we*ird.txt", "w\n");
        std::os::unix::fs::symlink("a.txt", root.join("link")).unwrap();
        git(&root, &["add", "."]);
        git(
            &root,
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                "160000,1111111111111111111111111111111111111111,sub",
            ],
        );
        git(&root, &["commit", "-q", "-m", "more"]);
        let head = head(&root);
        let g = Git::default();
        let (mode, oid) = g
            .tree_entry(&root, &head, "dir/b.txt")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(mode, 0o100_644);
        assert_eq!(oid, git(&root, &["rev-parse", "HEAD:dir/b.txt"]).trim());
        assert_eq!(
            g.tree_entry(&root, &head, "link").await.unwrap().unwrap().0,
            0o120_000
        );
        let sub = g.tree_entry(&root, &head, "sub").await.unwrap().unwrap();
        assert_eq!(sub, (0o160_000, "1".repeat(40)));
        // Literal: a glob matches nothing, a name with a star matches itself.
        assert_eq!(g.tree_entry(&root, &head, "*.txt").await.unwrap(), None);
        assert!(
            g.tree_entry(&root, &head, "we*ird.txt")
                .await
                .unwrap()
                .is_some()
        );
        assert_eq!(
            g.tree_entry(&root, &head, "missing.txt").await.unwrap(),
            None
        );
        assert_eq!(
            g.tree_entry(&root, &head, "dir/missing").await.unwrap(),
            None
        );
    }

    #[tokio::test]
    async fn object_size_and_commit_exists_after_gc() {
        let (_tmp, root) = repo();
        let g = Git::default();
        let oid = git(&root, &["rev-parse", "HEAD:a.txt"]).trim().to_owned();
        assert_eq!(g.object_size(&root, &oid).await.unwrap(), 4);
        assert!(g.object_size(&root, &"0".repeat(40)).await.is_err());

        let first = head(&root);
        assert!(g.commit_exists(&root, &first).await.unwrap());
        assert!(
            !g.commit_exists(&root, &oid).await.unwrap(),
            "a blob is not a commit"
        );
        assert!(!g.commit_exists(&root, &"0".repeat(40)).await.unwrap());

        // An unreachable commit is gone after gc.
        git(&root, &["checkout", "-q", "-b", "tmp"]);
        write(&root, "x.txt", "x\n");
        git(&root, &["add", "."]);
        git(&root, &["commit", "-q", "-m", "lost"]);
        let lost = head(&root);
        assert!(g.commit_exists(&root, &lost).await.unwrap());
        git(&root, &["checkout", "-q", "main"]);
        git(&root, &["branch", "-D", "tmp"]);
        git(&root, &["reflog", "expire", "--expire=now", "--all"]);
        git(&root, &["gc", "-q", "--prune=now"]);
        assert!(!g.commit_exists(&root, &lost).await.unwrap());
        assert!(g.commit_exists(&root, &first).await.unwrap());
    }

    #[tokio::test]
    async fn second_parent_is_the_merged_tip() {
        let (_tmp, root) = repo();
        git(&root, &["checkout", "-q", "-b", "side"]);
        write(&root, "s.txt", "s\n");
        git(&root, &["add", "."]);
        git(&root, &["commit", "-q", "-m", "side"]);
        let side = head(&root);
        git(&root, &["checkout", "-q", "main"]);
        write(&root, "m.txt", "m\n");
        git(&root, &["add", "."]);
        git(&root, &["commit", "-q", "-m", "main"]);
        git(&root, &["merge", "-q", "--no-ff", "-m", "merge", "side"]);
        let g = Git::default();
        assert_eq!(g.second_parent(&root, "HEAD").await.unwrap(), Some(side));
        assert_eq!(g.second_parent(&root, "HEAD^").await.unwrap(), None);
    }

    #[tokio::test]
    async fn branch_exists_reports_local_branches() {
        let (_tmp, root) = repo();
        git(&root, &["branch", "briareu/abc/fix"]);
        let g = Git::default();
        assert!(g.branch_exists(&root, "main").await.expect("exists"));
        assert!(
            g.branch_exists(&root, "briareu/abc/fix")
                .await
                .expect("exists")
        );
        assert!(
            !g.branch_exists(&root, "briareu/abc/other")
                .await
                .expect("exists")
        );
        // A prefix of an existing branch is not a branch.
        assert!(!g.branch_exists(&root, "briareu/abc").await.expect("exists"));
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
        g.add_worktree(&root, &wt, "briareu/ab12/fix", &base)
            .await
            .expect("add");

        // Parent directories that did not exist were created by git.
        assert!(wt.join("a.txt").is_file());
        assert!(!wt.starts_with(&root));
        assert_eq!(git(&wt, &["rev-parse", "HEAD"]).trim(), base);
        assert_eq!(git(&root, &["rev-parse", "briareu/ab12/fix"]).trim(), base);
        assert_eq!(
            git(&wt, &["symbolic-ref", "--short", "HEAD"]).trim(),
            "briareu/ab12/fix"
        );
        assert!(
            g.branch_exists(&root, "briareu/ab12/fix")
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
            .add_worktree(&root, &wt, "briareu/ab12/fix", &base)
            .await
            .expect("add");
        assert_eq!(git(&wt, &["rev-parse", "HEAD"]).trim(), base);
        assert!(!wt.join("later.txt").exists());
    }

    #[tokio::test]
    async fn add_worktree_refuses_an_existing_branch() {
        let (tmp, root) = repo();
        let base = head(&root);
        git(&root, &["branch", "briareu/ab12/fix"]);
        write(&root, "later.txt", "later\n");
        git(&root, &["add", "."]);
        git(&root, &["commit", "-m", "second"]);
        let branch_tip = git(&root, &["rev-parse", "briareu/ab12/fix"]);

        let wt = tmp.path().join("wt");
        let err = Git::default()
            .add_worktree(&root, &wt, "briareu/ab12/fix", &base)
            .await
            .expect_err("must fail");
        let GitError::Failed {
            command, stderr, ..
        } = &err
        else {
            panic!("expected Failed, got {err:?}");
        };
        assert!(
            command.contains("worktree add -b briareu/ab12/fix"),
            "{command}"
        );
        assert!(stderr.contains("already exists"), "{stderr}");
        assert!(!wt.exists());
        assert_eq!(git(&root, &["rev-parse", "briareu/ab12/fix"]), branch_tip);
    }

    #[tokio::test]
    async fn add_worktree_refuses_a_non_empty_path() {
        let (tmp, root) = repo();
        let base = head(&root);
        let wt = tmp.path().join("wt");
        write(&wt, "precious.txt", "keep me\n");

        let g = Git::default();
        let err = g
            .add_worktree(&root, &wt, "briareu/ab12/fix", &base)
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
            .branch_exists(&root, "briareu/ab12/fix")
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
            .add_worktree(&root, &wt, "briareu/ab12/fix", &base)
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
            .add_worktree(&root, &wt, "briareu/ab12/fix", &base)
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
    async fn changed_files_a_staged_move_is_a_rename_and_a_delete_stays_a_delete() {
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
                file("b.txt", ChangedFileStatus::Deleted),
                renamed("moved.txt", "a.txt"),
            ]
        );
        // Against the first base, b.txt was never there.
        let files = g.changed_files(&wt, &base).await.expect("changed");
        assert_eq!(files, [renamed("moved.txt", "a.txt")]);
    }

    #[tokio::test]
    async fn changed_files_an_untracked_move_stays_deleted_plus_added() {
        let (_tmp, _root, wt, base) = worktree().await;
        // A plain `mv`: nothing is staged, the new file is untracked.
        fs::rename(wt.join("a.txt"), wt.join("moved.txt")).expect("mv");

        let files = Git::default()
            .changed_files(&wt, &base)
            .await
            .expect("changed");
        assert_eq!(
            files,
            [
                file("a.txt", ChangedFileStatus::Deleted),
                file("moved.txt", ChangedFileStatus::Added),
            ]
        );
    }

    #[tokio::test]
    async fn changed_files_a_rename_with_edits_and_a_committed_pure_rename() {
        let (_tmp, _root, wt, _base) = worktree().await;
        write(&wt, "big.txt", &body(None));
        write(&wt, "plain.txt", &body(Some("plain")));
        commit_all(&wt, "files");
        let base = head(&wt);

        fs::create_dir_all(wt.join("dir")).expect("mkdir");
        git(&wt, &["mv", "big.txt", "dir/big2.txt"]);
        write(&wt, "dir/big2.txt", &body(Some("added")));
        git(&wt, &["mv", "plain.txt", "plain2.txt"]);
        commit_all(&wt, "moves");

        let files = Git::default()
            .changed_files(&wt, &base)
            .await
            .expect("changed");
        assert_eq!(
            files,
            [
                renamed("dir/big2.txt", "big.txt"),
                renamed("plain2.txt", "plain.txt")
            ]
        );
    }

    #[tokio::test]
    async fn changed_files_keeps_detecting_renames_with_diff_renames_off() {
        let (_tmp, _root, wt, base) = worktree().await;
        git(&wt, &["config", "diff.renames", "false"]);
        git(&wt, &["mv", "a.txt", "moved.txt"]);

        let files = Git::default()
            .changed_files(&wt, &base)
            .await
            .expect("changed");
        assert_eq!(files, [renamed("moved.txt", "a.txt")]);
    }

    #[tokio::test]
    async fn changed_files_between_and_numstat_report_a_rename() {
        let (tmp, root) = repo();
        let g = Git::default();
        write(&root, "old name.txt", &body(None));
        commit_all(&root, "seed");
        let base = head(&root);
        let wt = tmp.path().join("wt");
        g.add_worktree(&root, &wt, "orq/w/r", &base)
            .await
            .expect("worktree");
        fs::create_dir_all(wt.join("dir")).expect("mkdir");
        git(&wt, &["mv", "old name.txt", "dir/new é.txt"]);
        write(&wt, "dir/new é.txt", &body(Some("extra")));
        git(&wt, &["mv", "a.txt", "b.txt"]);
        commit_all(&wt, "moves");

        assert_eq!(
            g.changed_files_between(&root, &base, "orq/w/r")
                .await
                .expect("between"),
            [
                renamed("b.txt", "a.txt"),
                renamed("dir/new é.txt", "old name.txt")
            ]
        );
        assert_eq!(
            g.numstat(&root, &base, "orq/w/r").await.expect("numstat"),
            [
                NumstatEntry {
                    path: "b.txt".to_owned(),
                    old_path: Some("a.txt".to_owned()),
                    added: Some(0),
                    removed: Some(0)
                },
                NumstatEntry {
                    path: "dir/new é.txt".to_owned(),
                    old_path: Some("old name.txt".to_owned()),
                    added: Some(1),
                    removed: Some(0)
                },
            ]
        );
    }

    #[test]
    fn name_status_parsing_reads_renames_and_copies_and_refuses_unknown_letters() {
        let output = |bytes: &[u8]| Output {
            status: Some(0),
            stdout: bytes.to_vec(),
            stderr: String::new(),
            command: "git diff".to_owned(),
        };
        let parsed = parse_name_status(&output(
            b"R087\0old.rs\0new.rs\0C75\0src.rs\0copy.rs\0M\0m.rs\0",
        ))
        .expect("parse");
        assert_eq!(
            parsed,
            [
                renamed("new.rs", "old.rs"),
                file("copy.rs", ChangedFileStatus::Added),
                file("m.rs", ChangedFileStatus::Modified),
            ]
        );
        assert!(parse_name_status(&output(b"U\0x\0")).is_err());
        assert!(parse_name_status(&output(b"Rx\0a\0b\0")).is_err());
        assert!(parse_name_status(&output(b"R100\0only-one\0")).is_err());
        assert!(parse_name_status(&output(b"M100\0a\0")).is_err());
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
        assert!(message.contains("diff --name-status -z -M"), "{message}");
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
            .env("BRIAREU_GIT_PROBE", &root)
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

    /// Child half of the test above; a no-op unless the parent set `BRIAREU_GIT_PROBE`.
    #[tokio::test]
    async fn child_probe() {
        let Some(root) = std::env::var_os("BRIAREU_GIT_PROBE") else {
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
            .commit_leftovers(&wt, "Briareu: uncommitted work of s1 Title")
            .await
            .expect("commit")
            .expect("something to commit");

        assert_eq!(head(&wt), commit);
        assert_eq!(
            git(&wt, &["log", "-1", "--format=%s"]).trim(),
            "Briareu: uncommitted work of s1 Title"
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
            .commit_leftovers(&root, "Briareu: work")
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
    async fn commits_fall_back_to_the_briareu_identity_when_none_is_configured() {
        let (tmp, root) = repo();
        let home = tmp.path().join("home");
        fs::create_dir(&home).expect("home");
        let g = isolated(&home);
        write(&root, "w.txt", "work\n");
        g.commit_leftovers(&root, "msg").await.expect("commit");
        assert_eq!(
            git(&root, &["log", "-1", "--format=%an <%ae> %cn <%ce>"]).trim(),
            "Briareu <briareu@localhost> Briareu <briareu@localhost>"
        );
        // Only the missing half is replaced.
        git(&root, &["config", "user.name", "Ada"]);
        write(&root, "w2.txt", "more\n");
        g.commit_leftovers(&root, "msg").await.expect("commit");
        assert_eq!(
            git(&root, &["log", "-1", "--format=%an <%ae>"]).trim(),
            "Ada <briareu@localhost>"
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
                    old_path: None,
                    added: Some(2),
                    removed: Some(0)
                },
                NumstatEntry {
                    path: "bin.dat".to_owned(),
                    old_path: None,
                    added: None,
                    removed: None
                },
                NumstatEntry {
                    path: "dir/sp ace é.txt".to_owned(),
                    old_path: None,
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
            .file_diff(&root, &base, "orq/w/d", "a.txt", None, 10_000)
            .await
            .expect("diff");
        assert!(!diff.truncated);
        assert!(diff.text.contains("+changed"), "{}", diff.text);
        assert!(!diff.text.contains("other"), "{}", diff.text);

        // Cut inside a multi-byte character: the cut moves back to a boundary.
        let diff = g
            .file_diff(&root, &base, "orq/w/d", "é.txt", None, 300)
            .await
            .expect("diff");
        assert!(diff.truncated);
        assert!(diff.text.len() <= 300);
        assert!(!diff.text.contains('\u{fffd}'));

        // The path is literal: a glob matches nothing.
        let diff = g
            .file_diff(&root, &base, "orq/w/d", "*.txt", None, 10_000)
            .await
            .expect("diff");
        assert_eq!(diff.text, "");
    }

    #[tokio::test]
    async fn file_diff_of_a_renamed_file_shows_the_rename_and_the_edit() {
        let (tmp, root) = repo();
        let g = Git::default();
        write(&root, "old.txt", &body(None));
        commit_all(&root, "seed");
        let base = head(&root);
        let wt = tmp.path().join("wt");
        g.add_worktree(&root, &wt, "orq/w/rd", &base)
            .await
            .expect("worktree");
        git(&wt, &["mv", "old.txt", "new.txt"]);
        write(&wt, "new.txt", &body(Some("tail")));
        commit_all(&wt, "rename");

        let diff = g
            .file_diff(&root, &base, "orq/w/rd", "new.txt", Some("old.txt"), 10_000)
            .await
            .expect("diff");
        assert!(diff.text.contains("rename from old.txt"), "{}", diff.text);
        assert!(diff.text.contains("rename to new.txt"), "{}", diff.text);
        assert!(diff.text.contains("+tail"), "{}", diff.text);
        // Without the old path the same file reads as a plain addition.
        let diff = g
            .file_diff(&root, &base, "orq/w/rd", "new.txt", None, 10_000)
            .await
            .expect("diff");
        assert!(diff.text.contains("new file mode"), "{}", diff.text);
    }

    #[tokio::test]
    async fn merge_clean_makes_a_merge_commit_with_the_message() {
        let (tmp, root, orch) = orchestration().await;
        let g = Git::default();
        let base = head(&orch);
        worker_branch(&tmp, &root, "orq/w/a", &base, "a2.txt", "a\n").await;

        let outcome = g
            .merge_branch(&orch, "orq/w/a", "Briareu: merge s1")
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
            Some("Briareu: merge s1")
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
        g.merge_branch(&orch, "orq/w/a", "merge")
            .await
            .expect("merge");
        let tip = head(&orch);
        let again = g
            .merge_branch(&orch, "orq/w/a", "merge")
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
        g.merge_branch(&orch, "orq/w/a", "merge a")
            .await
            .expect("first merge");
        let tip = head(&orch);

        let outcome = g
            .merge_branch(&orch, "orq/w/b", "merge b")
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
        g.merge_branch(&orch, "orq/w/a", "merge a")
            .await
            .expect("first");
        let tip = head(&orch);

        let MergeOutcome::Conflicts { mut files } = g
            .merge_branch(&orch, "orq/w/b", "merge b")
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
            .merge_branch(&orch, "orq/w/a", "merge")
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
    async fn merge_hooks_are_skipped_for_briareu() {
        let (tmp, root) = repo();
        let home = tmp.path().join("home");
        fs::create_dir(&home).expect("home");
        let g = isolated(&home);
        let base = head(&root);
        worker_branch(&tmp, &root, "orq/x/a", &base, "a2.txt", "a\n").await;
        // Make `main` diverge so the merge needs a merge commit (and so the hook).
        write(&root, "m.txt", "m\n");
        commit_all(&root, "main moves");
        install_hook(&root, "pre-merge-commit");

        let outcome = g
            .merge_branch(&root, "orq/x/a", "briareu merge")
            .await
            .expect("the failing hook is skipped");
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

    // --- Plumbing for applies ---

    const ZERO_OID: &str = "0000000000000000000000000000000000000000";

    fn isolated_in(tmp: &TempDir) -> Git {
        let home = tmp.path().join("home");
        fs::create_dir_all(&home).expect("home");
        isolated(&home)
    }

    fn change<'a>(changes: &'a [RawChange], path: &str) -> &'a RawChange {
        changes
            .iter()
            .find(|c| c.path == path)
            .unwrap_or_else(|| panic!("no change for {path}: {changes:?}"))
    }

    #[tokio::test]
    async fn diff_commits_raw_reports_modes_and_full_ids() {
        let (_tmp, root) = repo();
        write(&root, "mod.txt", "one\n");
        write(&root, "gone.txt", "one\n");
        write(&root, "run.sh", "echo\n");
        let base = commit_all(&root, "base");
        write(&root, "mod.txt", "two\n");
        write(&root, "new.txt", "new\n");
        fs::remove_file(root.join("gone.txt")).expect("rm");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(root.join("run.sh"), fs::Permissions::from_mode(0o755))
                .expect("chmod");
        }
        let tip = commit_all(&root, "agent");

        let g = Git::default();
        let changes = g
            .diff_commits_raw(&root, &base, &tip, false)
            .await
            .expect("diff");
        let paths: Vec<&str> = changes.iter().map(|c| c.path.as_str()).collect();
        #[cfg(unix)]
        assert_eq!(paths, ["gone.txt", "mod.txt", "new.txt", "run.sh"]);
        #[cfg(not(unix))]
        assert_eq!(paths, ["gone.txt", "mod.txt", "new.txt"]);

        let modified = change(&changes, "mod.txt");
        assert_eq!(modified.status, RawStatus::Modified);
        assert_eq!(
            (modified.old_mode, modified.new_mode),
            (0o100_644, 0o100_644)
        );
        assert_eq!(modified.old_oid.len(), 40, "ids are not abbreviated");
        assert_eq!(
            modified.old_oid,
            git(&root, &["rev-parse", &format!("{base}:mod.txt")]).trim()
        );
        assert_eq!(
            modified.new_oid,
            git(&root, &["rev-parse", &format!("{tip}:mod.txt")]).trim()
        );

        let added = change(&changes, "new.txt");
        assert_eq!(added.status, RawStatus::Added);
        assert_eq!((added.old_mode, added.old_oid.as_str()), (0, ZERO_OID));

        let deleted = change(&changes, "gone.txt");
        assert_eq!(deleted.status, RawStatus::Deleted);
        assert_eq!((deleted.new_mode, deleted.new_oid.as_str()), (0, ZERO_OID));

        #[cfg(unix)]
        {
            let mode = change(&changes, "run.sh");
            assert_eq!(mode.status, RawStatus::Modified);
            assert_eq!((mode.old_mode, mode.new_mode), (0o100_644, 0o100_755));
            assert_eq!(mode.old_oid, mode.new_oid);
        }
    }

    #[tokio::test]
    async fn diff_commits_raw_pairs_a_rename_only_when_asked() {
        let (_tmp, root) = repo();
        write(
            &root,
            "old name.txt",
            "a long enough line of text\nsecond\nthird\n",
        );
        let base = commit_all(&root, "base");
        git(&root, &["mv", "old name.txt", "new name.txt"]);
        let tip = commit_all(&root, "rename");

        let g = Git::default();
        let plain = g
            .diff_commits_raw(&root, &base, &tip, false)
            .await
            .expect("diff");
        let statuses: Vec<(RawStatus, &str)> =
            plain.iter().map(|c| (c.status, c.path.as_str())).collect();
        assert_eq!(
            statuses,
            [
                (RawStatus::Added, "new name.txt"),
                (RawStatus::Deleted, "old name.txt")
            ]
        );

        let renamed = g
            .diff_commits_raw(&root, &base, &tip, true)
            .await
            .expect("diff");
        assert_eq!(renamed.len(), 1);
        assert_eq!(renamed[0].status, RawStatus::Renamed);
        assert_eq!(renamed[0].path, "new name.txt");
        assert_eq!(renamed[0].old_path.as_deref(), Some("old name.txt"));
    }

    #[tokio::test]
    async fn diff_worktree_raw_sees_unstaged_staged_mode_and_index_removed_paths() {
        let (_tmp, root) = repo();
        write(&root, "edited.txt", "one\n");
        write(&root, "staged.txt", "one\n");
        write(&root, "script.sh", "echo\n");
        write(&root, "dropped.txt", "one\n");
        write(&root, "untouched.txt", "one\n");
        let base = commit_all(&root, "base");

        write(&root, "edited.txt", "two\n");
        write(&root, "staged.txt", "two\n");
        git(&root, &["add", "staged.txt"]);
        git(&root, &["rm", "--cached", "--quiet", "dropped.txt"]);
        write(&root, "untracked.txt", "new\n");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(root.join("script.sh"), fs::Permissions::from_mode(0o755))
                .expect("chmod");
        }

        let g = Git::default();
        let changes = g
            .diff_worktree_raw(&root, &base, false)
            .await
            .expect("diff");
        let mut paths: Vec<&str> = changes.iter().map(|c| c.path.as_str()).collect();
        paths.sort_unstable();
        #[cfg(unix)]
        assert_eq!(
            paths,
            ["dropped.txt", "edited.txt", "script.sh", "staged.txt"]
        );
        #[cfg(not(unix))]
        assert_eq!(paths, ["dropped.txt", "edited.txt", "staged.txt"]);

        let edited = change(&changes, "edited.txt");
        assert_eq!(edited.new_oid, ZERO_OID, "an unstaged edit is not hashed");
        assert_ne!(edited.old_oid, ZERO_OID);
        assert_ne!(change(&changes, "staged.txt").new_oid, ZERO_OID);
        assert_eq!(change(&changes, "dropped.txt").status, RawStatus::Deleted);
        #[cfg(unix)]
        {
            let script = change(&changes, "script.sh");
            assert_eq!((script.old_mode, script.new_mode), (0o100_644, 0o100_755));
        }

        let untracked = g.untracked_files(&root).await.expect("untracked");
        assert!(untracked.contains(&"untracked.txt".to_owned()));
        assert!(
            untracked.contains(&"dropped.txt".to_owned()),
            "a path removed from the index is on disk and untracked"
        );
        assert!(!untracked.contains(&"untouched.txt".to_owned()));
    }

    #[tokio::test]
    async fn diff_worktree_raw_pairs_a_staged_rename_when_asked() {
        let (_tmp, root) = repo();
        write(&root, "a.txt", "one\n");
        write(
            &root,
            "doc.txt",
            "a long enough line of text\nsecond\nthird\n",
        );
        let base = commit_all(&root, "base");
        git(&root, &["mv", "doc.txt", "doc2.txt"]);
        let renamed = Git::default()
            .diff_worktree_raw(&root, &base, true)
            .await
            .expect("diff");
        assert_eq!(renamed.len(), 1);
        assert_eq!(renamed[0].status, RawStatus::Renamed);
        assert_eq!(renamed[0].old_path.as_deref(), Some("doc.txt"));
        assert_eq!(renamed[0].path, "doc2.txt");
    }

    #[tokio::test]
    async fn filtered_blob_applies_the_attributes_and_leaves_other_files_alone() {
        let (_tmp, root) = repo();
        write(&root, ".gitattributes", "*.txt text eol=crlf\n");
        write(&root, "note.txt", "line one\nline two\n");
        write(&root, "raw.bin", "line one\nline two\n");
        commit_all(&root, "attributes");
        let oid = |path: &str| {
            git(&root, &["rev-parse", &format!("HEAD:{path}")])
                .trim()
                .to_owned()
        };

        let g = Git::default();
        let text = g
            .filtered_blob(&root, &oid("note.txt"), "note.txt")
            .await
            .expect("filtered");
        assert_eq!(text, b"line one\r\nline two\r\n");
        let raw = g
            .filtered_blob(&root, &oid("raw.bin"), "raw.bin")
            .await
            .expect("filtered");
        assert_eq!(raw, b"line one\nline two\n");
        // The stored bytes stay LF.
        let stored = g
            .show_file(&root, "HEAD", "note.txt")
            .await
            .expect("stored");
        assert_eq!(stored, b"line one\nline two\n");

        let err = g
            .filtered_blob(&root, ZERO_OID, "note.txt")
            .await
            .expect_err("unknown object");
        assert!(matches!(err, GitError::Failed { .. }), "{err:?}");
        assert!(g.show_file(&root, "HEAD", "missing.txt").await.is_err());
    }

    fn merge_inputs(dir: &Path, ours: &[u8], base: &[u8], theirs: &[u8]) -> [PathBuf; 3] {
        let paths = [dir.join("ours"), dir.join("base"), dir.join("theirs")];
        for (path, bytes) in paths.iter().zip([ours, base, theirs]) {
            fs::write(path, bytes).expect("input");
        }
        paths
    }

    #[tokio::test]
    async fn merge_file_clean_conflicted_labelled_and_binary() {
        let tmp = TempDir::new().expect("tempdir");
        let dir = tmp.path();
        let g = Git::default();
        let base = b"a\nb\nc\nd\ne\nf\ng\n";
        let labels = ["your folder", "base", "Briareu abc"];

        let [o, b, t] = merge_inputs(
            dir,
            b"A\nb\nc\nd\ne\nf\ng\n",
            base,
            b"a\nb\nc\nd\ne\nf\nG\n",
        );
        let clean = g
            .merge_file(dir, &o, &b, &t, labels, ConflictStyle::Merge, None)
            .await
            .expect("merge");
        assert_eq!(
            clean,
            MergeFileOutcome::Clean(b"A\nb\nc\nd\ne\nf\nG\n".to_vec())
        );

        let [o, b, t] = merge_inputs(
            dir,
            b"X\nb\nc\nd\ne\nf\nY\n",
            base,
            b"P\nb\nc\nd\ne\nf\nQ\n",
        );
        let MergeFileOutcome::Conflicted { conflicts, content } = g
            .merge_file(dir, &o, &b, &t, labels, ConflictStyle::Merge, None)
            .await
            .expect("merge")
        else {
            panic!("expected conflicts");
        };
        assert_eq!(conflicts, 2);
        let text = String::from_utf8(content).expect("utf-8");
        assert!(
            text.contains("<<<<<<< your folder\nX\n=======\nP\n>>>>>>> Briareu abc\n"),
            "{text}"
        );
        assert!(!text.contains("||||||| base"));

        let MergeFileOutcome::Conflicted { content, .. } = g
            .merge_file(dir, &o, &b, &t, labels, ConflictStyle::Diff3, None)
            .await
            .expect("merge")
        else {
            panic!("expected conflicts");
        };
        let text = String::from_utf8(content).expect("utf-8");
        assert!(text.contains("||||||| base\na\n=======\nP\n"), "{text}");

        let [o, b, t] = merge_inputs(
            dir,
            b"a\nX\nc\nd\ne\nf\ng\n",
            base,
            b"a\nP\nc\nd\ne\nf\ng\n",
        );
        let zdiff3 = g
            .merge_file(dir, &o, &b, &t, labels, ConflictStyle::Zdiff3, None)
            .await
            .expect("zdiff3 needs git 2.35");
        assert!(matches!(zdiff3, MergeFileOutcome::Conflicted { .. }));

        let [o, b, t] = merge_inputs(dir, b"x\0one\n", b"x\0base\n", b"x\0two\n");
        let binary = g
            .merge_file(dir, &o, &b, &t, labels, ConflictStyle::Merge, None)
            .await
            .expect("merge");
        assert_eq!(binary, MergeFileOutcome::Binary);

        let missing = g
            .merge_file(
                dir,
                &dir.join("nope"),
                &b,
                &t,
                labels,
                ConflictStyle::Merge,
                None,
            )
            .await;
        assert!(missing.is_err(), "a missing input is an error");
    }

    #[tokio::test]
    async fn merge_file_marker_size_changes_only_the_marker_lines() {
        let tmp = TempDir::new().expect("tempdir");
        let dir = tmp.path();
        let g = Git::default();
        let [o, b, t] = merge_inputs(dir, b"a\nX\nc\n", b"a\nb\nc\n", b"a\nP\nc\n");
        async fn run(
            g: &Git,
            dir: &Path,
            inputs: &[PathBuf; 3],
            size: Option<u8>,
            style: ConflictStyle,
        ) -> String {
            let labels = ["your folder", "base", "Briareu abc"];
            let [o, b, t] = inputs;
            let MergeFileOutcome::Conflicted { content, .. } = g
                .merge_file(dir, o, b, t, labels, style, size)
                .await
                .expect("merge")
            else {
                panic!("expected a conflict");
            };
            String::from_utf8(content).expect("utf-8")
        }
        let inputs = [o, b, t];
        let plain = run(&g, dir, &inputs, None, ConflictStyle::Merge).await;
        assert_eq!(
            plain,
            "a\n<<<<<<< your folder\nX\n=======\nP\n>>>>>>> Briareu abc\nc\n"
        );
        let seven = run(&g, dir, &inputs, Some(7), ConflictStyle::Merge).await;
        assert_eq!(seven, plain, "7 is git's own default");
        let wide = run(&g, dir, &inputs, Some(31), ConflictStyle::Merge).await;
        let (open, mid, close) = ("<".repeat(31), "=".repeat(31), ">".repeat(31));
        assert_eq!(
            wide,
            format!("a\n{open} your folder\nX\n{mid}\nP\n{close} Briareu abc\nc\n")
        );
        let diff3 = run(&g, dir, &inputs, Some(31), ConflictStyle::Diff3).await;
        assert!(
            diff3.contains(&format!("{} base\nb\n{mid}", "|".repeat(31))),
            "{diff3}"
        );
    }

    #[tokio::test]
    async fn ignored_paths_include_missing_and_tracked_paths_in_input_order() {
        let (tmp, root) = repo();
        write(&root, ".gitignore", "*.log\nbuild/\n");
        write(&root, "tracked.txt", "one\n");
        commit_all(&root, "base");
        write(&root, "exists.log", "x\n");
        write(&root, "build/out.o", "x\n");
        write(&root, "kept.log", "x\n");
        git(&root, &["add", "--force", "kept.log"]);

        let g = isolated_in(&tmp);
        let paths: Vec<String> = [
            "exists.log",
            "tracked.txt",
            "missing.log",
            "build/out.o",
            "kept.log",
        ]
        .map(str::to_owned)
        .to_vec();
        assert_eq!(
            g.ignored_paths(&root, &paths).await.expect("ignored"),
            ["exists.log", "missing.log", "build/out.o", "kept.log"]
        );
        assert_eq!(
            g.ignored_paths(&root, &["tracked.txt".to_owned()])
                .await
                .expect("ignored"),
            Vec::<String>::new(),
            "exit 1 with nothing ignored is not an error"
        );
        assert!(g.ignored_paths(&root, &[]).await.expect("empty").is_empty());
    }

    #[tokio::test]
    async fn ignored_paths_handles_a_large_input() {
        let (tmp, root) = repo();
        write(&root, ".gitignore", "*.log\n");
        commit_all(&root, "ignore");
        let paths: Vec<String> = (0..20_000)
            .map(|i| format!("dir/with/long/path/file-{i}.log"))
            .collect();
        let ignored = isolated_in(&tmp)
            .ignored_paths(&root, &paths)
            .await
            .expect("ignored");
        assert_eq!(ignored.len(), paths.len());
    }

    #[tokio::test]
    async fn binary_merge_paths_follow_the_merge_attribute() {
        let (tmp, root) = repo();
        write(
            &root,
            ".gitattributes",
            "*.dat merge=binary\n*.raw -merge\n*.txt merge=text\n",
        );
        commit_all(&root, "attributes");
        let paths: Vec<String> = ["a.dat", "b.raw", "c.txt", "d.md"]
            .map(str::to_owned)
            .to_vec();
        assert_eq!(
            isolated_in(&tmp)
                .binary_merge_paths(&root, &paths)
                .await
                .expect("attributes"),
            ["a.dat", "b.raw"]
        );
    }

    #[tokio::test]
    async fn index_entries_and_skip_worktree_paths() {
        let (_tmp, root) = repo();
        write(&root, "tracked.txt", "one\n");
        write(&root, "sparse.txt", "one\n");
        write(&root, "[glob]*.txt", "one\n");
        commit_all(&root, "base");
        git(&root, &["update-index", "--skip-worktree", "sparse.txt"]);

        let g = Git::default();
        let paths: Vec<String> = ["tracked.txt", "sparse.txt", "[glob]*.txt", "absent.txt"]
            .map(str::to_owned)
            .to_vec();
        let entries = g.index_entries(&root, &paths).await.expect("entries");
        let oid = git(&root, &["rev-parse", ":tracked.txt"]).trim().to_owned();
        assert_eq!(entries.len(), 3, "an absent path has no entry");
        let tracked = entries
            .iter()
            .find(|e| e.path == "tracked.txt")
            .expect("tracked");
        assert_eq!(
            *tracked,
            IndexEntry {
                mode: 0o100_644,
                oid,
                stage: 0,
                path: "tracked.txt".to_owned()
            }
        );
        assert!(entries.iter().any(|e| e.path == "[glob]*.txt"), "literal");
        assert!(g.index_entries(&root, &[]).await.expect("none").is_empty());

        assert_eq!(
            g.skip_worktree_paths(&root, &paths).await.expect("skip"),
            ["sparse.txt"]
        );
    }

    #[tokio::test]
    async fn config_values_and_the_conflict_style() {
        let (tmp, root) = repo();
        let g = isolated_in(&tmp);
        assert_eq!(
            g.config_get(&root, "merge.conflictstyle")
                .await
                .expect("get"),
            None
        );
        assert!(!g.config_bool(&root, "core.ignorecase").await.expect("bool"));
        assert_eq!(
            g.conflict_style(&root).await.expect("style"),
            ConflictStyle::Merge
        );

        git(&root, &["config", "merge.conflictStyle", "diff3"]);
        git(&root, &["config", "core.ignorecase", "yes"]);
        assert_eq!(
            g.config_get(&root, "merge.conflictstyle")
                .await
                .expect("get"),
            Some("diff3".to_owned())
        );
        assert!(g.config_bool(&root, "core.ignorecase").await.expect("bool"));
        assert_eq!(
            g.conflict_style(&root).await.expect("style"),
            ConflictStyle::Diff3
        );

        git(&root, &["config", "merge.conflictStyle", "zdiff3"]);
        assert_eq!(
            g.conflict_style(&root).await.expect("style"),
            ConflictStyle::Zdiff3
        );
        assert_eq!(
            ConflictStyle::from_config(Some("other")),
            ConflictStyle::Merge
        );
    }

    #[tokio::test]
    async fn operation_in_progress_is_per_worktree_and_covers_every_marker() {
        let (tmp, root) = repo();
        let g = Git::default();
        assert_eq!(g.operation_in_progress(&root).await.expect("none"), None);

        // A real merge that stops before committing.
        let base = head(&root);
        let wt = worker_branch(&tmp, &root, "orq/x/a", &base, "a2.txt", "a\n").await;
        write(&root, "m.txt", "m\n");
        commit_all(&root, "main moves");
        git(&root, &["merge", "--no-commit", "--no-ff", "orq/x/a"]);
        assert_eq!(
            g.operation_in_progress(&root).await.expect("merge"),
            Some(GitOperation::Merge)
        );
        assert_eq!(
            g.operation_in_progress(&wt).await.expect("worktree"),
            None,
            "the state is per worktree"
        );
        git(&root, &["merge", "--abort"]);
        assert_eq!(g.operation_in_progress(&root).await.expect("none"), None);

        let dot_git = root.join(".git");
        for (name, directory, expected) in [
            ("CHERRY_PICK_HEAD", false, GitOperation::CherryPick),
            ("REVERT_HEAD", false, GitOperation::Revert),
            ("rebase-merge", true, GitOperation::Rebase),
            ("rebase-apply", true, GitOperation::Rebase),
        ] {
            let marker = dot_git.join(name);
            if directory {
                fs::create_dir(&marker).expect("marker dir");
            } else {
                fs::write(&marker, format!("{base}\n")).expect("marker");
            }
            assert_eq!(
                g.operation_in_progress(&root).await.expect("marker"),
                Some(expected),
                "{name}"
            );
            if directory {
                fs::remove_dir(&marker).expect("rm");
            } else {
                fs::remove_file(&marker).expect("rm");
            }
        }
        assert_eq!(GitOperation::CherryPick.as_str(), "cherry_pick");
    }

    #[tokio::test]
    async fn plumbing_reads_leave_the_repository_untouched() {
        let (_tmp, root) = repo();
        write(&root, "wip.txt", "uncommitted\n");
        let base = head(&root);
        let status = git(&root, &["status", "--porcelain=v1"]);
        let index = fs::read(root.join(".git/index")).expect("index");

        let g = Git::default();
        g.diff_worktree_raw(&root, &base, true).await.expect("diff");
        g.untracked_files(&root).await.expect("untracked");
        g.index_entries(&root, &["a.txt".to_owned()])
            .await
            .expect("entries");
        g.operation_in_progress(&root).await.expect("operation");

        assert_eq!(git(&root, &["status", "--porcelain=v1"]), status);
        assert_eq!(head(&root), base);
        assert_eq!(fs::read(root.join(".git/index")).expect("index"), index);
    }

    #[tokio::test]
    async fn the_common_and_own_git_dirs_differ_in_a_linked_worktree() {
        let (tmp, root) = repo();
        let g = Git::default();
        let base = head(&root);
        let wt = worker_branch(&tmp, &root, "orq/x/a", &base, "a2.txt", "a\n").await;

        let common_from_root = g.common_git_dir(&root).await.expect("common");
        let common_from_wt = g.common_git_dir(&wt).await.expect("common");
        let own = g.absolute_git_dir(&wt).await.expect("own");

        assert!(common_from_root.is_absolute());
        assert_eq!(
            fs::canonicalize(&common_from_root).expect("canon"),
            fs::canonicalize(&common_from_wt).expect("canon")
        );
        assert_eq!(
            fs::canonicalize(own.parent().expect("parent")).expect("canon"),
            fs::canonicalize(common_from_root.join("worktrees")).expect("canon")
        );
        assert_eq!(
            fs::canonicalize(g.absolute_git_dir(&root).await.expect("main")).expect("canon"),
            fs::canonicalize(&common_from_root).expect("canon")
        );
    }

    #[tokio::test]
    async fn a_repository_with_the_default_ref_storage_is_files() {
        let (_tmp, root) = repo();

        assert!(
            Git::default()
                .ref_storage_is_files(&root)
                .await
                .expect("format")
        );
    }

    #[tokio::test]
    async fn ref_snapshot_lists_refs_head_and_broken_refs() {
        let (_tmp, root) = repo();
        let tip = head(&root);
        git(&root, &["branch", "other"]);
        git(&root, &["tag", "v1"]);
        let git_dir = root.join(".git");
        fs::write(git_dir.join("refs/heads/empty"), "").expect("empty ref");

        let snapshot = Git::default().ref_snapshot(&root).await.expect("snapshot");

        assert_eq!(snapshot.refs.get("refs/heads/main"), Some(&tip));
        assert_eq!(snapshot.refs.get("refs/heads/other"), Some(&tip));
        assert_eq!(snapshot.refs.get("refs/tags/v1"), Some(&tip));
        assert!(!snapshot.refs.contains_key("refs/heads/empty"));
        assert!(snapshot.broken.contains("refs/heads/empty"), "{snapshot:?}");
        assert_eq!(snapshot.head.as_deref(), Some("refs/heads/main"));

        git(&root, &["checkout", "--detach"]);
        let detached = Git::default().ref_snapshot(&root).await.expect("snapshot");
        assert_eq!(detached.head.as_deref(), Some(tip.as_str()));
    }

    #[tokio::test]
    async fn ref_snapshot_of_an_unborn_branch_names_the_branch() {
        let tmp = TempDir::new().expect("tempdir");
        let root = tmp.path().join("repo");
        fs::create_dir(&root).expect("mkdir");
        git(&root, &["init", "--initial-branch=main"]);

        let snapshot = Git::default().ref_snapshot(&root).await.expect("snapshot");

        assert!(snapshot.refs.is_empty());
        assert_eq!(snapshot.head.as_deref(), Some("refs/heads/main"));
    }

    /// Design 17.11: the git subcommands that create a commit or move a ref appear, in the
    /// non-test source of the core, only in the functions of this allowlist, each saying where
    /// it runs. A new entry fails the test until the list is changed in review.
    #[test]
    fn commits_and_ref_moves_are_confined_to_the_allowlist() {
        const SUBCOMMANDS: [&str; 10] = [
            "commit",
            "commit-tree",
            "merge",
            "cherry-pick",
            "revert",
            "rebase",
            "reset",
            "update-ref",
            "branch",
            "read-tree",
        ];
        // (file, function): where it runs.
        const ALLOWED: [(&str, &str); 14] = [
            // The worker's worktree, after a run.
            ("git.rs", "commit_leftovers"),
            // The orchestration worktree (accepting a worker's branch).
            ("git.rs", "merge_branch"),
            // Branches Briareu creates and deletes for its own worktrees.
            ("git.rs", "create_branch"),
            ("git.rs", "delete_branch"),
            // The first commit and its verification (Design 17.4, steps 9 and 10).
            ("git.rs", "commit_first"),
            ("git.rs", "update_ref_checked"),
            ("git.rs", "delete_ref_checked"),
            // The first commit's index (step 11).
            ("first_commit/commit.rs", "install_index"),
            // Names of operations in progress and of an attribute; nothing is run.
            ("git.rs", "as_str"),
            ("git.rs", "binary_merge_paths"),
            ("git.rs", "operation_in_progress"),
            ("git.rs", "ref_snapshot"),
            // A JSON field named `commit` in a tool answer, and the git commands the deny
            // rules refuse a worker; neither runs git.
            ("orchestrator/leader/accept.rs", "accept_result"),
            ("adapter/claude_code.rs", "SHARED_GIT_COMMANDS"),
        ];

        fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
            for entry in fs::read_dir(dir).expect("source folder") {
                let path = entry.expect("entry").path();
                if path.is_dir() {
                    if path.file_name().is_some_and(|name| name == "tests") {
                        continue;
                    }
                    sources(&path, out);
                } else if path.extension().is_some_and(|ext| ext == "rs")
                    && path.file_name().is_some_and(|name| name != "tests.rs")
                {
                    out.push(path);
                }
            }
        }

        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        sources(&src, &mut files);
        let mut offenders = Vec::new();
        for file in files {
            let rel = file
                .strip_prefix(&src)
                .expect("under src")
                .to_string_lossy()
                .replace('\\', "/");
            // The classifier names these words as text to refuse; it runs nothing.
            if rel == "git_guard.rs" {
                continue;
            }
            let text = fs::read_to_string(&file).expect("source file");
            let code = text
                .split("#[cfg(test)]\nmod tests")
                .next()
                .expect("code part");
            let mut current = String::new();
            for line in code.lines() {
                if let Some(rest) = line.trim_start().split("fn ").nth(1)
                    && line.trim_start().starts_with(['f', 'p', 'a'])
                    && let Some(name) = rest.split(['(', '<']).next()
                {
                    current = name.to_owned();
                }
                let item = line.trim_start().trim_start_matches("pub(crate) ");
                if let Some(rest) = item.strip_prefix("const ")
                    && let Some(name) = rest.split(':').next()
                {
                    current = name.to_owned();
                }
                if line.trim_start().starts_with("//") {
                    continue;
                }
                for word in SUBCOMMANDS {
                    if line.contains(&format!("\"{word}\""))
                        && !ALLOWED.contains(&(rel.as_str(), current.as_str()))
                    {
                        offenders.push(format!("{rel}: fn {current}: \"{word}\""));
                    }
                }
            }
        }
        assert!(
            offenders.is_empty(),
            "a commit or ref-moving subcommand appears outside the allowlist: {offenders:#?}"
        );
    }
}
