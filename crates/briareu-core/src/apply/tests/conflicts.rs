//! Conflicts, in both modes (rules 7 to 9) and the folder checks.

use super::{Scene, applied, outcome_of, run};
use crate::apply::{ApplyConflict, CommitOutcome, ConflictKind, SideAction};
use crate::log::{ApplyChange, FileOutcome};
use crate::store::rows::ApplyMode;

/// Asserts the clean mode refuses, leaving the folder and the snapshot area untouched, and
/// returns the preview's conflicts.
async fn refused(s: &Scene, tip: &str) -> Vec<ApplyConflict> {
    let (engine, target) = (s.engine(), s.target(tip));
    let before = s.tree();
    let (outcome, slot) = run(s, &engine, &target, ApplyMode::Clean).await;
    let CommitOutcome::Conflicts(preview) = outcome else {
        panic!("expected conflicts");
    };
    assert_eq!(s.tree(), before, "clean mode writes nothing");
    assert!(!slot.dir.exists(), "and stages nothing");
    preview.preview.conflicts
}

#[tokio::test]
async fn same_file_other_lines_are_combined() {
    let s = Scene::new(&[("a.txt", "a\nb\nc\nd\ne\nf\ng\n")]);
    let tip = s.agent("agent", "main", |r| {
        r.write("a.txt", b"A\nb\nc\nd\ne\nf\ng\n");
    });
    s.repo.write("a.txt", b"a\nb\nc\nd\ne\nf\nG\n");
    let (engine, target) = (s.engine(), s.target(&tip));
    let preview = engine.prepare(&target).await.unwrap().preview;
    assert!(preview.files[0].combined && preview.conflicts.is_empty());
    let (outcome, slot) = run(&s, &engine, &target, ApplyMode::Clean).await;
    let files = applied(outcome);
    assert_eq!(outcome_of(&files, "a.txt").outcome, FileOutcome::Combined);
    assert_eq!(s.read("a.txt"), "A\nb\nc\nd\ne\nf\nG\n");
    // Undo gives back the folder's earlier edit (rule 12).
    engine.undo(&slot.dir).await.unwrap();
    assert_eq!(s.read("a.txt"), "a\nb\nc\nd\ne\nf\nG\n");
}

#[tokio::test]
async fn same_lines_conflict_and_markers_are_labelled() {
    let s = Scene::new(&[("a.txt", "a\nb\nc\n")]);
    let tip = s.agent("agent", "main", |r| r.write("a.txt", b"a\nagent\nc\n"));
    s.repo.write("a.txt", b"a\nuser\nc\n");
    let conflicts = refused(&s, &tip).await;
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0].kind, ConflictKind::SameLines);
    assert_eq!(conflicts[0].yours.action, SideAction::Modified);
    assert_eq!(conflicts[0].agent.action, SideAction::Modified);

    let (engine, target) = (s.engine(), s.target(&tip));
    let (outcome, slot) = run(&s, &engine, &target, ApplyMode::ConflictMarkers).await;
    let files = applied(outcome);
    assert_eq!(
        outcome_of(&files, "a.txt").outcome,
        FileOutcome::ConflictMarkers
    );
    let text = s.read("a.txt");
    let _ = &slot;
    assert!(text.contains("<<<<<<< your folder"), "{text}");
    assert!(
        text.contains(&format!(">>>>>>> {}", super::LABEL)),
        "{text}"
    );
    assert!(text.contains("user\n") && text.contains("agent\n"));
    engine.undo(&slot.dir).await.unwrap();
    assert_eq!(s.read("a.txt"), "a\nuser\nc\n");
}

#[tokio::test]
async fn deleted_by_you_keeps_yours_and_names_the_agent_version() {
    let s = Scene::new(&[("a.txt", "a\n"), ("other.txt", "o\n")]);
    let tip = s.agent("agent", "main", |r| {
        r.write("a.txt", b"agent\n");
        r.write("other.txt", b"O\n");
    });
    s.remove("a.txt");
    let conflicts = refused(&s, &tip).await;
    assert_eq!(conflicts[0].kind, ConflictKind::DeletedByYou);
    assert_eq!(conflicts[0].yours.action, SideAction::Deleted);
    assert_eq!(conflicts[0].agent.action, SideAction::Modified);

    let (engine, target) = (s.engine(), s.target(&tip));
    let (outcome, _) = run(&s, &engine, &target, ApplyMode::ConflictMarkers).await;
    let files = applied(outcome);
    let row = outcome_of(&files, "a.txt");
    assert_eq!(row.outcome, FileOutcome::KeptYours);
    assert_eq!(
        row.agent_version.as_deref(),
        Some(format!("{tip}:a.txt").as_str())
    );
    assert!(!s.exists("a.txt"), "the folder keeps the deletion");
    assert_eq!(s.read("other.txt"), "O\n", "the rest is applied");
}

#[tokio::test]
async fn deleted_by_agent_conflicts() {
    let s = Scene::new(&[("a.txt", "a\n")]);
    let tip = s.agent("agent", "main", |r| {
        std::fs::remove_file(r.path().join("a.txt")).unwrap();
    });
    s.repo.write("a.txt", b"edited\n");
    let conflicts = refused(&s, &tip).await;
    assert_eq!(conflicts[0].kind, ConflictKind::DeletedByAgent);
    let (engine, target) = (s.engine(), s.target(&tip));
    let (outcome, _) = run(&s, &engine, &target, ApplyMode::ConflictMarkers).await;
    let files = applied(outcome);
    let row = outcome_of(&files, "a.txt");
    assert_eq!(row.outcome, FileOutcome::KeptYours);
    assert_eq!(
        row.agent_version, None,
        "the agent has no version of a deleted file"
    );
    assert_eq!(s.read("a.txt"), "edited\n");
}

#[tokio::test]
async fn renamed_by_you_names_the_new_path() {
    let s = Scene::new(&[("a.txt", "one\ntwo\nthree\nfour\n")]);
    let tip = s.agent("agent", "main", |r| {
        r.write("a.txt", b"one\ntwo\nthree\nFOUR\n");
    });
    s.repo.git(&["mv", "a.txt", "renamed.txt"]);
    let conflicts = refused(&s, &tip).await;
    assert_eq!(conflicts[0].kind, ConflictKind::RenamedByYou);
    assert_eq!(conflicts[0].path, "a.txt");
    assert_eq!(conflicts[0].yours.action, SideAction::Renamed);
    assert_eq!(conflicts[0].yours.to.as_deref(), Some("renamed.txt"));
}

#[tokio::test]
async fn renamed_by_agent_names_the_new_path() {
    let s = Scene::new(&[("a.txt", "one\ntwo\nthree\nfour\n")]);
    let tip = s.agent("agent", "main", |r| {
        r.git(&["mv", "a.txt", "moved.txt"]);
    });
    s.repo.write("a.txt", b"one\ntwo\nthree\nuser\n");
    let conflicts = refused(&s, &tip).await;
    let conflict = conflicts.iter().find(|c| c.path == "a.txt").unwrap();
    assert_eq!(conflict.kind, ConflictKind::RenamedByAgent);
    assert_eq!(conflict.agent.to.as_deref(), Some("moved.txt"));
}

#[tokio::test]
async fn a_clean_rename_is_one_renamed_file() {
    let s = Scene::new(&[("a.txt", "one\ntwo\nthree\nfour\n")]);
    let tip = s.agent("agent", "main", |r| {
        r.git(&["mv", "a.txt", "moved.txt"]);
    });
    let (engine, target) = (s.engine(), s.target(&tip));
    let preview = engine.prepare(&target).await.unwrap().preview;
    assert_eq!(preview.files.len(), 1, "{:?}", preview.files);
    assert_eq!(preview.files[0].path, "moved.txt");
    assert_eq!(preview.files[0].old_path.as_deref(), Some("a.txt"));
    assert_eq!(preview.files[0].change, ApplyChange::Renamed);
    applied(run(&s, &engine, &target, ApplyMode::Clean).await.0);
    assert!(!s.exists("a.txt"));
    assert_eq!(s.read("moved.txt"), "one\ntwo\nthree\nfour\n");
}

#[tokio::test]
async fn binary_files_are_written_or_conflict() {
    let s = Scene::new(&[]);
    s.repo.write("bin.dat", &[0, 1, 2, 3]);
    s.repo.write("both.dat", &[0, 9, 9]);
    let base = s.repo.commit_all("binaries");
    let tip = s.agent("agent", &base, |r| {
        r.write("bin.dat", &[0, 1, 2, 4]);
        r.write("both.dat", &[0, 9, 8]);
    });
    // The scene's base is the commit before the binaries; rebase the target on the new one.
    let mut target = s.target(&tip);
    target.base = base;
    let engine = s.engine();
    // Changed by the agent only: written.
    let preview = engine.prepare(&target).await.unwrap().preview;
    assert!(preview.conflicts.is_empty());
    // Changed by both: conflict.
    s.repo.write("both.dat", &[0, 9, 7]);
    let preview = engine.prepare(&target).await.unwrap().preview;
    assert_eq!(preview.conflicts.len(), 1);
    assert_eq!(preview.conflicts[0].kind, ConflictKind::Binary);
    assert_eq!(preview.conflicts[0].path, "both.dat");
    assert_eq!(preview.files[0].path, "bin.dat");
    let (outcome, _) = run(&s, &engine, &target, ApplyMode::ConflictMarkers).await;
    let files = applied(outcome);
    assert_eq!(
        outcome_of(&files, "both.dat").outcome,
        FileOutcome::KeptYours
    );
    assert_eq!(
        std::fs::read(s.path().join("both.dat")).unwrap(),
        vec![0, 9, 7]
    );
    assert_eq!(
        std::fs::read(s.path().join("bin.dat")).unwrap(),
        vec![0, 1, 2, 4]
    );
}

#[tokio::test]
async fn a_new_file_the_user_already_has() {
    let s = Scene::new(&[]);
    let tip = s.agent("agent", "main", |r| {
        r.write("same.txt", b"same\n");
        r.write("other.txt", b"agent\n");
    });
    s.repo.write("same.txt", b"same\n");
    s.repo.write("other.txt", b"mine\n");
    let (engine, target) = (s.engine(), s.target(&tip));
    let preview = engine.prepare(&target).await.unwrap().preview;
    assert_eq!(preview.unchanged, vec!["same.txt"]);
    assert_eq!(preview.conflicts.len(), 1);
    assert_eq!(preview.conflicts[0].kind, ConflictKind::BothAdded);
    assert_eq!(preview.conflicts[0].path, "other.txt");
    let (outcome, _) = run(&s, &engine, &target, ApplyMode::ConflictMarkers).await;
    let files = applied(outcome);
    assert_eq!(
        outcome_of(&files, "same.txt").outcome,
        FileOutcome::Unchanged
    );
    assert_eq!(
        outcome_of(&files, "other.txt").outcome,
        FileOutcome::ConflictMarkers
    );
    assert!(s.read("other.txt").contains("<<<<<<< your folder"));
}

#[tokio::test]
async fn an_ignored_file_at_an_agent_path_conflicts() {
    let s = Scene::new(&[(".gitignore", "*.log\n")]);
    let tip = s.agent("agent", "main", |r| {
        r.write("x.log", b"agent\n");
        r.git(&["add", "-f", "x.log"]);
    });
    s.repo.write("x.log", b"mine\n");
    let conflicts = refused(&s, &tip).await;
    assert_eq!(conflicts[0].kind, ConflictKind::IgnoredFile);
    assert_eq!(conflicts[0].yours.action, SideAction::IgnoredFile);
    assert_eq!(s.read("x.log"), "mine\n");
}

#[tokio::test]
async fn file_and_directory_clash_both_ways() {
    let s = Scene::new(&[]);
    let tip = s.agent("agent", "main", |r| {
        r.write("d", b"file\n");
        r.write("e/f.txt", b"nested\n");
    });
    // The folder has a directory where the agent has a file, and a file where it has a directory.
    s.repo.write("d/inner.txt", b"mine\n");
    s.repo.write("e", b"mine\n");
    let conflicts = refused(&s, &tip).await;
    let by_path = |p: &str| conflicts.iter().find(|c| c.path == p).unwrap();
    assert_eq!(by_path("d").kind, ConflictKind::FileDirectory);
    assert_eq!(by_path("d").yours.action, SideAction::Directory);
    assert_eq!(by_path("e/f.txt").kind, ConflictKind::FileDirectory);
    assert_eq!(by_path("e/f.txt").yours.action, SideAction::File);
}

#[cfg(unix)]
#[tokio::test]
async fn a_symlink_in_the_target_path_conflicts() {
    let s = Scene::new(&[]);
    let tip = s.agent("agent", "main", |r| r.write("link/new.txt", b"agent\n"));
    std::fs::create_dir(s.path().join("real")).unwrap();
    std::os::unix::fs::symlink("real", s.path().join("link")).unwrap();
    let conflicts = refused(&s, &tip).await;
    assert_eq!(conflicts[0].kind, ConflictKind::SymlinkInPath);
    assert_eq!(conflicts[0].yours.action, SideAction::SymlinkDir);
    assert!(!s.exists("real/new.txt"), "nothing leaves the folder");
}

#[cfg(unix)]
#[tokio::test]
async fn the_exec_bit_changed_by_one_side_is_taken() {
    use std::os::unix::fs::PermissionsExt;
    let s = Scene::new(&[("run.sh", "echo a\necho b\necho c\n")]);
    let tip = s.agent("agent", "main", |r| {
        std::fs::set_permissions(
            r.path().join("run.sh"),
            std::fs::Permissions::from_mode(0o755),
        )
        .unwrap();
    });
    s.repo.write("run.sh", b"echo a\necho b\necho C\n");
    let (engine, target) = (s.engine(), s.target(&tip));
    let preview = engine.prepare(&target).await.unwrap().preview;
    assert!(preview.conflicts.is_empty(), "{:?}", preview.conflicts);
    applied(run(&s, &engine, &target, ApplyMode::Clean).await.0);
    let mode = std::fs::metadata(s.path().join("run.sh"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o111, 0o111);
    assert_eq!(s.read("run.sh"), "echo a\necho b\necho C\n");
}

#[cfg(unix)]
#[tokio::test]
async fn a_new_file_with_different_modes_conflicts() {
    use std::os::unix::fs::PermissionsExt;
    let s = Scene::new(&[]);
    let tip = s.agent("agent", "main", |r| {
        r.write("t.sh", b"same\n");
        std::fs::set_permissions(
            r.path().join("t.sh"),
            std::fs::Permissions::from_mode(0o755),
        )
        .unwrap();
    });
    s.repo.write("t.sh", b"same\n");
    let conflicts = refused(&s, &tip).await;
    assert_eq!(conflicts[0].kind, ConflictKind::Mode);
}

#[tokio::test]
async fn a_case_variant_conflicts_with_ignorecase() {
    let s = Scene::new(&[]);
    let tip = s.agent("agent", "main", |r| r.write("README.txt", b"agent\n"));
    s.repo.git(&["config", "core.ignorecase", "true"]);
    s.repo.write("readme.txt", b"mine\n");
    let conflicts = refused(&s, &tip).await;
    assert_eq!(conflicts[0].kind, ConflictKind::CaseClash);
    assert_eq!(conflicts[0].yours.action, SideAction::CaseVariant);
    assert_eq!(conflicts[0].yours.to.as_deref(), Some("readme.txt"));
}

#[tokio::test]
async fn a_skip_worktree_path_is_outside_the_sparse_checkout() {
    let s = Scene::new(&[("s.txt", "one\n"), ("t.txt", "t\n")]);
    let tip = s.agent("agent", "main", |r| r.write("s.txt", b"two\n"));
    s.repo.git(&["update-index", "--skip-worktree", "s.txt"]);
    s.remove("s.txt");
    let conflicts = refused(&s, &tip).await;
    assert_eq!(conflicts[0].kind, ConflictKind::OutsideSparse);
    assert_eq!(conflicts[0].yours.action, SideAction::Sparse);
    assert!(!s.exists("s.txt"));
}

#[tokio::test]
async fn markers_mode_with_only_kept_paths_writes_nothing() {
    let s = Scene::new(&[("a.txt", "a\n")]);
    let tip = s.agent("agent", "main", |r| r.write("a.txt", b"agent\n"));
    s.remove("a.txt");
    let (engine, target) = (s.engine(), s.target(&tip));
    let (outcome, slot) = run(&s, &engine, &target, ApplyMode::ConflictMarkers).await;
    let files = applied(outcome);
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].outcome, FileOutcome::KeptYours);
    // Nothing was written, so there is nothing to undo.
    let report = engine.undo(&slot.dir).await.unwrap();
    assert!(report.restored.is_empty() && report.left.is_empty());
}
