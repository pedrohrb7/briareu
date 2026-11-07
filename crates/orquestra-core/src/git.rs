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

use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use tokio::process::Command;

use crate::log::{ChangedFile, ChangedFileStatus};

/// Variables that select which repository git operates on. They are removed from every child so
/// a git hook (or wrapper) that runs Orquestra cannot redirect its calls to another repository.
const REPOSITORY_ENV: [&str; 8] = [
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
        }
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

        let mut files = Vec::new();
        let mut fields = nul_fields(&tracked.stdout)?.into_iter();
        while let Some(letter) = fields.next() {
            let status = match letter.as_str() {
                "A" => ChangedFileStatus::Added,
                "M" => ChangedFileStatus::Modified,
                "D" => ChangedFileStatus::Deleted,
                "T" => ChangedFileStatus::TypeChanged,
                other => {
                    return Err(tracked.unexpected(format!("unknown status letter {other:?}")));
                }
            };
            let path = fields
                .next()
                .ok_or_else(|| tracked.unexpected("status letter without a path"))?;
            files.push(ChangedFile { path, status });
        }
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
}
