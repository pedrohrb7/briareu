//! Manual orchestrations: a worker's worktree as it is on disk is the agent's side (rule 18).

use std::path::{Path, PathBuf};

use super::{Scene, applied, outcome_of, run};
use crate::apply::{Agent, ApplyBlocker, ApplyError, ConflictKind, Target};
use crate::log::{ApplyChange, FileOutcome};
use crate::store::rows::ApplyMode;
use crate::support::repo::git_output;

/// A worker worktree on its own branch, cut from the scene's base.
fn worker(s: &Scene, name: &str) -> PathBuf {
    let path = s.data.path().join(format!("worktrees/{name}"));
    s.repo.git(&[
        "worktree",
        "add",
        "-q",
        "-b",
        name,
        path.to_str().unwrap(),
        &s.base,
    ]);
    path
}

fn target(s: &Scene, worktree: &Path) -> Target {
    Target {
        folder: s.path().to_path_buf(),
        base: s.base.clone(),
        agent: Agent::Worktree {
            path: worktree.to_path_buf(),
        },
        marker_label: super::LABEL.to_owned(),
    }
}

#[tokio::test]
async fn a_worktree_with_uncommitted_leftovers_is_included_and_flagged() {
    let s = Scene::new(&[("a.txt", "one\n"), ("b.txt", "b\n")]);
    let wt = worker(&s, "w1");
    std::fs::write(wt.join("a.txt"), "two\n").unwrap();
    std::fs::write(wt.join("untracked.txt"), "new\n").unwrap();
    std::fs::remove_file(wt.join("b.txt")).unwrap();
    let (engine, target) = (s.engine(), target(&s, &wt));
    let preview = engine.prepare(&target).await.unwrap().preview;
    assert!(preview.included_uncommitted);
    let changes: Vec<(&str, ApplyChange)> = preview
        .files
        .iter()
        .map(|f| (f.path.as_str(), f.change))
        .collect();
    assert_eq!(
        changes,
        vec![
            ("a.txt", ApplyChange::Modified),
            ("b.txt", ApplyChange::Deleted),
            ("untracked.txt", ApplyChange::Added),
        ]
    );
    let (outcome, slot) = run(&s, &engine, &target, ApplyMode::Clean).await;
    applied(outcome);
    assert_eq!(s.read("a.txt"), "two\n");
    assert_eq!(s.read("untracked.txt"), "new\n");
    assert!(!s.exists("b.txt"));
    engine.undo(&slot.dir).await.unwrap();
    assert_eq!(s.read("a.txt"), "one\n");
    assert!(!s.exists("untracked.txt"));
}

#[tokio::test]
async fn a_committed_worktree_is_not_flagged() {
    let s = Scene::new(&[("a.txt", "one\n")]);
    let wt = worker(&s, "w1");
    std::fs::write(wt.join("a.txt"), "two\n").unwrap();
    let out = git_output(&wt, &["add", "--all"], None);
    assert!(out.status.success());
    let out = git_output(
        &wt,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-q",
            "--no-verify",
            "-m",
            "work",
        ],
        None,
    );
    assert!(out.status.success());
    let preview = s.engine().prepare(&target(&s, &wt)).await.unwrap().preview;
    assert!(!preview.included_uncommitted);
    assert_eq!(preview.files.len(), 1);
}

#[tokio::test]
async fn two_workers_touching_one_file_combine_like_user_edits() {
    let s = Scene::new(&[("a.txt", "1\n2\n3\n4\n5\n6\n7\n")]);
    let (w1, w2) = (worker(&s, "w1"), worker(&s, "w2"));
    std::fs::write(w1.join("a.txt"), "A\n2\n3\n4\n5\n6\n7\n").unwrap();
    std::fs::write(w2.join("a.txt"), "1\n2\n3\n4\n5\n6\nB\n").unwrap();
    let engine = s.engine();
    applied(run(&s, &engine, &target(&s, &w1), ApplyMode::Clean).await.0);
    let (second, _) = run(&s, &engine, &target(&s, &w2), ApplyMode::Clean).await;
    let files = applied(second);
    assert_eq!(outcome_of(&files, "a.txt").outcome, FileOutcome::Combined);
    assert_eq!(s.read("a.txt"), "A\n2\n3\n4\n5\n6\nB\n");
}

#[tokio::test]
async fn two_workers_on_the_same_lines_conflict() {
    let s = Scene::new(&[("a.txt", "1\n2\n3\n")]);
    let (w1, w2) = (worker(&s, "w1"), worker(&s, "w2"));
    std::fs::write(w1.join("a.txt"), "1\nfirst\n3\n").unwrap();
    std::fs::write(w2.join("a.txt"), "1\nsecond\n3\n").unwrap();
    let engine = s.engine();
    applied(run(&s, &engine, &target(&s, &w1), ApplyMode::Clean).await.0);
    let preview = engine.prepare(&target(&s, &w2)).await.unwrap().preview;
    assert_eq!(preview.conflicts.len(), 1);
    assert_eq!(preview.conflicts[0].kind, ConflictKind::SameLines);
}

#[tokio::test]
async fn a_missing_worktree_is_a_blocker() {
    let s = Scene::new(&[("a.txt", "one\n")]);
    let gone = s.data.path().join("worktrees/gone");
    let error = s.engine().prepare(&target(&s, &gone)).await.unwrap_err();
    assert!(matches!(
        error,
        ApplyError::Blocked(ApplyBlocker::ResultUnavailable)
    ));
}

#[tokio::test]
async fn a_worker_branch_tip_applies_when_the_worktree_is_gone() {
    let s = Scene::new(&[("a.txt", "one\n")]);
    let tip = s.agent("w9", "main", |r| r.write("a.txt", b"two\n"));
    let engine = s.engine();
    applied(run(&s, &engine, &s.target(&tip), ApplyMode::Clean).await.0);
    assert_eq!(s.read("a.txt"), "two\n");
}
