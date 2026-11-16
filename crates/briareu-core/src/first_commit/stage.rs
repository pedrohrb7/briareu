//! Git's own staging, in throwaway places (17.3) and in the commit's private index (17.4):
//! what `git add --all` would stage, the nested repositories, sizes, the branch, the identity
//! defaults, the ignore sources and the token.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use sha2::{Digest, Sha256};

use super::entries::{Entries, FileEntry, MODE_GITLINK};
use super::identity::{self, IdentityDefaults, Sources};
use super::{Action, Attempt, CallError, Error, Failure, FirstCommitEngine, Preview, Stage, flags};
use crate::git::{Output, StageEnv};

/// The version tag of the token, so a change of its contents never matches an old one.
const TOKEN_VERSION: &str = "briareu-first-commit-token-v1";

/// One line of `git ls-files -s -z`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct IndexLine {
    pub(super) mode: u32,
    pub(super) oid: String,
    pub(super) stage: u8,
    pub(super) path: String,
}

/// What staging everything gave.
#[derive(Debug)]
pub(super) struct Staged {
    pub(super) entries: Vec<FileEntry>,
    pub(super) nested: Vec<String>,
    pub(super) staged: u32,
}

/// The content of the two ignore sources (the global excludes file and `info/exclude`); `None`
/// for a missing file.
pub(super) type IgnoreSources = [Option<Vec<u8>>; 2];

impl FirstCommitEngine {
    /// Runs git, bounded by the git timeout, with any status.
    pub(super) async fn run(
        &self,
        dir: &Path,
        env: &StageEnv,
        args: &[&str],
        input: Option<&[u8]>,
        read_only: bool,
    ) -> Result<Output, CallError> {
        self.bounded(self.cfg.git.run_staged(dir, env, args, input, read_only))
            .await
    }

    /// Like [`Self::run`], requiring exit 0.
    pub(super) async fn run_ok(
        &self,
        dir: &Path,
        env: &StageEnv,
        args: &[&str],
        input: Option<&[u8]>,
        read_only: bool,
    ) -> Result<Output, CallError> {
        let output = self.run(dir, env, args, input, read_only).await?;
        if output.success() {
            Ok(output)
        } else {
            Err(CallError::Git(output.failed()))
        }
    }

    /// The preview of `folder` (canonical): `init` when it has no repository.
    pub(super) async fn preview_at(&self, folder: &Path, init: bool) -> Result<Preview, Error> {
        let attempt = Attempt::create(&self.cfg.data_dir)
            .await
            .map_err(|error| io_failure(Stage::Read, &error))?;
        let result = self.preview_in(&attempt, folder, init).await;
        attempt.finish().await;
        result
    }

    async fn preview_in(
        &self,
        attempt: &Attempt,
        folder: &Path,
        init: bool,
    ) -> Result<Preview, Error> {
        let read = |e: CallError| e.into_error(Stage::Read, false);
        let scratch = attempt.path().join("scratch");
        let (env, brought) = if init {
            // A throwaway repository: the user's config and templates give the same default
            // branch and `info/exclude` as `git init` in the folder would.
            self.run_ok(
                attempt.path(),
                &StageEnv::default(),
                &["init", "-q", "scratch"],
                None,
                false,
            )
            .await
            .map_err(read)?;
            let env = StageEnv {
                git_dir: Some(scratch.join(".git")),
                work_tree: Some(folder.to_owned()),
                ..StageEnv::default()
            };
            (env, Vec::new())
        } else {
            let git_dir = self
                .bounded(self.cfg.git.absolute_git_dir(folder))
                .await
                .map_err(read)?;
            let objects = scratch.join("objects");
            tokio::fs::create_dir_all(&objects)
                .await
                .map_err(|error| io_failure(Stage::Read, &error))?;
            // `git add` runs the folder's clean filters inside the folder's own repository.
            // git-lfs would store each object in `.git/lfs/objects`: its storage goes to the
            // scratch place for the preview. A filter that is any other program (an arbitrary
            // `filter.<name>.clean` command) is the user's own and cannot be redirected: it
            // runs as it would for the user's `git add`, so the "nothing is written in the
            // folder's `.git`" promise of the preview holds for git itself and git-lfs only.
            let env = StageEnv {
                index_file: Some(scratch.join("index")),
                object_dir: Some(objects),
                alternates: Some(git_dir.join("objects")),
                config: vec![(
                    "lfs.storage".to_owned(),
                    scratch.join("lfs").to_string_lossy().into_owned(),
                )],
                ..StageEnv::default()
            };
            (env, self.staged_listing(folder).await.map_err(read)?)
        };
        let staged = self
            .stage_all(folder, &env, &brought, Stage::Read, false)
            .await?;
        let branch = self.branch(folder, &env).await.map_err(read)?;
        let identity = self.identity_defaults(folder, &env).await;
        let ignores = self.ignore_sources(folder, &env).await.map_err(read)?;
        let top_gitignore = top_gitignore_exists(folder).await;
        let folder_empty = folder_is_empty(folder).await;
        let token = token(
            folder,
            init,
            &branch,
            &staged.entries,
            &staged.nested,
            &ignores,
        );
        let (flagged, flagged_omitted) = flags::flag(&staged.entries);
        let entries = Entries::new(staged.entries);
        Ok(Preview {
            token,
            folder: folder.to_owned(),
            action: if init {
                Action::InitAndCommit
            } else {
                Action::Commit
            },
            branch,
            identity,
            files: entries.count(),
            bytes: entries.total_bytes(),
            staged: staged.staged,
            top_gitignore,
            folder_empty,
            nested_repositories: staged.nested,
            flagged,
            flagged_omitted,
            entries: Arc::new(entries),
        })
    }

    /// What the folder's own index holds, as `git ls-files -s -z` prints it (read only).
    pub(super) async fn staged_listing(&self, folder: &Path) -> Result<Vec<u8>, CallError> {
        Ok(self
            .run_ok(
                folder,
                &StageEnv::default(),
                &["ls-files", "-s", "-z"],
                None,
                true,
            )
            .await?
            .stdout)
    }

    /// Stages everything in the index `env` selects (17.3 steps 1 to 4): the entries the user
    /// had staged (`brought`, a listing of the folder's index; none for a plain folder), then
    /// `git add --all`, then the nested repositories git found are taken out again, then the
    /// sizes. Failures are reported at `stage`.
    pub(super) async fn stage_all(
        &self,
        folder: &Path,
        env: &StageEnv,
        brought: &[u8],
        stage: Stage,
        initialized: bool,
    ) -> Result<Staged, Error> {
        let fail = |e: CallError| e.into_error(stage, initialized);
        let brought_lines = parse_listing(brought, stage, initialized)?;
        if !brought.is_empty() {
            self.run_ok(
                folder,
                env,
                &["update-index", "-z", "--index-info"],
                Some(brought),
                false,
            )
            .await
            .map_err(fail)?;
        }
        // The "adding embedded git repository" warnings go to stderr and are expected; an
        // unreadable file fails the command and its output names the file.
        // A nested repository with no commit cannot be added even as a gitlink: git says so,
        // naming it, and it is left out like the others.
        let mut excluded: Vec<String> = Vec::new();
        loop {
            let mut args: Vec<String> = vec!["add".into(), "--all".into()];
            if !excluded.is_empty() {
                args.extend(["--".to_owned(), ".".to_owned()]);
                args.extend(
                    excluded
                        .iter()
                        .map(|path| format!(":(exclude,literal){path}")),
                );
            }
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            let output = self
                .run(folder, env, &args, None, false)
                .await
                .map_err(fail)?;
            if output.success() {
                break;
            }
            let found: Vec<String> = unborn_nested(&output.stderr)
                .into_iter()
                .filter(|path| !excluded.contains(path))
                .collect();
            if found.is_empty() {
                return Err(fail(CallError::Git(output.failed())));
            }
            excluded.extend(found);
        }
        let listed = self
            .run_ok(folder, env, &["ls-files", "-s", "-z"], None, true)
            .await
            .map_err(fail)?;
        let lines = parse_listing(&listed.stdout, stage, initialized)?;
        let brought_gitlinks: HashSet<&str> = brought_lines
            .iter()
            .filter(|line| line.mode == MODE_GITLINK)
            .map(|line| line.path.as_str())
            .collect();
        let mut nested: Vec<String> = excluded;
        nested.extend(
            lines
                .iter()
                .filter(|line| {
                    line.mode == MODE_GITLINK && !brought_gitlinks.contains(line.path.as_str())
                })
                .map(|line| line.path.clone()),
        );
        nested.sort();
        nested.dedup();
        if !nested.is_empty() {
            let mut input = Vec::new();
            for path in &nested {
                input.extend_from_slice(path.as_bytes());
                input.push(0);
            }
            self.run_ok(
                folder,
                env,
                &["update-index", "-z", "--force-remove", "--stdin"],
                Some(&input),
                false,
            )
            .await
            .map_err(fail)?;
        }
        let kept: Vec<IndexLine> = lines
            .into_iter()
            .filter(|line| !nested.contains(&line.path))
            .collect();
        let sizes = self.sizes(folder, env, &kept).await.map_err(fail)?;
        let present: HashSet<&str> = kept.iter().map(|line| line.path.as_str()).collect();
        let staged_count = brought_lines
            .iter()
            .filter(|line| line.stage == 0 && present.contains(line.path.as_str()))
            .count();
        let mut seen = HashSet::new();
        let entries = kept
            .iter()
            .filter(|line| seen.insert(line.path.clone()))
            .map(|line| FileEntry {
                mode: line.mode,
                oid: line.oid.clone(),
                path: line.path.clone(),
                size: if line.mode == MODE_GITLINK {
                    0
                } else {
                    sizes.get(&line.oid).copied().unwrap_or(0)
                },
            })
            .collect();
        Ok(Staged {
            entries,
            nested,
            staged: u32::try_from(staged_count).unwrap_or(u32::MAX),
        })
    }

    /// The size of every blob as git stores it (after clean filters).
    async fn sizes(
        &self,
        folder: &Path,
        env: &StageEnv,
        lines: &[IndexLine],
    ) -> Result<HashMap<String, u64>, CallError> {
        let mut seen = HashSet::new();
        let mut input = String::new();
        for line in lines.iter().filter(|line| line.mode != MODE_GITLINK) {
            if seen.insert(line.oid.as_str()) {
                input.push_str(&line.oid);
                input.push('\n');
            }
        }
        let mut sizes = HashMap::new();
        if input.is_empty() {
            return Ok(sizes);
        }
        let output = self
            .run_ok(
                folder,
                env,
                &["cat-file", "--batch-check=%(objectname) %(objectsize)"],
                Some(input.as_bytes()),
                true,
            )
            .await?;
        for row in String::from_utf8_lossy(&output.stdout).lines() {
            if let Some((oid, size)) = row.split_once(' ')
                && let Ok(size) = size.parse()
            {
                sizes.insert(oid.to_owned(), size);
            }
        }
        Ok(sizes)
    }

    /// The branch `HEAD` names in the staging place (17.3 step 5).
    pub(super) async fn branch(&self, folder: &Path, env: &StageEnv) -> Result<String, CallError> {
        let output = self
            .run_ok(
                folder,
                env,
                &["symbolic-ref", "--short", "HEAD"],
                None,
                true,
            )
            .await?;
        output.line().map_err(CallError::Git)
    }

    async fn config_value(&self, folder: &Path, env: &StageEnv, key: &str) -> Option<String> {
        let output = self
            .run(folder, env, &["config", "--get", key], None, true)
            .await
            .ok()?;
        if output.success() {
            output.line().ok()
        } else {
            None
        }
    }

    /// The identity defaults (rule 70): never git's guessed `user@host`.
    pub(super) async fn identity_defaults(
        &self,
        folder: &Path,
        env: &StageEnv,
    ) -> IdentityDefaults {
        let var = |name: &str| (self.cfg.env)(name);
        identity::defaults(Sources {
            env_name: var("GIT_AUTHOR_NAME"),
            author_name: self.config_value(folder, env, "author.name").await,
            user_name: self.config_value(folder, env, "user.name").await,
            env_email: var("GIT_AUTHOR_EMAIL"),
            author_email: self.config_value(folder, env, "author.email").await,
            user_email: self.config_value(folder, env, "user.email").await,
            email_variable: var("EMAIL"),
        })
    }

    /// The content of `core.excludesFile` (default `$XDG_CONFIG_HOME/git/ignore`) and of
    /// `info/exclude`, for the token.
    pub(super) async fn ignore_sources(
        &self,
        folder: &Path,
        env: &StageEnv,
    ) -> Result<IgnoreSources, CallError> {
        let configured = self
            .run(
                folder,
                env,
                &["config", "--type=path", "--get", "core.excludesFile"],
                None,
                true,
            )
            .await?;
        let configured = if configured.success() {
            configured.line().unwrap_or_default()
        } else {
            String::new()
        };
        let global = if configured.is_empty() {
            let var = |name: &str| (self.cfg.env)(name).filter(|value| !value.is_empty());
            var("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .or_else(|| var("HOME").map(|home| PathBuf::from(home).join(".config")))
                .map(|dir| dir.join("git").join("ignore"))
        } else {
            Some(PathBuf::from(configured))
        };
        let exclude = self
            .run_ok(
                folder,
                env,
                &[
                    "rev-parse",
                    "--path-format=absolute",
                    "--git-path",
                    "info/exclude",
                ],
                None,
                true,
            )
            .await?
            .line()
            .map_err(CallError::Git)?;
        let read = |path: Option<PathBuf>| async move {
            match path {
                Some(path) => tokio::fs::read(path).await.ok(),
                None => None,
            }
        };
        Ok([read(global).await, read(Some(PathBuf::from(exclude))).await])
    }
}

/// The folders git refuses to add because they are repositories with no commit: its error
/// reads `'sub/' does not have a commit checked out`.
fn unborn_nested(stderr: &str) -> Vec<String> {
    stderr
        .lines()
        .filter_map(|line| {
            let rest = line.strip_prefix("error: '")?;
            let (path, _) = rest.split_once("' does not have a commit checked out")?;
            Some(path.trim_end_matches('/').to_owned())
        })
        .collect()
}

/// Parses `git ls-files -s -z`: `<mode> <oid> <stage>\t<path>` records.
pub(super) fn parse_listing(
    bytes: &[u8],
    stage: Stage,
    initialized: bool,
) -> Result<Vec<IndexLine>, Error> {
    let bad = |detail: String| {
        Error::Failed(Failure {
            stage,
            message: detail,
            output: String::new(),
            initialized,
        })
    };
    let mut lines = Vec::new();
    for record in bytes.split(|b| *b == 0).filter(|record| !record.is_empty()) {
        let text = std::str::from_utf8(record)
            .map_err(|_| bad("a path in the folder is not valid UTF-8".to_owned()))?;
        let malformed = || bad(format!("unexpected index entry {text:?}"));
        let (meta, path) = text.split_once('\t').ok_or_else(malformed)?;
        let parts: Vec<&str> = meta.split(' ').collect();
        let [mode, oid, entry_stage] = parts[..] else {
            return Err(malformed());
        };
        lines.push(IndexLine {
            mode: u32::from_str_radix(mode, 8).map_err(|_| malformed())?,
            oid: oid.to_owned(),
            stage: entry_stage.parse().map_err(|_| malformed())?,
            path: path.to_owned(),
        });
    }
    Ok(lines)
}

/// The token: a SHA-256 over what the confirmation must still match (rule 73).
pub(super) fn token(
    folder: &Path,
    init: bool,
    branch: &str,
    entries: &[FileEntry],
    nested: &[String],
    ignores: &IgnoreSources,
) -> String {
    fn put(hasher: &mut Sha256, bytes: &[u8]) {
        hasher.update((bytes.len() as u64).to_le_bytes());
        hasher.update(bytes);
    }
    let mut sorted: Vec<&FileEntry> = entries.iter().collect();
    sorted.sort_by(|a, b| a.path.as_bytes().cmp(b.path.as_bytes()));
    let mut hasher = Sha256::new();
    put(&mut hasher, TOKEN_VERSION.as_bytes());
    put(&mut hasher, folder.as_os_str().as_encoded_bytes());
    put(&mut hasher, &[u8::from(init)]);
    put(&mut hasher, branch.as_bytes());
    for entry in sorted {
        put(&mut hasher, &entry.mode.to_le_bytes());
        put(&mut hasher, entry.oid.as_bytes());
        put(&mut hasher, entry.path.as_bytes());
    }
    let mut nested: Vec<&String> = nested.iter().collect();
    nested.sort();
    put(&mut hasher, b"nested");
    for path in nested {
        put(&mut hasher, path.as_bytes());
    }
    for source in ignores {
        match source {
            Some(content) => {
                put(&mut hasher, b"present");
                put(&mut hasher, content);
            }
            None => put(&mut hasher, b"absent"),
        }
    }
    hex(&hasher.finalize())
}

pub(super) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::new(), |mut out, byte| {
        let _ = write!(out, "{byte:02x}");
        out
    })
}

/// The folder holds nothing but, possibly, `.git`.
/// Whether the folder has a `.gitignore` at its top level, staged or not (a file that ignores
/// itself is not staged but still shapes the commit). `symlink_metadata` does not follow links:
/// a symlink named `.gitignore` counts as existing, even a dangling one, as git itself reads it.
async fn top_gitignore_exists(folder: &Path) -> bool {
    tokio::fs::symlink_metadata(folder.join(".gitignore"))
        .await
        .is_ok()
}

async fn folder_is_empty(folder: &Path) -> bool {
    let Ok(mut dir) = tokio::fs::read_dir(folder).await else {
        return false;
    };
    while let Ok(Some(entry)) = dir.next_entry().await {
        if entry.file_name() != ".git" {
            return false;
        }
    }
    true
}

/// A failure of the data dir or the folder itself (not of git).
pub(super) fn io_failure(stage: Stage, error: &std::io::Error) -> Error {
    Error::Failed(Failure {
        stage,
        message: error.to_string(),
        output: String::new(),
        initialized: false,
    })
}
