//! The user's hooks and signing apply to the commit (rule 66), and the commit survives them
//! (Design 17.4, steps 9 and 10). Hooks are shell scripts, so these cases are Unix only.
#![cfg(unix)]

use std::sync::Arc;
use std::time::Duration;

use super::commit::{commit_ok, preview, request};
use super::{World, hook, write};
use crate::first_commit::{Check, CommitOutcome, Error, FirstCommitEngine, Stage};

fn no_commit(world: &World, folder: &std::path::Path) -> bool {
    !world
        .git_status(folder, &["rev-parse", "--verify", "--quiet", "HEAD"])
        .status
        .success()
}

/// A template folder whose `hooks/<name>` every `git init` copies into the new repository.
fn template_with_hook(world: &World, name: &str, script: &str) {
    use std::os::unix::fs::PermissionsExt;

    let hooks = world.folder("template").join("hooks");
    std::fs::create_dir_all(&hooks).expect("template hooks");
    let path = hooks.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).expect("hook");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("mode");
    world.config(
        "init.templateDir",
        world.folder("template").to_str().expect("utf-8"),
    );
}

#[tokio::test]
async fn a_failing_pre_commit_hook_gives_no_commit_and_keeps_git_after_a_fresh_init() {
    let world = World::new();
    template_with_hook(
        &world,
        "pre-commit",
        "echo 'lint failed: fix it' >&2\nexit 1",
    );
    let folder = world.folder("plain");
    write(&folder, "a.txt", "a\n");
    let engine = world.engine();
    let preview = preview(&engine, &folder).await;
    let err = engine
        .commit(&request(&preview))
        .await
        .expect_err("hook fails");
    let Error::Failed(failure) = err else {
        panic!("{err:?}");
    };
    assert_eq!(failure.stage, Stage::Commit);
    assert!(failure.initialized);
    assert!(
        failure.output.contains("lint failed: fix it"),
        "{}",
        failure.output
    );

    assert!(
        folder.join(".git").exists(),
        ".git must stay after a fresh init"
    );
    assert!(no_commit(&world, &folder));
    assert!(!folder.join(".git/index").exists(), "the index was written");
    assert_eq!(world.attempts_left(), 0);
    // The next attempt finds a repository with no commits and does not run `git init`.
    let check = engine.check(&folder).await.expect("check");
    assert_eq!(
        check,
        Check::Offered {
            folder: folder.clone(),
            init: false
        }
    );
}

#[tokio::test]
async fn a_failing_hook_leaves_the_users_index_as_it_was() {
    let world = World::new();
    let folder = world.folder("unborn");
    world.git(&folder, &["init", "-q"]);
    write(&folder, "staged.txt", "staged\n");
    write(&folder, "other.txt", "other\n");
    world.git(&folder, &["add", "staged.txt"]);
    hook(&folder, "pre-commit", "exit 1");
    let index_before = std::fs::read(folder.join(".git/index")).expect("index");
    let engine = world.engine();
    let preview = preview(&engine, &folder).await;
    let err = engine
        .commit(&request(&preview))
        .await
        .expect_err("hook fails");
    assert!(
        matches!(err, Error::Failed(ref f) if f.stage == Stage::Commit),
        "{err:?}"
    );
    assert_eq!(
        std::fs::read(folder.join(".git/index")).expect("index"),
        index_before
    );
    assert!(no_commit(&world, &folder));
}

#[tokio::test]
async fn a_hook_that_stages_a_new_file_gets_the_commit_removed() {
    let world = World::new();
    let folder = world.folder("unborn");
    world.git(&folder, &["init", "-q"]);
    write(&folder, "a.txt", "a\n");
    hook(
        &folder,
        "pre-commit",
        "echo extra > extra.txt\ngit add extra.txt",
    );
    let engine = world.engine();
    let preview = preview(&engine, &folder).await;
    let err = engine
        .commit(&request(&preview))
        .await
        .expect_err("hook changed files");
    let Error::Failed(failure) = err else {
        panic!("{err:?}");
    };
    assert_eq!(failure.stage, Stage::HookChangedFiles);
    assert!(failure.message.contains("hook"), "{}", failure.message);
    assert!(
        no_commit(&world, &folder),
        "Briareu's commit must be removed"
    );
    assert_eq!(world.attempts_left(), 0);
}

#[tokio::test]
async fn a_commit_msg_hooks_added_line_is_kept() {
    let world = World::new();
    let folder = world.folder("unborn");
    world.git(&folder, &["init", "-q"]);
    write(&folder, "a.txt", "a\n");
    hook(&folder, "commit-msg", "echo 'Reviewed-by: hook' >> \"$1\"");
    let engine = world.engine();
    let preview = preview(&engine, &folder).await;
    commit_ok(&engine, &request(&preview)).await;
    let message = world.git(&folder, &["log", "-1", "--format=%B"]);
    assert!(message.starts_with("Initial commit"), "{message}");
    assert!(message.contains("Reviewed-by: hook"), "{message}");
}

#[tokio::test]
async fn the_hooks_run_in_the_folder_with_the_private_index() {
    let world = World::new();
    let folder = world.folder("unborn");
    world.git(&folder, &["init", "-q"]);
    write(&folder, "a.txt", "a\n");
    let marker = world.folder("signals").join("seen");
    hook(
        &folder,
        "pre-commit",
        &format!(
            "pwd > '{0}'\necho \"$GIT_INDEX_FILE\" >> '{0}'",
            marker.display()
        ),
    );
    let engine = world.engine();
    let preview = preview(&engine, &folder).await;
    commit_ok(&engine, &request(&preview)).await;
    let seen = std::fs::read_to_string(&marker).expect("the hook ran");
    let mut lines = seen.lines();
    assert_eq!(
        std::path::Path::new(lines.next().expect("cwd"))
            .canonicalize()
            .expect("cwd"),
        folder
    );
    assert!(
        lines.next().expect("index").contains("first-commit"),
        "{seen}"
    );
}

#[tokio::test]
async fn signing_that_fails_gives_gits_output_and_no_commit() {
    let world = World::new();
    world.config("commit.gpgsign", "true");
    world.config("gpg.program", "false");
    let folder = world.folder("unborn");
    world.git(&folder, &["init", "-q"]);
    write(&folder, "a.txt", "a\n");
    let engine = world.engine();
    let preview = preview(&engine, &folder).await;
    let err = engine
        .commit(&request(&preview))
        .await
        .expect_err("signing fails");
    let Error::Failed(failure) = err else {
        panic!("{err:?}");
    };
    assert_eq!(failure.stage, Stage::Commit);
    assert!(!failure.output.is_empty());
    assert!(no_commit(&world, &folder));
}

#[tokio::test]
async fn a_hook_that_waits_while_someone_commits_leaves_their_commit_in_place() {
    let world = World::new();
    let folder = world.folder("unborn");
    world.git(&folder, &["init", "-q"]);
    write(&folder, "a.txt", "a\n");
    let signals = world.folder("signals");
    hook(
        &folder,
        "pre-commit",
        &format!(
            "touch '{0}/started'\ni=0\nwhile [ ! -f '{0}/go' ] && [ $i -lt 300 ]; do sleep 0.1; i=$((i+1)); done",
            signals.display()
        ),
    );
    let engine = Arc::new(world.engine());
    let preview = preview(&engine, &folder).await;
    let task = {
        let engine = Arc::clone(&engine);
        let request = request(&preview);
        tokio::spawn(async move { engine.commit(&request).await })
    };
    for _ in 0..300 {
        if signals.join("started").exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(signals.join("started").exists(), "the hook never started");
    let theirs = world.user_commit(&folder, "theirs");
    std::fs::write(signals.join("go"), "").expect("signal");
    let outcome = task.await.expect("task").expect("outcome");
    let CommitOutcome::AlreadyHasCommit { head_commit, .. } = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(head_commit, theirs);
    assert_eq!(world.git(&folder, &["rev-parse", "HEAD"]).trim(), theirs);
    assert_eq!(
        world.git(&folder, &["rev-list", "--count", "HEAD"]).trim(),
        "1"
    );
    assert_eq!(world.attempts_left(), 0);
}

fn process_alive(pid: &str) -> bool {
    let out = std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", pid])
        .output()
        .expect("ps runs");
    let stat = String::from_utf8_lossy(&out.stdout);
    let stat = stat.trim();
    !stat.is_empty() && !stat.starts_with('Z')
}

#[tokio::test]
async fn at_the_timeout_the_hooks_process_group_is_killed_and_nothing_is_committed() {
    let world = World::new();
    let folder = world.folder("unborn");
    world.git(&folder, &["init", "-q"]);
    write(&folder, "a.txt", "a\n");
    let pid_file = world.folder("signals").join("pid");
    hook(
        &folder,
        "pre-commit",
        &format!("sleep 300 &\necho $! > '{}'\nwait", pid_file.display()),
    );
    let engine = FirstCommitEngine::new(world.config_with(&[], Duration::from_secs(2)));
    let preview = preview(&engine, &folder).await;
    let started = std::time::Instant::now();
    let err = engine
        .commit(&request(&preview))
        .await
        .expect_err("times out");
    assert!(started.elapsed() < Duration::from_secs(60));
    let Error::Failed(failure) = err else {
        panic!("{err:?}");
    };
    assert_eq!(failure.stage, Stage::Commit);
    assert!(failure.message.contains("stopped"), "{}", failure.message);
    assert!(no_commit(&world, &folder));
    let pid = std::fs::read_to_string(&pid_file).expect("the hook ran");
    let mut alive = true;
    for _ in 0..50 {
        alive = process_alive(pid.trim());
        if !alive {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(!alive, "the hook's child outlived the commit");
    assert_eq!(world.attempts_left(), 0);
}

/// The commit exists when the post-commit hook hangs: the timeout kills it, `commit_first`
/// reports a timeout, and the commit is still Briareu's.
#[tokio::test]
async fn a_post_commit_hook_that_times_out_leaves_a_commit_that_is_verified_and_completed() {
    let world = World::new();
    let folder = world.folder("unborn");
    world.git(&folder, &["init", "-q"]);
    write(&folder, "a.txt", "a\n");
    hook(&folder, "post-commit", "sleep 300");
    let engine = FirstCommitEngine::new(world.config_with(&[], Duration::from_secs(2)));
    let preview = preview(&engine, &folder).await;
    let made = commit_ok(&engine, &request(&preview)).await;
    assert_eq!(made.files, 1);
    assert_eq!(
        world.git(&folder, &["rev-parse", "HEAD"]).trim(),
        made.commit
    );
    assert_eq!(
        world.git(&folder, &["rev-list", "--count", "HEAD"]).trim(),
        "1"
    );
    // The index is installed: the folder is clean.
    assert_eq!(world.git(&folder, &["status", "--porcelain"]), "");
    assert_eq!(world.attempts_left(), 0);
}

/// A post-commit hook that amends the commit with another file and then hangs: Briareu's own
/// commit, with the wrong tree, is removed like any hook-changed-files case.
#[tokio::test]
async fn a_post_commit_hook_that_changes_the_files_and_times_out_gets_the_commit_removed() {
    let world = World::new();
    let folder = world.folder("unborn");
    world.git(&folder, &["init", "-q"]);
    write(&folder, "a.txt", "a\n");
    let marker = world.folder("signals").join("amended");
    hook(
        &folder,
        "post-commit",
        &format!(
            "[ -f '{0}' ] && exit 0\ntouch '{0}'\necho extra > extra.txt\ngit add extra.txt\ngit commit --amend --no-verify -q -C HEAD\nsleep 300",
            marker.display()
        ),
    );
    let engine = FirstCommitEngine::new(world.config_with(&[], Duration::from_secs(3)));
    let preview = preview(&engine, &folder).await;
    let err = engine
        .commit(&request(&preview))
        .await
        .expect_err("the files changed");
    let Error::Failed(failure) = err else {
        panic!("{err:?}");
    };
    assert_eq!(failure.stage, Stage::HookChangedFiles);
    assert!(
        no_commit(&world, &folder),
        "Briareu's commit must be removed"
    );
    assert_eq!(world.attempts_left(), 0);
}

#[tokio::test]
async fn an_unborn_head_outside_refs_heads_is_rolled_back_by_its_full_name() {
    let world = World::new();
    let folder = world.folder("unborn");
    world.git(&folder, &["init", "-q"]);
    world.git(&folder, &["symbolic-ref", "HEAD", "refs/custom/main"]);
    write(&folder, "a.txt", "a\n");
    hook(
        &folder,
        "pre-commit",
        "echo extra > extra.txt\ngit add extra.txt",
    );
    let engine = world.engine();
    let preview = preview(&engine, &folder).await;
    let err = engine
        .commit(&request(&preview))
        .await
        .expect_err("hook changed files");
    let Error::Failed(failure) = err else {
        panic!("{err:?}");
    };
    assert_eq!(failure.stage, Stage::HookChangedFiles);
    assert!(no_commit(&world, &folder));
    assert!(
        !world
            .git_status(
                &folder,
                &["rev-parse", "--verify", "--quiet", "refs/custom/main"]
            )
            .status
            .success()
    );
}

#[tokio::test]
async fn the_commit_runs_in_the_users_locale_not_in_c() {
    let world = World::new();
    let folder = world.folder("unborn");
    world.git(&folder, &["init", "-q"]);
    write(&folder, "a.txt", "a\n");
    let seen = world.folder("signals").join("locale");
    hook(
        &folder,
        "pre-commit",
        &format!("echo \"${{LC_ALL-unset}}\" > '{}'", seen.display()),
    );
    let engine = world.engine();
    let preview = preview(&engine, &folder).await;
    commit_ok(&engine, &request(&preview)).await;
    let inherited = std::env::var("LC_ALL").unwrap_or_else(|_| "unset".to_owned());
    assert_eq!(
        std::fs::read_to_string(&seen).expect("the hook ran").trim(),
        inherited
    );
}
