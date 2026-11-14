//! Undo (rules 12 to 14): what is restored and what is left, and why.

use super::{Scene, applied, run};
use crate::apply::Engine;
use crate::log::UndoLeftReason;
use crate::store::rows::ApplyMode;

async fn applied_scene() -> (Scene, Engine, crate::apply::SnapshotSlot) {
    let s = Scene::new(&[("a.txt", "a0\n"), ("b.txt", "b0\n"), ("keep.txt", "k0\n")]);
    let tip = s.agent("agent", "main", |r| {
        r.write("a.txt", b"a1\n");
        r.write("b.txt", b"b1\n");
    });
    let engine = s.engine();
    let (outcome, slot) = run(&s, &engine, &s.target(&tip), ApplyMode::Clean).await;
    applied(outcome);
    (s, engine, slot)
}

#[tokio::test]
async fn undo_restores_the_touched_files_and_only_those() {
    let (s, engine, slot) = applied_scene().await;
    // The user's unrelated edits, before and after the apply, are never read or written.
    s.repo.write("keep.txt", b"edited after\n");
    let report = engine.undo(&slot.dir).await.unwrap();
    assert_eq!(report.restored, vec!["a.txt", "b.txt"]);
    assert!(report.left.is_empty());
    assert_eq!(s.read("a.txt"), "a0\n");
    assert_eq!(s.read("keep.txt"), "edited after\n");
}

#[tokio::test]
async fn undo_after_an_edit_leaves_that_file_as_changed_after() {
    let (s, engine, slot) = applied_scene().await;
    s.repo.write("a.txt", b"my own change\n");
    let report = engine.undo(&slot.dir).await.unwrap();
    assert_eq!(report.restored, vec!["b.txt"]);
    assert_eq!(report.left.len(), 1);
    assert_eq!(report.left[0].path, "a.txt");
    assert_eq!(report.left[0].reason, UndoLeftReason::ChangedAfter);
    assert_eq!(s.read("a.txt"), "my own change\n");
    assert_eq!(s.read("b.txt"), "b0\n");
}

#[tokio::test]
async fn undo_after_the_user_committed_leaves_the_file_as_committed() {
    let (s, engine, slot) = applied_scene().await;
    s.repo.git(&["add", "a.txt"]);
    s.repo.git(&[
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@t",
        "commit",
        "-q",
        "--no-verify",
        "-m",
        "user committed the applied work",
    ]);
    let report = engine.undo(&slot.dir).await.unwrap();
    assert_eq!(report.restored, vec!["b.txt"]);
    assert_eq!(report.left.len(), 1);
    assert_eq!(report.left[0].path, "a.txt");
    assert_eq!(report.left[0].reason, UndoLeftReason::Committed);
    assert_eq!(s.read("a.txt"), "a1\n");
}

#[tokio::test]
async fn undo_after_staging_leaves_the_file_as_staged() {
    let (s, engine, slot) = applied_scene().await;
    s.repo.git(&["add", "a.txt"]);
    let report = engine.undo(&slot.dir).await.unwrap();
    assert_eq!(report.restored, vec!["b.txt"]);
    assert_eq!(report.left.len(), 1);
    assert_eq!(report.left[0].reason, UndoLeftReason::Staged);
    assert_eq!(s.read("a.txt"), "a1\n");
    let staged = s.repo.git(&["diff", "--cached", "--name-only"]);
    assert_eq!(staged.trim(), "a.txt", "the user's index is untouched");
}

#[tokio::test]
async fn undo_is_idempotent() {
    let (s, engine, slot) = applied_scene().await;
    let first = engine.undo(&slot.dir).await.unwrap();
    assert_eq!(first.restored.len(), 2);
    // A second run finds every path already back and reports what the first restored.
    let second = engine.undo(&slot.dir).await.unwrap();
    assert!(second.left.is_empty());
    assert_eq!(s.read("a.txt"), "a0\n");
    assert_eq!(s.read("b.txt"), "b0\n");
}

#[tokio::test]
async fn undo_of_a_deletion_by_the_user_who_removed_the_file_after() {
    let (s, engine, slot) = applied_scene().await;
    s.remove("a.txt");
    let report = engine.undo(&slot.dir).await.unwrap();
    assert_eq!(report.left[0].path, "a.txt");
    assert_eq!(report.left[0].reason, UndoLeftReason::ChangedAfter);
    assert!(!s.exists("a.txt"));
}

#[tokio::test]
async fn pruning_the_snapshot_keeps_the_manifest() {
    let (_s, engine, slot) = applied_scene().await;
    engine.undo(&slot.dir).await.unwrap();
    crate::apply::snapshot::prune(&slot.dir).unwrap();
    assert!(!slot.dir.join("before").exists());
    assert!(slot.dir.join("manifest.json").exists());
}
