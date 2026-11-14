//! Rule 10 and crash recovery, with faults injected into the writer and the undo.

use super::{Scene, run};
use crate::apply::{Action, ApplyError, CommitOutcome, Faults, Point};
use crate::log::RollbackReason;
use crate::store::rows::ApplyMode;

fn two_files() -> (Scene, String) {
    let s = Scene::new(&[("a.txt", "a0\n"), ("b.txt", "b0\n"), ("c.txt", "c0\n")]);
    let tip = s.agent("agent", "main", |r| {
        r.write("a.txt", b"a1\n");
        r.write("b.txt", b"b1\n");
        r.write("n/new.txt", b"new\n");
        std::fs::remove_file(r.path().join("c.txt")).unwrap();
    });
    (s, tip)
}

fn no_temporary_files(s: &Scene) {
    for (path, _) in s.tree() {
        assert!(!path.contains(".briareu-"), "temporary file left: {path}");
    }
}

#[tokio::test]
async fn an_edit_between_the_recheck_and_the_rename_rolls_the_apply_back() {
    let (s, tip) = two_files();
    let before = s.tree();
    let fingerprint = s.fingerprint();
    // Operations run deletions first: c.txt (0), then a.txt (1), b.txt (2), n/new.txt (3).
    let faults = Faults::default().at(Point::AfterTemp(2), Action::Edit(b"editor\n".to_vec()));
    let engine = s.engine().with_faults(faults);
    let (outcome, slot) = run(&s, &engine, &s.target(&tip), ApplyMode::Clean).await;
    let CommitOutcome::RolledBack(report) = outcome else {
        panic!("expected a rollback");
    };
    assert_eq!(report.reason, RollbackReason::FolderChanged);
    assert!(report.message.contains("b.txt"), "{}", report.message);
    assert!(report.left.is_empty());
    let mut expected = before;
    for (path, bytes) in &mut expected {
        if path == "b.txt" {
            *bytes = b"editor\n".to_vec();
        }
    }
    assert_eq!(
        s.tree(),
        expected,
        "the folder is as before, plus the editor's save"
    );
    assert_eq!(s.fingerprint(), fingerprint);
    assert!(!s.exists("n"), "created directories are removed");
    assert!(
        !slot.dir.exists(),
        "the snapshot of a rolled-back apply goes"
    );
}

#[tokio::test]
async fn an_io_error_on_the_nth_file_rolls_the_apply_back() {
    for n in 0..4 {
        let (s, tip) = two_files();
        let before = s.tree();
        let engine = s
            .engine()
            .with_faults(Faults::default().at(Point::Start(n), Action::Fail));
        let (outcome, _) = run(&s, &engine, &s.target(&tip), ApplyMode::Clean).await;
        let CommitOutcome::RolledBack(report) = outcome else {
            panic!("expected a rollback at {n}");
        };
        assert_eq!(report.reason, RollbackReason::IoError, "{n}");
        assert!(report.left.is_empty(), "{n}");
        assert_eq!(s.tree(), before, "fault at {n}");
        no_temporary_files(&s);
    }
}

#[tokio::test]
async fn a_path_edited_after_the_preview_but_before_its_turn_is_not_overwritten() {
    let (s, tip) = two_files();
    let (engine, target) = (s.engine(), s.target(&tip));
    let preview = engine.prepare(&target).await.unwrap().preview;
    let slot = s.slot();
    // Stage, then the user saves a file, then the writer runs.
    let crate::apply::StageOutcome::Ready(staged) = engine
        .stage(&target, &preview.token, ApplyMode::Clean, &slot)
        .await
        .unwrap()
    else {
        panic!("expected a staged apply");
    };
    s.repo.write("b.txt", b"saved in between\n");
    let crate::apply::WriteOutcome::RolledBack(report) = engine.write(staged).await.unwrap() else {
        panic!("expected a rollback");
    };
    assert_eq!(report.reason, RollbackReason::FolderChanged);
    assert_eq!(s.read("b.txt"), "saved in between\n");
    assert_eq!(s.read("a.txt"), "a0\n");
    assert_eq!(s.read("c.txt"), "c0\n");
}

#[tokio::test]
async fn a_process_killed_at_any_step_is_rolled_back_by_recovery() {
    // Operations: c.txt deleted (0), then a.txt (1), b.txt (2) and n/new.txt (3) written.
    let points = [
        Point::Start(0),
        Point::AfterRename(0),
        Point::Start(1),
        Point::AfterTemp(1),
        Point::AfterRename(1),
        Point::AfterTemp(2),
        Point::AfterRename(2),
        Point::AfterTemp(3),
        Point::AfterRename(3),
        Point::AfterAll,
    ];
    for point in points {
        let (s, tip) = two_files();
        let before = s.tree();
        let fingerprint = s.fingerprint();
        let crashing = s
            .engine()
            .with_faults(Faults::default().at(point, Action::Crash));
        let target = s.target(&tip);
        let preview = crashing.prepare(&target).await.unwrap().preview;
        let slot = s.slot();
        let error = crashing
            .commit(&target, &preview.token, ApplyMode::Clean, &slot)
            .await
            .err();
        assert!(matches!(error, Some(ApplyError::Crashed)), "{point:?}");
        // At startup a fresh engine has only the snapshot.
        let report = s.engine().recover_applying(&slot.dir).await.unwrap();
        assert_eq!(report.reason, RollbackReason::Interrupted, "{point:?}");
        assert!(report.left.is_empty(), "{point:?}: {report:?}");
        assert_eq!(s.tree(), before, "{point:?}");
        assert_eq!(s.fingerprint(), fingerprint, "{point:?}");
        assert!(!slot.dir.exists(), "{point:?}");
    }
}

#[tokio::test]
async fn a_process_killed_after_staging_has_nothing_to_roll_back() {
    let (s, tip) = two_files();
    let before = s.tree();
    let (engine, target) = (s.engine(), s.target(&tip));
    let preview = engine.prepare(&target).await.unwrap().preview;
    let slot = s.slot();
    let crate::apply::StageOutcome::Ready(staged) = engine
        .stage(&target, &preview.token, ApplyMode::Clean, &slot)
        .await
        .unwrap()
    else {
        panic!("expected a staged apply");
    };
    // The staged apply knows its report before anything is written.
    assert_eq!(staged.files().len(), 4);
    drop(staged);
    let report = engine.recover_applying(&slot.dir).await.unwrap();
    assert!(report.left.is_empty());
    assert_eq!(s.tree(), before);
}

#[tokio::test]
async fn recovery_leaves_and_lists_what_changed_after_the_crash() {
    let (s, tip) = two_files();
    let crashing = s
        .engine()
        .with_faults(Faults::default().at(Point::AfterRename(1), Action::Crash));
    let target = s.target(&tip);
    let preview = crashing.prepare(&target).await.unwrap().preview;
    let slot = s.slot();
    let _ = crashing
        .commit(&target, &preview.token, ApplyMode::Clean, &slot)
        .await;
    // c.txt was deleted, a.txt written; the user edits a.txt before the app restarts.
    s.repo.write("a.txt", b"user\n");
    let report = s.engine().recover_applying(&slot.dir).await.unwrap();
    assert_eq!(report.left, vec!["a.txt".to_owned()]);
    assert_eq!(s.read("a.txt"), "user\n");
    assert_eq!(s.read("c.txt"), "c0\n", "the deleted file came back");
    assert!(slot.dir.exists(), "kept while something is left");
}

#[tokio::test]
async fn an_undo_killed_midway_is_finished_by_recovery() {
    let (s, tip) = two_files();
    let before = s.tree();
    let (engine, target) = (s.engine(), s.target(&tip));
    let (outcome, slot) = run(&s, &engine, &target, ApplyMode::Clean).await;
    super::applied(outcome);
    let crashing = s
        .engine()
        .with_faults(Faults::default().at(Point::UndoRestored(1), Action::Crash));
    let error = crashing.undo(&slot.dir).await.unwrap_err();
    assert!(matches!(error, ApplyError::Crashed));
    assert_ne!(s.tree(), before, "the undo stopped midway");
    let report = s.engine().recover_undoing(&slot.dir).await.unwrap();
    assert!(report.left.is_empty(), "{report:?}");
    assert_eq!(
        report.restored,
        vec!["a.txt", "b.txt", "c.txt", "n/new.txt"],
        "the journal lets the second run report the first run's work"
    );
    assert_eq!(s.tree(), before);
    assert!(!s.exists("n"));
}

#[tokio::test]
async fn an_undo_that_hits_an_io_error_fails_loudly_and_can_be_repeated() {
    let (s, tip) = two_files();
    let before = s.tree();
    let (engine, target) = (s.engine(), s.target(&tip));
    let (outcome, slot) = run(&s, &engine, &target, ApplyMode::Clean).await;
    super::applied(outcome);
    let failing = s
        .engine()
        .with_faults(Faults::default().at(Point::UndoRestored(0), Action::Fail));
    let error = failing.undo(&slot.dir).await.unwrap_err();
    assert!(matches!(error, ApplyError::Io(_)), "{error:?}");
    let report = s.engine().undo(&slot.dir).await.unwrap();
    assert!(report.left.is_empty(), "{report:?}");
    assert_eq!(s.tree(), before);
}
