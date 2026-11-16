//! Throwaway git repositories for tests that need a real one.

use std::path::Path;
use std::process::Command;

use tempfile::TempDir;

/// A git repository in a temporary directory, with one commit, removed when dropped.
pub struct TempRepo {
    dir: TempDir,
}

impl TempRepo {
    pub fn path(&self) -> &Path {
        self.dir.path()
    }

    /// Runs git in the repository and returns its stdout. Panics when git fails.
    pub fn git(&self, args: &[&str]) -> String {
        git_in(self.path(), args)
    }

    /// Writes `contents` to `rel` (creating parent directories) inside the repository.
    pub fn write(&self, rel: &str, contents: &[u8]) {
        let target = self.path().join(rel);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).expect("parent directory");
        }
        std::fs::write(target, contents).expect("test file");
    }

    /// Stages everything and commits with the fixed test identity. Returns the new commit id.
    pub fn commit_all(&self, message: &str) -> String {
        self.git(&["add", "--all"]);
        self.git(&[
            "-c",
            "user.name=briareu-tests",
            "-c",
            "user.email=tests@localhost",
            "commit",
            "--quiet",
            "--no-verify",
            "-m",
            message,
        ]);
        self.git(&["rev-parse", "HEAD"]).trim().to_owned()
    }
}

/// Runs git in `dir` with optional stdin and returns the whole output, whatever the status.
pub fn git_output(dir: &Path, args: &[&str], stdin: Option<&[u8]>) -> std::process::Output {
    use std::io::Write;
    use std::process::Stdio;

    let mut child = Command::new("git")
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("git can be started");
    let mut pipe = child.stdin.take().expect("stdin is piped");
    if let Some(bytes) = stdin {
        pipe.write_all(bytes).expect("stdin accepts the input");
    }
    drop(pipe);
    child.wait_with_output().expect("git finishes")
}

/// Creates a repository with a `README.md` committed on `main`. The commit identity is set
/// per command, so the user's git configuration does not matter.
pub fn temp_repo() -> TempRepo {
    let repo = TempRepo {
        dir: tempfile::tempdir().expect("temporary directory"),
    };
    repo.git(&["init", "--quiet", "--initial-branch=main"]);
    std::fs::write(repo.path().join("README.md"), "# test repository\n").expect("README");
    repo.git(&["add", "README.md"]);
    repo.git(&[
        "-c",
        "user.name=briareu-tests",
        "-c",
        "user.email=tests@localhost",
        "commit",
        "--quiet",
        "--no-verify",
        "-m",
        "initial commit",
    ]);
    repo
}

/// Runs git in `dir` with extra environment variables and optional stdin, isolated from the
/// user's and the system's git configuration (`GIT_CONFIG_GLOBAL` and `HOME` point at an
/// empty folder unless `envs` overrides them). Returns the whole output, whatever the status.
pub fn git_env(
    dir: &Path,
    args: &[&str],
    envs: &[(&str, &str)],
    stdin: Option<&[u8]>,
) -> std::process::Output {
    use std::io::Write;
    use std::process::Stdio;

    let mut cmd = Command::new("git");
    cmd.args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("HOME", "/nonexistent-briareu-home")
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_AUTHOR_NAME")
        .env_remove("GIT_AUTHOR_EMAIL")
        .env_remove("GIT_COMMITTER_NAME")
        .env_remove("GIT_COMMITTER_EMAIL")
        .env_remove("EMAIL");
    for (key, value) in envs {
        cmd.env(key, value);
    }
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("git can be started");
    let mut pipe = child.stdin.take().expect("stdin is piped");
    if let Some(bytes) = stdin {
        pipe.write_all(bytes).expect("stdin accepts the input");
    }
    drop(pipe);
    child.wait_with_output().expect("git finishes")
}

/// A repository with no commit (`git init`, branch `main`), removed when dropped.
pub fn unborn_repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("temporary directory");
    let out = git_env(
        dir.path(),
        &["init", "--quiet", "--initial-branch=main"],
        &[],
        None,
    );
    assert!(out.status.success(), "git init failed");
    dir
}

/// Every entry under `root` (directories, files, links; links are not followed) with its
/// kind, size and modification time, to prove a command wrote nothing there.
pub fn tree_snapshot(
    root: &Path,
) -> std::collections::BTreeMap<String, (String, u64, std::time::SystemTime)> {
    fn walk(
        root: &Path,
        dir: &Path,
        out: &mut std::collections::BTreeMap<String, (String, u64, std::time::SystemTime)>,
    ) {
        for entry in std::fs::read_dir(dir).expect("readable directory") {
            let entry = entry.expect("entry");
            let path = entry.path();
            let meta = std::fs::symlink_metadata(&path).expect("metadata");
            let rel = path
                .strip_prefix(root)
                .expect("under root")
                .to_string_lossy()
                .into_owned();
            let kind = if meta.is_dir() {
                "dir"
            } else if meta.file_type().is_symlink() {
                "link"
            } else {
                "file"
            };
            out.insert(
                rel,
                (kind.to_owned(), meta.len(), meta.modified().expect("mtime")),
            );
            if meta.is_dir() {
                walk(root, &path, out);
            }
        }
    }
    let mut out = std::collections::BTreeMap::new();
    walk(root, root, &mut out);
    out
}

fn git_in(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("git can be started");
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("git output is UTF-8")
}
