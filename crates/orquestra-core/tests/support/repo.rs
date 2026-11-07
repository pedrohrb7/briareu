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
        "user.name=orquestra-tests",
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
