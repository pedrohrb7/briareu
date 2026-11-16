//! The first commit engine against real repositories (spec Testing, addendum 2026-11-15).
//!
//! These are unit tests, not `tests/first_commit_*.rs`: the engine is crate-private, like the
//! apply engine and the store (see `crates/briareu-core/CLAUDE.md`). Every case runs git
//! isolated from the machine's configuration: a global config file, a home folder and a data
//! dir of its own, per [`World`].

mod check;
mod commit;
mod hooks;
mod preview;
mod pure;
mod recover;

use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use tempfile::TempDir;

use super::{Config, FirstCommitEngine};
use crate::git::Git;
use crate::support::repo::git_env;

/// A temporary world: a home folder, a data dir, a global git config and a place for folders.
pub(super) struct World {
    _root: TempDir,
    pub(super) home: PathBuf,
    pub(super) data: PathBuf,
    pub(super) gitconfig: PathBuf,
    work: PathBuf,
}

impl World {
    pub(super) fn new() -> Self {
        let root = tempfile::tempdir().expect("temporary directory");
        let base = root.path().canonicalize().expect("canonical root");
        let world = Self {
            home: base.join("home"),
            data: base.join("data"),
            gitconfig: base.join("gitconfig"),
            work: base.join("work"),
            _root: root,
        };
        for dir in [&world.home, &world.data, &world.work] {
            std::fs::create_dir_all(dir).expect("world folder");
        }
        std::fs::write(&world.gitconfig, "[init]\n\tdefaultBranch = main\n").expect("gitconfig");
        world
    }

    /// An empty folder named `name`.
    pub(super) fn folder(&self, name: &str) -> PathBuf {
        let path = self.work.join(name);
        std::fs::create_dir_all(&path).expect("folder");
        path
    }

    /// Sets a key of the global git config.
    pub(super) fn config(&self, key: &str, value: &str) {
        let config = self.gitconfig.to_str().expect("utf-8 path");
        self.git(&self.work, &["config", "--file", config, key, value]);
    }

    fn envs(&self) -> Vec<(&'static str, String)> {
        vec![
            (
                "GIT_CONFIG_GLOBAL",
                self.gitconfig.to_string_lossy().into_owned(),
            ),
            ("HOME", self.home.to_string_lossy().into_owned()),
            (
                "XDG_CONFIG_HOME",
                self.home.join(".config").to_string_lossy().into_owned(),
            ),
        ]
    }

    /// Runs git in `dir`, isolated; panics when it fails. Returns stdout.
    pub(super) fn git(&self, dir: &Path, args: &[&str]) -> String {
        let out = self.git_status(dir, args);
        assert!(
            out.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).expect("utf-8 output")
    }

    /// Runs git in `dir`, isolated; returns the whole output.
    pub(super) fn git_status(&self, dir: &Path, args: &[&str]) -> std::process::Output {
        let envs = self.envs();
        let pairs: Vec<(&str, &str)> = envs.iter().map(|(k, v)| (*k, v.as_str())).collect();
        git_env(dir, args, &pairs, None)
    }

    /// A commit made by the user in `dir` (a stand-in for "someone committed meanwhile").
    pub(super) fn user_commit(&self, dir: &Path, message: &str) -> String {
        self.git(
            dir,
            &[
                "-c",
                "user.name=Someone",
                "-c",
                "user.email=someone@example.com",
                "commit",
                "--allow-empty",
                "--no-verify",
                "-q",
                "-m",
                message,
            ],
        );
        self.git(dir, &["rev-parse", "HEAD"]).trim().to_owned()
    }

    pub(super) fn engine(&self) -> FirstCommitEngine {
        self.engine_with(&[], Duration::from_secs(120))
    }

    /// An engine whose environment lookup also knows `extra`, with a commit timeout.
    pub(super) fn engine_with(
        &self,
        extra: &[(&str, &str)],
        commit_timeout: Duration,
    ) -> FirstCommitEngine {
        FirstCommitEngine::new(self.config_with(extra, commit_timeout))
    }

    pub(super) fn config_with(&self, extra: &[(&str, &str)], commit_timeout: Duration) -> Config {
        let gitconfig = self.gitconfig.clone();
        let git = Git::default().with_env(&[
            ("GIT_CONFIG_NOSYSTEM", OsStr::new("1")),
            ("GIT_CONFIG_GLOBAL", gitconfig.as_os_str()),
            ("HOME", self.home.as_os_str()),
            ("XDG_CONFIG_HOME", self.home.join(".config").as_os_str()),
        ]);
        let mut vars: HashMap<String, String> = HashMap::from([
            ("HOME".to_owned(), self.home.to_string_lossy().into_owned()),
            (
                "XDG_CONFIG_HOME".to_owned(),
                self.home.join(".config").to_string_lossy().into_owned(),
            ),
        ]);
        for (key, value) in extra {
            vars.insert((*key).to_owned(), (*value).to_owned());
        }
        let mut config = Config::new(
            git,
            self.data.clone(),
            Duration::from_secs(60),
            commit_timeout,
        );
        config.env = Arc::new(move |name| vars.get(name).cloned());
        config.home = Some(self.home.clone());
        config
    }

    /// Whether any attempt folder is left in the data dir.
    pub(super) fn attempts_left(&self) -> usize {
        match std::fs::read_dir(self.data.join("first-commit")) {
            Ok(dir) => dir.count(),
            Err(_) => 0,
        }
    }
}

/// Writes `text` to `rel` under `dir`, creating parents.
pub(super) fn write(dir: &Path, rel: &str, text: &str) {
    let path = dir.join(rel);
    std::fs::create_dir_all(path.parent().expect("parent")).expect("parents");
    std::fs::write(path, text).expect("file");
}

/// Installs an executable hook script in `dir`'s repository.
#[cfg(unix)]
pub(super) fn hook(dir: &Path, name: &str, script: &str) {
    use std::os::unix::fs::PermissionsExt;

    let hooks = dir.join(".git").join("hooks");
    std::fs::create_dir_all(&hooks).expect("hooks folder");
    let path = hooks.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).expect("hook");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("hook mode");
}

/// Every entry of `dir` with kind, size and modification time, `.git` included.
pub(super) fn snapshot(
    dir: &Path,
) -> std::collections::BTreeMap<String, (String, u64, std::time::SystemTime)> {
    crate::support::repo::tree_snapshot(dir)
}

/// The folder's files only (`.git` left out) with their bytes, to compare working trees.
pub(super) fn contents(dir: &Path) -> std::collections::BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, dir: &Path, out: &mut std::collections::BTreeMap<String, Vec<u8>>) {
        for entry in std::fs::read_dir(dir).expect("readable") {
            let path = entry.expect("entry").path();
            let rel = path
                .strip_prefix(root)
                .expect("under")
                .to_string_lossy()
                .into_owned();
            if rel == ".git" {
                continue;
            }
            let meta = std::fs::symlink_metadata(&path).expect("metadata");
            if meta.is_dir() {
                walk(root, &path, out);
            } else if meta.file_type().is_symlink() {
                let target = std::fs::read_link(&path).expect("link");
                out.insert(rel, target.to_string_lossy().into_owned().into_bytes());
            } else {
                out.insert(rel, std::fs::read(&path).expect("file"));
            }
        }
    }
    let mut out = std::collections::BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}
