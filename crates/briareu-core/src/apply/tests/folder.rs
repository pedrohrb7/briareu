//! Clean applies, the folder's state around them, and the refusals.

use super::{Scene, applied, outcome_of, run};
use crate::apply::{Agent, ApplyBlocker, ApplyError, CommitOutcome, Target};
use crate::git::Git;
use crate::log::{ApplyChange, FileOutcome};
use crate::store::rows::ApplyMode;
use crate::support::repo::git_output;

#[tokio::test]
async fn agent_edits_with_a_clean_folder_are_written_and_undone() {
    let s = Scene::new(&[("a.txt", "one\n"), ("gone.txt", "x\n"), ("keep.txt", "k\n")]);
    let tip = s.agent("agent", "main", |r| {
        r.write("a.txt", b"two\n");
        r.write("dir/new.txt", b"n\n");
        std::fs::remove_file(r.path().join("gone.txt")).unwrap();
    });
    let before = s.tree();
    let fingerprint = s.fingerprint();
    let (engine, target) = (s.engine(), s.target(&tip));

    let preview = engine.prepare(&target).await.unwrap().preview;
    assert!(preview.conflicts.is_empty());
    let changes: Vec<(&str, ApplyChange)> = preview
        .files
        .iter()
        .map(|f| (f.path.as_str(), f.change))
        .collect();
    assert_eq!(
        changes,
        vec![
            ("a.txt", ApplyChange::Modified),
            ("dir/new.txt", ApplyChange::Added),
            ("gone.txt", ApplyChange::Deleted),
        ]
    );
    assert_eq!(s.tree(), before, "preview writes nothing");

    let (outcome, slot) = run(&s, &engine, &target, ApplyMode::Clean).await;
    let files = applied(outcome);
    assert!(files.iter().all(|f| f.outcome == FileOutcome::Written));
    assert_eq!(s.read("a.txt"), "two\n");
    assert_eq!(s.read("dir/new.txt"), "n\n");
    assert!(!s.exists("gone.txt"));
    assert_eq!(s.read("keep.txt"), "k\n");
    assert_eq!(
        s.fingerprint(),
        fingerprint,
        "no commit, ref, index entry, stash or object"
    );
    let status = s.repo.git(&["status", "--porcelain"]);
    assert!(
        status.contains(" M a.txt") && status.contains(" D gone.txt"),
        "{status}"
    );

    let report = engine.undo(&slot.dir).await.unwrap();
    assert_eq!(report.restored, vec!["a.txt", "dir/new.txt", "gone.txt"]);
    assert!(report.left.is_empty());
    assert_eq!(s.tree(), before);
    assert!(!s.exists("dir"), "the directory the apply created is gone");
    assert_eq!(s.fingerprint(), fingerprint);
}

#[tokio::test]
async fn the_token_changes_only_with_what_the_preview_depends_on() {
    let s = Scene::new(&[("a.txt", "one\n"), ("other.txt", "o\n")]);
    let tip = s.agent("agent", "main", |r| r.write("a.txt", b"two\n"));
    let (engine, target) = (s.engine(), s.target(&tip));
    let first = engine.prepare(&target).await.unwrap().preview.token;
    assert_eq!(engine.prepare(&target).await.unwrap().preview.token, first);
    s.repo.write("other.txt", b"edited elsewhere\n");
    s.repo.write("brand-new.txt", b"x\n");
    assert_eq!(
        engine.prepare(&target).await.unwrap().preview.token,
        first,
        "edits to files the agent did not touch keep the token"
    );
    s.repo.write("a.txt", b"user edit\n");
    assert_ne!(engine.prepare(&target).await.unwrap().preview.token, first);
}

#[tokio::test]
async fn an_edit_between_preview_and_apply_returns_changed() {
    let s = Scene::new(&[("a.txt", "a\nb\nc\n")]);
    let tip = s.agent("agent", "main", |r| r.write("a.txt", b"A\nb\nc\n"));
    let (engine, target) = (s.engine(), s.target(&tip));
    let preview = engine.prepare(&target).await.unwrap().preview;
    s.repo.write("a.txt", b"a\nb\nC\n");
    let slot = s.slot();
    let outcome = engine
        .commit(&target, &preview.token, ApplyMode::Clean, &slot)
        .await
        .unwrap();
    let CommitOutcome::Changed(new) = outcome else {
        panic!("expected changed");
    };
    assert_ne!(new.preview.token, preview.token);
    assert!(
        new.preview
            .files
            .iter()
            .any(|f| f.path == "a.txt" && f.combined)
    );
    assert_eq!(s.read("a.txt"), "a\nb\nC\n");
    assert!(!slot.dir.exists(), "nothing staged");
}

#[tokio::test]
async fn a_folder_on_another_branch_is_applied_and_reported() {
    let s = Scene::new(&[("a.txt", "one\n")]);
    let tip = s.agent("agent", "main", |r| r.write("a.txt", b"two\n"));
    s.repo.git(&["checkout", "-q", "-b", "elsewhere"]);
    let (engine, target) = (s.engine(), s.target(&tip));
    let preview = engine.prepare(&target).await.unwrap().preview;
    assert_eq!(preview.folder_branch.as_deref(), Some("elsewhere"));
    let (outcome, _) = run(&s, &engine, &target, ApplyMode::Clean).await;
    applied(outcome);
    assert_eq!(s.read("a.txt"), "two\n");
}

#[tokio::test]
async fn a_commit_by_the_user_since_the_start_counts_as_the_users_change() {
    let s = Scene::new(&[("a.txt", "a\nb\nc\n")]);
    let tip = s.agent("agent", "main", |r| r.write("a.txt", b"A\nb\nc\n"));
    s.repo.write("a.txt", b"a\nb\nC\n");
    let user_head = s.repo.commit_all("user work");
    assert_ne!(user_head, s.base);
    let (engine, target) = (s.engine(), s.target(&tip));
    let preview = engine.prepare(&target).await.unwrap().preview;
    assert_eq!(preview.folder_head.as_deref(), Some(user_head.as_str()));
    let (outcome, _) = run(&s, &engine, &target, ApplyMode::Clean).await;
    let files = applied(outcome);
    assert_eq!(outcome_of(&files, "a.txt").outcome, FileOutcome::Combined);
    assert_eq!(s.read("a.txt"), "A\nb\nC\n");
    assert_eq!(s.repo.git(&["rev-parse", "HEAD"]).trim(), user_head);
}

#[tokio::test]
async fn crlf_attributes_apply_in_working_tree_form() {
    let s = Scene::new(&[
        (".gitattributes", "* text=auto eol=crlf\n"),
        ("a.txt", "l1\nl2\nl3\n"),
        ("b.txt", "b1\n"),
    ]);
    // Working-tree form is CRLF: check the files out again under the attribute.
    for name in ["a.txt", "b.txt"] {
        s.remove(name);
        s.repo.git(&["checkout", "--", name]);
    }
    assert_eq!(s.read("a.txt"), "l1\r\nl2\r\nl3\r\n");
    let tip = s.agent("agent", "main", |r| {
        r.write("a.txt", b"L1\nl2\nl3\n");
        r.write("b.txt", b"B1\n");
    });
    assert_eq!(s.read("a.txt"), "l1\r\nl2\r\nl3\r\n");
    s.repo.write("a.txt", b"l1\r\nl2\r\nL3\r\n");
    let (engine, target) = (s.engine(), s.target(&tip));
    let (outcome, slot) = run(&s, &engine, &target, ApplyMode::Clean).await;
    let files = applied(outcome);
    assert_eq!(outcome_of(&files, "a.txt").outcome, FileOutcome::Combined);
    assert_eq!(s.read("a.txt"), "L1\r\nl2\r\nL3\r\n");
    assert_eq!(s.read("b.txt"), "B1\r\n");
    engine.undo(&slot.dir).await.unwrap();
    assert_eq!(s.read("a.txt"), "l1\r\nl2\r\nL3\r\n");
    assert_eq!(s.read("b.txt"), "b1\r\n");
}

#[tokio::test]
async fn apply_undo_apply_brings_the_same_work_back() {
    let s = Scene::new(&[("a.txt", "one\n")]);
    let tip = s.agent("agent", "main", |r| {
        r.write("a.txt", b"two\n");
        r.write("n.txt", b"n\n");
    });
    let (engine, target) = (s.engine(), s.target(&tip));
    let (first, slot) = run(&s, &engine, &target, ApplyMode::Clean).await;
    let first = applied(first);
    engine.undo(&slot.dir).await.unwrap();
    let (second, _) = run(&s, &engine, &target, ApplyMode::Clean).await;
    assert_eq!(applied(second), first);
    assert_eq!(s.read("a.txt"), "two\n");
    assert_eq!(s.read("n.txt"), "n\n");
}

#[tokio::test]
async fn a_second_apply_brings_only_the_new_work() {
    let s = Scene::new(&[("a.txt", "one\n"), ("b.txt", "b\n")]);
    let tip1 = s.agent("agent", "main", |r| r.write("a.txt", b"two\n"));
    let tip2 = s.agent("agent2", &tip1, |r| {
        r.write("b.txt", b"B\n");
        r.write("c.txt", b"c\n");
    });
    let (engine, first) = (s.engine(), s.target(&tip1));
    applied(run(&s, &engine, &first, ApplyMode::Clean).await.0);
    // The base of the second apply is where the first left the folder: the first tip.
    let second = Target {
        folder: s.path().to_path_buf(),
        base: tip1.clone(),
        agent: Agent::Commit { tip: tip2 },
        marker_label: super::LABEL.to_owned(),
    };
    let preview = engine.prepare(&second).await.unwrap().preview;
    let paths: Vec<&str> = preview.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, vec!["b.txt", "c.txt"]);
    applied(run(&s, &engine, &second, ApplyMode::Clean).await.0);
    assert_eq!(s.read("a.txt"), "two\n");
    assert_eq!(s.read("b.txt"), "B\n");
}

#[tokio::test]
async fn two_orchestrations_on_one_repository_combine_and_undo_separately() {
    let s = Scene::new(&[("a.txt", "1\n2\n3\n4\n5\n6\n7\n")]);
    let tip_a = s.agent("one", "main", |r| {
        r.write("a.txt", b"A\n2\n3\n4\n5\n6\n7\n");
    });
    let tip_b = s.agent("two", "main", |r| {
        r.write("a.txt", b"1\n2\n3\n4\n5\n6\nB\n");
    });
    let engine = s.engine();
    let (first, slot_a) = run(&s, &engine, &s.target(&tip_a), ApplyMode::Clean).await;
    applied(first);
    let (second, slot_b) = run(&s, &engine, &s.target(&tip_b), ApplyMode::Clean).await;
    let files = applied(second);
    assert_eq!(outcome_of(&files, "a.txt").outcome, FileOutcome::Combined);
    assert_eq!(s.read("a.txt"), "A\n2\n3\n4\n5\n6\nB\n");
    // Each undoes only its own.
    engine.undo(&slot_b.dir).await.unwrap();
    assert_eq!(s.read("a.txt"), "A\n2\n3\n4\n5\n6\n7\n");
    engine.undo(&slot_a.dir).await.unwrap();
    assert_eq!(s.read("a.txt"), "1\n2\n3\n4\n5\n6\n7\n");
}

#[tokio::test]
async fn a_merge_in_progress_blocks_the_apply() {
    let s = Scene::new(&[("a.txt", "one\n")]);
    let tip = s.agent("agent", "main", |r| r.write("a.txt", b"two\n"));
    std::fs::write(s.path().join(".git/MERGE_HEAD"), format!("{}\n", s.base)).unwrap();
    let error = s.engine().prepare(&s.target(&tip)).await.unwrap_err();
    assert!(
        matches!(error, ApplyError::Blocked(ApplyBlocker::OperationInProgress { ref operation }) if operation == "merge"),
        "{error:?}"
    );
}

#[tokio::test]
async fn a_missing_folder_and_a_plain_folder_are_refused() {
    let s = Scene::new(&[]);
    let engine = s.engine();
    let mut target = s.target(&s.base);
    target.folder = s.data.path().join("nowhere");
    assert!(matches!(
        engine.prepare(&target).await,
        Err(ApplyError::Blocked(ApplyBlocker::RepoMissing))
    ));
    let plain = tempfile::tempdir().unwrap();
    // A temporary directory can sit inside a repository on some machines; skip then.
    if Git::default().repo_root(plain.path()).await.is_err() {
        target.folder = plain.path().to_path_buf();
        assert!(matches!(
            engine.prepare(&target).await,
            Err(ApplyError::Blocked(ApplyBlocker::NotARepository))
        ));
    }
}

#[tokio::test]
async fn nothing_to_apply_when_the_agent_changed_nothing() {
    let s = Scene::new(&[("a.txt", "one\n")]);
    let target = s.target(&s.base);
    assert!(matches!(
        s.engine().prepare(&target).await,
        Err(ApplyError::Blocked(ApplyBlocker::NothingToApply))
    ));
}

/// A tip whose tree is the base tree plus `extra` (a line of `git mktree` input).
fn crafted_tip(s: &Scene, extra: &str) -> String {
    let listing = s.repo.git(&["ls-tree", &s.base]);
    let input = format!("{listing}{extra}\n");
    let tree = git_output(s.path(), &["mktree"], Some(input.as_bytes()));
    assert!(
        tree.status.success(),
        "{}",
        String::from_utf8_lossy(&tree.stderr)
    );
    let tree = String::from_utf8(tree.stdout).unwrap().trim().to_owned();
    s.repo
        .git(&["commit-tree", &tree, "-p", &s.base, "-m", "crafted"])
        .trim()
        .to_owned()
}

#[tokio::test]
async fn an_unsafe_path_in_a_tree_refuses_everything() {
    let s = Scene::new(&[("a.txt", "one\n")]);
    let blob = s.repo.git(&["rev-parse", "HEAD:a.txt"]).trim().to_owned();
    let inner = git_output(
        s.path(),
        &["mktree"],
        Some(format!("100644 blob {blob}\tconfig\n").as_bytes()),
    );
    let inner = String::from_utf8(inner.stdout).unwrap().trim().to_owned();
    let cases = [
        (format!("040000 tree {inner}\t.git"), ".git/config"),
        (format!("100644 blob {blob}\t.."), ".."),
        (format!("040000 tree {inner}\t.GIT"), ".GIT/config"),
    ];
    for (line, path) in cases {
        let tip = crafted_tip(&s, &line);
        let before = s.tree();
        let (engine, target) = (s.engine(), s.target(&tip));
        let error = engine.prepare(&target).await.unwrap_err();
        assert!(
            matches!(error, ApplyError::Blocked(ApplyBlocker::UnsafePath { path: ref p }) if p == path),
            "{path}: {error:?}"
        );
        assert_eq!(s.tree(), before);
    }
}
