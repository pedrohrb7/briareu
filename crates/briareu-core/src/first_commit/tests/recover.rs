//! Crash recovery (Design 17.5): a fault point stops the commit as a crash would, then
//! `recover` runs on a fresh engine.

use super::commit::{preview, request};
use super::{World, write};
use crate::first_commit::{Error, Fault, FirstCommitEngine};

const INJECTED: &str = "injected fault";

fn no_commit(world: &World, folder: &std::path::Path) -> bool {
    !world
        .git_status(folder, &["rev-parse", "--verify", "--quiet", "HEAD"])
        .status
        .success()
}

/// Commits at `fault` in a plain folder and returns the folder; the attempt is left behind.
async fn crashed(world: &World, fault: Fault) -> std::path::PathBuf {
    let folder = world.folder("plain");
    write(&folder, "README.md", "hello\n");
    write(&folder, "src/main.rs", "fn main() {}\n");
    let engine = FirstCommitEngine::new(world.config_with(&[], std::time::Duration::from_secs(60)))
        .with_fault(fault);
    let preview = preview(&engine, &folder).await;
    let err = engine
        .commit(&request(&preview))
        .await
        .expect_err("the fault point stops the commit");
    assert!(
        matches!(&err, Error::GitUnavailable(message) if message == INJECTED),
        "{err:?}"
    );
    assert_eq!(
        world.attempts_left(),
        1,
        "a crash leaves the attempt folder"
    );
    folder
}

#[tokio::test]
async fn a_crash_after_init_or_after_staging_leaves_no_commit() {
    for fault in [Fault::Init, Fault::Staging] {
        let world = World::new();
        let folder = crashed(&world, fault).await;
        let recovery = world.engine().recover().await;
        assert!(recovery.completed.is_empty(), "{fault:?}");
        assert_eq!(recovery.left_alone, 0, "{fault:?}");
        assert!(no_commit(&world, &folder), "{fault:?}");
        assert!(
            folder.join(".git").exists(),
            "{fault:?}: .git stays after init"
        );
        assert_eq!(world.attempts_left(), 0, "{fault:?}");
    }
}

#[tokio::test]
async fn a_crash_after_the_commit_installs_the_index_and_reports_the_commit() {
    let world = World::new();
    let folder = crashed(&world, Fault::Commit).await;
    // The commit exists but the index is not installed: git sees everything as staged-for-delete.
    assert_ne!(world.git(&folder, &["status", "--porcelain"]), "");
    let recovery = world.engine().recover().await;
    assert_eq!(recovery.completed.len(), 1);
    let done = &recovery.completed[0];
    assert_eq!(done.folder, folder);
    assert_eq!(
        done.made.commit,
        world.git(&folder, &["rev-parse", "HEAD"]).trim()
    );
    assert_eq!(done.made.branch, "main");
    assert_eq!(done.made.files, 2);
    assert_eq!(world.git(&folder, &["status", "--porcelain"]), "");
    assert_eq!(world.attempts_left(), 0);
}

#[tokio::test]
async fn a_crash_after_the_index_reports_the_commit_without_touching_the_index() {
    let world = World::new();
    let folder = crashed(&world, Fault::Index).await;
    assert_eq!(world.git(&folder, &["status", "--porcelain"]), "");
    let index = std::fs::read(folder.join(".git/index")).expect("index");
    let recovery = world.engine().recover().await;
    assert_eq!(recovery.completed.len(), 1);
    assert_eq!(
        std::fs::read(folder.join(".git/index")).expect("index"),
        index
    );
    assert_eq!(world.attempts_left(), 0);
}

#[tokio::test]
async fn a_commit_with_a_parent_or_a_gone_folder_is_left_as_it_is() {
    let world = World::new();
    let folder = crashed(&world, Fault::Commit).await;
    let theirs = world.user_commit(&folder, "on top");
    let recovery = world.engine().recover().await;
    assert!(recovery.completed.is_empty());
    assert_eq!(recovery.left_alone, 1);
    assert_eq!(world.git(&folder, &["rev-parse", "HEAD"]).trim(), theirs);
    assert_eq!(
        world.git(&folder, &["rev-list", "--count", "HEAD"]).trim(),
        "2"
    );
    assert_eq!(world.attempts_left(), 0);

    let gone_world = World::new();
    let gone = crashed(&gone_world, Fault::Commit).await;
    std::fs::remove_dir_all(&gone).expect("remove the folder");
    let recovery = gone_world.engine().recover().await;
    assert!(recovery.completed.is_empty());
    assert_eq!(recovery.left_alone, 1);
    assert_eq!(gone_world.attempts_left(), 0);
}

#[tokio::test]
async fn a_previews_leftover_without_a_journal_is_deleted() {
    let world = World::new();
    let leftover = world
        .data
        .join("first-commit")
        .join("deadbeef")
        .join("scratch");
    std::fs::create_dir_all(&leftover).expect("leftover");
    let recovery = world.engine().recover().await;
    assert!(recovery.completed.is_empty());
    assert_eq!(recovery.left_alone, 0);
    assert_eq!(world.attempts_left(), 0);
}

#[tokio::test]
async fn recovery_with_nothing_to_recover_does_nothing() {
    let world = World::new();
    let recovery = world.engine().recover().await;
    assert!(recovery.completed.is_empty());
    assert_eq!(recovery.left_alone, 0);
}

#[tokio::test]
async fn a_commit_is_claimed_only_when_the_journal_reached_the_committing_state() {
    // The commit matches the journal's tree, but the journal says the commit never started.
    let world = World::new();
    let folder = crashed(&world, Fault::Commit).await;
    let attempt = std::fs::read_dir(world.data.join("first-commit"))
        .expect("attempts")
        .next()
        .expect("one attempt")
        .expect("entry")
        .path();
    let journal = attempt.join("journal.json");
    let text = std::fs::read_to_string(&journal).expect("journal");
    assert!(text.contains("\"committing\""), "{text}");
    std::fs::write(&journal, text.replace("\"committing\"", "\"initialized\"")).expect("edit");
    let head = world.git(&folder, &["rev-parse", "HEAD"]);
    let recovery = world.engine().recover().await;
    assert!(recovery.completed.is_empty());
    assert_eq!(recovery.left_alone, 1);
    assert_eq!(world.git(&folder, &["rev-parse", "HEAD"]), head);
    assert_ne!(
        world.git(&folder, &["status", "--porcelain"]),
        "",
        "the index was not installed"
    );
    assert_eq!(world.attempts_left(), 0);
}

/// A dropped future (the app quits, a cancel) keeps the attempt once the commit started, so the
/// recovery completes the commit the post-commit hook let through.
#[cfg(unix)]
#[tokio::test]
async fn a_dropped_commit_keeps_its_attempt_and_is_recovered_like_a_crash() {
    use super::hook;

    let world = World::new();
    let folder = world.folder("unborn");
    world.git(&folder, &["init", "-q"]);
    write(&folder, "a.txt", "a\n");
    let started = world.folder("signals").join("started");
    hook(
        &folder,
        "post-commit",
        &format!("touch '{}'\nsleep 300", started.display()),
    );
    let engine = std::sync::Arc::new(world.engine());
    let preview = preview(&engine, &folder).await;
    let task = {
        let engine = std::sync::Arc::clone(&engine);
        let request = request(&preview);
        tokio::spawn(async move { engine.commit(&request).await })
    };
    for _ in 0..300 {
        if started.exists() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert!(started.exists(), "the hook never started");
    task.abort();
    assert!(task.await.expect_err("aborted").is_cancelled());
    assert_eq!(world.attempts_left(), 1, "the attempt must stay");
    let recovery = world.engine().recover().await;
    assert_eq!(recovery.completed.len(), 1);
    assert_eq!(
        recovery.completed[0].made.commit,
        world.git(&folder, &["rev-parse", "HEAD"]).trim()
    );
    assert_eq!(world.git(&folder, &["status", "--porcelain"]), "");
    assert_eq!(world.attempts_left(), 0);
}

/// Before the commit started, a drop still cleans up.
#[tokio::test]
async fn a_dropped_attempt_before_the_commit_is_removed() {
    let world = World::new();
    let attempt = crate::first_commit::Attempt::create(&world.data)
        .await
        .expect("attempt");
    assert_eq!(world.attempts_left(), 1);
    drop(attempt);
    assert_eq!(world.attempts_left(), 0);
}
