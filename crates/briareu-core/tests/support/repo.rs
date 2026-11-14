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
