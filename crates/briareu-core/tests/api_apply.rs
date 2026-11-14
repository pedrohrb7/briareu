//! Apply to my folder through the public API only (design 4): preview, apply, undo, notices,
//! the views and the subscription, with the fake agent as the worker and as the leader.

mod api_support;
mod support;

use api_support::{
    Env, call, end_turn, next_message, plan_subtask, planning, read_until, scenario_task,
    subscribe, wait_detail, wait_finished, wait_for, writes,
};
use briareu_core::api::{
    ApiErrorCode, ApiErrorDetails, ApplyBlocker, ApplyChange, ApplyId, ApplyMode, ApplyOutcome,
    ApplySource, ApplyState, ConflictKind, EntryScope, FileOutcome, MarkersConfirmation,
    NoticeKind, OrchestrationId, RefChangeKind, StreamMessage, SubtaskStatus, WorkerId,
    WorkerState,
};
use serde_json::json;

/// A finished manual orchestration with one worker that adds `hello.txt`.
async fn finished_manual(env: &Env) -> (OrchestrationId, WorkerId) {
    let created = env
        .create(
            vec![scenario_task("hello", &writes("hello.txt", "hello\n"))],
            1,
        )
        .await;
    let id = created.summary.id;
    let finished = wait_finished(&env.core, id).await;
    assert_eq!(finished.workers[0].state, WorkerState::Succeeded);
    (id, finished.workers[0].id)
}

fn blocker_of(error: &briareu_core::api::ApiError) -> &ApplyBlocker {
    assert_eq!(error.code, ApiErrorCode::ApplyBlocked, "{error:?}");
    match &error.details {
        Some(ApiErrorDetails::ApplyBlocked { blocker }) => blocker,
        other => panic!("no blocker in the details: {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_manual_result_is_previewed_applied_and_undone() {
    let env = Env::new().await;
    let created = env
        .create(
            vec![scenario_task("hello", &writes("hello.txt", "hello\n"))],
            1,
        )
        .await;
    let id = created.summary.id;
    // Before anything ran: nothing to apply, nothing applied.
    assert_eq!(created.summary.apply.pending_results, 0);
    assert!(created.summary.apply.last.is_none() && !created.summary.apply.in_flight);
    assert!(!created.summary.allow_git_remotes);
    assert!(created.summary.orchestration_worktree.is_none());
    assert!(created.applies.is_empty() && created.notices.is_empty());

    let done = wait_finished(&env.core, id).await;
    let worker = done.workers[0].id;
    assert_eq!(done.summary.apply.pending_results, 1);
    assert_eq!(done.summary.apply.pending_subtasks, 0);
    assert!(done.workers[0].worktree_exists);
    assert_eq!(done.workers[0].applied_by, None);
    let head = env.repo.git(&["rev-parse", "HEAD"]);

    // The worker is required in a manual orchestration; the orchestration must exist.
    let missing = env.core.preview_apply(id, None).await.unwrap_err();
    assert_eq!(missing.code, ApiErrorCode::InvalidInput);
    assert_eq!(missing.fields[0].field, "worker_id");
    let unknown = env
        .core
        .preview_apply(
            "00000000-0000-4000-8000-0000000000aa".parse().unwrap(),
            None,
        )
        .await
        .unwrap_err();
    assert_eq!(unknown.code, ApiErrorCode::NotFound);

    let preview = env.core.preview_apply(id, Some(worker)).await.unwrap();
    assert_eq!(preview.source, ApplySource::Worker);
    assert!(!preview.token.is_empty());
    assert_eq!(preview.folder_branch.as_deref(), Some("main"));
    assert_eq!(preview.start_branch.as_deref(), Some("main"));
    assert!(!preview.branch_differs && preview.conflicts.is_empty());
    assert_eq!(preview.files.len(), 1);
    assert_eq!(preview.files[0].path, "hello.txt");
    assert_eq!(preview.files[0].change, ApplyChange::Added);
    assert_eq!(preview.subtasks[0].title, "hello");
    assert_eq!(preview.subtasks[0].reference, None);
    // A preview writes nothing.
    assert!(!env.repo.path().join("hello.txt").exists());
    assert!(
        env.core
            .get_orchestration(id)
            .await
            .unwrap()
            .applies
            .is_empty()
    );

    // A token that is not the preview's writes nothing and returns the real preview.
    let stale = env
        .core
        .apply(id, Some(worker), "stale".into(), None)
        .await
        .unwrap();
    let ApplyOutcome::Changed { preview: fresh } = stale else {
        panic!("a stale token must give the new preview: {stale:?}");
    };
    assert_eq!(fresh.token, preview.token);
    assert!(!env.repo.path().join("hello.txt").exists());

    let applied = env
        .core
        .apply(id, Some(worker), preview.token.clone(), None)
        .await
        .unwrap();
    let ApplyOutcome::Applied { apply } = applied else {
        panic!("expected an applied outcome: {applied:?}");
    };
    assert_eq!(
        (apply.seq, apply.state, apply.mode),
        (1, ApplyState::Applied, ApplyMode::Clean)
    );
    assert_eq!(apply.worker_id, Some(worker));
    assert_eq!(apply.source, ApplySource::Worker);
    assert_eq!(apply.files.len(), 1);
    assert_eq!(apply.files[0].outcome, FileOutcome::Written);
    assert!(apply.undoable && apply.applied_at.is_some() && apply.rollback.is_none());
    assert_eq!(
        std::fs::read_to_string(env.repo.path().join("hello.txt")).unwrap(),
        "hello\n"
    );
    // Nothing is committed (rule 3).
    assert_eq!(env.repo.git(&["rev-parse", "HEAD"]), head);
    assert_eq!(
        env.repo.git(&["status", "--porcelain"]).trim(),
        "?? hello.txt"
    );

    // The views agree: summary, detail, worker.
    let detail = env.core.get_orchestration(id).await.unwrap();
    assert_eq!(detail.applies, vec![apply.clone()]);
    let status = &detail.summary.apply;
    assert_eq!((status.pending_results, status.pending_subtasks), (0, 0));
    assert!(!status.in_flight);
    assert_eq!(status.undoable_apply_id, Some(apply.id));
    let last = status.last.as_ref().unwrap();
    assert_eq!(
        (last.id, last.state, last.files, last.with_markers),
        (apply.id, ApplyState::Applied, 1, 0)
    );
    assert_eq!(detail.workers[0].applied_by, Some(apply.id));
    assert_eq!(
        env.core.list_orchestrations().await.unwrap().items[0].apply,
        detail.summary.apply
    );

    // The same result is not applied twice.
    let again = env.core.preview_apply(id, Some(worker)).await.unwrap_err();
    assert!(matches!(
        blocker_of(&again),
        ApplyBlocker::NotApplicable { .. }
    ));

    // Undo puts the folder back and says what it did.
    let unknown_apply: ApplyId = "00000000-0000-4000-8000-0000000000bb".parse().unwrap();
    assert_eq!(
        env.core
            .undo_apply(id, unknown_apply)
            .await
            .unwrap_err()
            .code,
        ApiErrorCode::NotFound
    );
    let undone = env.core.undo_apply(id, apply.id).await.unwrap();
    assert_eq!(undone.state, ApplyState::Undone);
    assert!(!undone.undoable && undone.undone_at.is_some());
    let report = undone.undo.as_ref().expect("an undo report");
    assert_eq!(report.restored, vec!["hello.txt".to_owned()]);
    assert!(report.left.is_empty());
    assert!(!env.repo.path().join("hello.txt").exists());
    let after = env.core.get_orchestration(id).await.unwrap();
    assert_eq!(after.summary.apply.pending_results, 1);
    assert_eq!(after.summary.apply.undoable_apply_id, None);
    assert_eq!(
        after.summary.apply.last.as_ref().unwrap().state,
        ApplyState::Undone
    );
    assert_eq!(after.workers[0].applied_by, None);
    let twice = env.core.undo_apply(id, apply.id).await.unwrap_err();
    assert_eq!(blocker_of(&twice), &ApplyBlocker::AlreadyUndone);

    // The work can be applied again; the older apply stays undone and stops being undoable.
    let preview = env.core.preview_apply(id, Some(worker)).await.unwrap();
    let ApplyOutcome::Applied { apply: second } = env
        .core
        .apply(id, Some(worker), preview.token, None)
        .await
        .unwrap()
    else {
        panic!("the second apply must be applied");
    };
    assert_eq!(second.seq, 2);
    let detail = env.core.get_orchestration(id).await.unwrap();
    assert_eq!(detail.applies.len(), 2);
    assert!(!detail.applies[0].undoable && detail.applies[1].undoable);
    assert_eq!(detail.summary.apply.undoable_apply_id, Some(second.id));
    let not_last = env.core.undo_apply(id, apply.id).await.unwrap_err();
    assert_eq!(blocker_of(&not_last), &ApplyBlocker::AlreadyUndone);
    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn conflicts_refuse_until_markers_are_asked_and_leave_a_notice_to_dismiss() {
    let env = Env::new().await;
    let (id, worker) = finished_manual(&env).await;
    // The user made the same file meanwhile, differently.
    env.repo.write("hello.txt", b"mine\n");

    let preview = env.core.preview_apply(id, Some(worker)).await.unwrap();
    assert!(preview.files.is_empty());
    assert_eq!(preview.conflicts.len(), 1);
    assert_eq!(preview.conflicts[0].path, "hello.txt");
    assert_eq!(preview.conflicts[0].kind, ConflictKind::BothAdded);

    let refused = env
        .core
        .apply(id, Some(worker), preview.token.clone(), None)
        .await
        .unwrap();
    let ApplyOutcome::Conflicts { preview: same } = refused else {
        panic!("conflicts must not be written without markers: {refused:?}");
    };
    assert_eq!(same.conflicts, preview.conflicts);
    assert_eq!(
        std::fs::read_to_string(env.repo.path().join("hello.txt")).unwrap(),
        "mine\n"
    );
    assert!(
        env.core
            .get_orchestration(id)
            .await
            .unwrap()
            .applies
            .is_empty()
    );

    let ApplyOutcome::Applied { apply } = env
        .core
        .apply(
            id,
            Some(worker),
            preview.token,
            Some(MarkersConfirmation::of(&preview.conflicts)),
        )
        .await
        .unwrap()
    else {
        panic!("markers were asked for");
    };
    assert_eq!(apply.mode, ApplyMode::ConflictMarkers);
    assert_eq!(apply.files[0].outcome, FileOutcome::ConflictMarkers);
    assert!(
        std::fs::read_to_string(env.repo.path().join("hello.txt"))
            .unwrap()
            .contains("<<<<<<<")
    );

    // The files with markers wait in Needs you until dismissed.
    let detail = env.core.get_orchestration(id).await.unwrap();
    assert_eq!(detail.summary.needs_user.notices, 1);
    assert_eq!(detail.summary.apply.last.as_ref().unwrap().with_markers, 1);
    let [notice] = detail.notices.as_slice() else {
        panic!("one notice expected: {:?}", detail.notices);
    };
    assert_eq!(notice.kind, NoticeKind::ConflictMarkers);
    assert_eq!(notice.files, vec!["hello.txt".to_owned()]);
    assert_eq!(notice.apply_id, Some(apply.id));
    assert!(notice.dismissed_at.is_none());
    assert!(notice.refs.is_empty() && notice.head.is_none() && notice.message.is_none());

    let dismissed = env.core.dismiss_notice(id, notice.id).await.unwrap();
    assert!(dismissed.dismissed_at.is_some());
    assert_eq!(dismissed.files, notice.files);
    // Dismissing again changes nothing.
    let again = env.core.dismiss_notice(id, notice.id).await.unwrap();
    assert_eq!(again.dismissed_at, dismissed.dismissed_at);
    let detail = env.core.get_orchestration(id).await.unwrap();
    assert_eq!(detail.summary.needs_user.notices, 0);
    assert_eq!(detail.notices, vec![dismissed]);

    let unknown = "00000000-0000-4000-8000-0000000000cc".parse().unwrap();
    assert_eq!(
        env.core.dismiss_notice(id, unknown).await.unwrap_err().code,
        ApiErrorCode::NotFound
    );
    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repository_change_during_a_run_is_a_notice_that_needs_the_user() {
    let env = Env::new().await;
    let created = env
        .create(vec![scenario_task("wait", &json!({ "hang": true }))], 1)
        .await;
    let id = created.summary.id;
    let worker = created.workers[0].id;
    wait_detail(&env.core, id, "the worker running", |d| {
        d.workers[0].state == WorkerState::Running
    })
    .await;
    // A ref appears while the worker runs (the check does not blame anyone).
    env.repo.git(&["branch", "brandnew"]);
    env.core.cancel_worker(worker).await.unwrap();

    let detail = wait_detail(&env.core, id, "the repository notice", |d| {
        !d.notices.is_empty()
    })
    .await;
    let [notice] = detail.notices.as_slice() else {
        panic!("one notice expected: {:?}", detail.notices);
    };
    assert_eq!(notice.kind, NoticeKind::RepositoryChanged);
    assert_eq!(notice.worker_id, worker);
    assert_eq!(notice.apply_id, None);
    assert!(notice.head.is_none());
    let [change] = notice.refs.as_slice() else {
        panic!("one ref change expected: {:?}", notice.refs);
    };
    assert_eq!(change.name, "refs/heads/brandnew");
    assert_eq!(change.change, RefChangeKind::Created);
    // It counts in Needs you, in a manual orchestration too, and stays after the dismissal.
    assert_eq!(detail.summary.needs_user.notices, 1);
    env.core.dismiss_notice(id, notice.id).await.unwrap();
    let detail = env.core.get_orchestration(id).await.unwrap();
    assert_eq!(detail.summary.needs_user.notices, 0);
    assert_eq!(detail.notices.len(), 1);
    assert!(detail.notices[0].dismissed_at.is_some());
    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_leader_orchestration_applies_its_accepted_work_and_refuses_a_worker() {
    let env = Env::new().await;
    let scenario = planning(
        json!([plan_subtask(
            "a",
            "Add model",
            &writes("model.txt", "m\n"),
            &[]
        )]),
        vec![
            wait_for("worker_succeeded"),
            call("accept_result", json!({"subtask": "s1"})),
            end_turn(),
            wait_for("all_accepted"),
            end_turn(),
        ],
    );
    let created = env.create_leader(&scenario).await;
    let id = created.summary.id;
    wait_detail(&env.core, id, "a pending plan", |d| {
        d.summary.needs_user.plan_version.is_some()
    })
    .await;
    // Nothing is accepted yet.
    let nothing = env.core.preview_apply(id, None).await.unwrap_err();
    assert_eq!(blocker_of(&nothing), &ApplyBlocker::NothingToApply);
    env.core.approve_plan(id, 1, None).await.unwrap();
    let accepted = wait_detail(&env.core, id, "the accepted subtask", |d| {
        d.subtasks
            .first()
            .is_some_and(|s| s.status == SubtaskStatus::Accepted)
            && d.summary.apply.pending_subtasks == 1
    })
    .await;
    assert_eq!(accepted.summary.apply.pending_results, 0);
    assert!(accepted.summary.orchestration_worktree.is_some());

    // The leader mode takes no worker.
    let refused = env
        .core
        .preview_apply(id, Some(accepted.workers[0].id))
        .await
        .unwrap_err();
    assert_eq!(refused.code, ApiErrorCode::InvalidInput);
    assert_eq!(refused.fields[0].field, "worker_id");

    let preview = env.core.preview_apply(id, None).await.unwrap();
    assert_eq!(preview.source, ApplySource::Orchestration);
    assert_eq!(preview.subtasks.len(), 1);
    assert_eq!(preview.subtasks[0].reference.as_deref(), Some("s1"));
    assert_eq!(preview.subtasks[0].title, "Add model");
    assert_eq!(preview.files[0].path, "model.txt");
    let ApplyOutcome::Applied { apply } =
        env.core.apply(id, None, preview.token, None).await.unwrap()
    else {
        panic!("the accepted work must apply");
    };
    assert_eq!(apply.source, ApplySource::Orchestration);
    assert_eq!(apply.worker_id, None);
    assert!(apply.subtasks[0].accept_commit.is_some());
    assert_eq!(
        std::fs::read_to_string(env.repo.path().join("model.txt")).unwrap(),
        "m\n"
    );
    let applied = env.core.get_orchestration(id).await.unwrap();
    assert_eq!(applied.summary.apply.pending_subtasks, 0);
    assert_eq!(applied.summary.apply.last.as_ref().unwrap().subtasks, 1);
    assert_eq!(applied.summary.apply.undoable_apply_id, Some(apply.id));
    assert!(applied.workers.iter().all(|w| w.applied_by.is_none()));

    let undone = env.core.undo_apply(id, apply.id).await.unwrap();
    assert_eq!(undone.state, ApplyState::Undone);
    assert!(!env.repo.path().join("model.txt").exists());
    let after = env.core.get_orchestration(id).await.unwrap();
    assert_eq!(after.summary.apply.pending_subtasks, 1);
    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn applies_and_notices_reach_a_subscription_after_the_catch_up_and_live() {
    let env = Env::new().await;
    let (id, worker) = finished_manual(&env).await;
    env.repo.write("hello.txt", b"mine\n");
    let preview = env.core.preview_apply(id, Some(worker)).await.unwrap();
    let ApplyOutcome::Applied { apply } = env
        .core
        .apply(
            id,
            Some(worker),
            preview.token,
            Some(MarkersConfirmation::of(&preview.conflicts)),
        )
        .await
        .unwrap()
    else {
        panic!("markers were asked for");
    };
    let detail = env.core.get_orchestration(id).await.unwrap();

    // The catch-up from the start delivers the rows and the summary as the snapshot has them.
    let mut subscription = subscribe(&env.core, 0, EntryScope::Orchestration { id }).await;
    let messages = read_until(&mut subscription, |m| {
        matches!(m, StreamMessage::CaughtUp { .. })
    })
    .await;
    let batches: Vec<_> = messages
        .iter()
        .filter_map(|m| match m {
            StreamMessage::Batch(batch) => Some(batch),
            StreamMessage::CaughtUp { .. } => None,
        })
        .collect();
    let applies: Vec<_> = batches.iter().flat_map(|b| b.applies.iter()).collect();
    assert_eq!(applies, vec![&apply]);
    let notices: Vec<_> = batches.iter().flat_map(|b| b.notices.iter()).collect();
    assert_eq!(notices, detail.notices.iter().collect::<Vec<_>>());
    let summary = batches
        .iter()
        .flat_map(|b| b.orchestrations.iter())
        .find(|s| s.id == id)
        .expect("the summary");
    assert_eq!(summary, &detail.summary);
    let worker_view = batches
        .iter()
        .flat_map(|b| b.workers.iter())
        .find(|w| w.id == worker)
        .expect("the worker");
    assert_eq!(worker_view.applied_by, Some(apply.id));

    // Live: an undo and a dismissal arrive with the recomputed summary.
    env.core.undo_apply(id, apply.id).await.unwrap();
    let notice = detail.notices[0].id;
    env.core.dismiss_notice(id, notice).await.unwrap();
    let mut seen_undo = false;
    let mut seen_dismissal = false;
    let mut last_summary = None;
    while !(seen_undo && seen_dismissal) {
        let StreamMessage::Batch(batch) = next_message(&mut subscription).await else {
            continue;
        };
        seen_undo |= batch.applies.iter().any(|a| a.state == ApplyState::Undone);
        seen_dismissal |= batch.notices.iter().any(|n| n.dismissed_at.is_some());
        if let Some(summary) = batch.orchestrations.iter().find(|s| s.id == id) {
            last_summary = Some(summary.clone());
        }
    }
    let after = env.core.get_orchestration(id).await.unwrap();
    assert_eq!(last_summary.expect("a summary").apply, after.summary.apply);
    assert_eq!(after.summary.needs_user.notices, 0);
    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_merge_methods_are_gone_from_the_wire() {
    for name in ["get_merge_status", "merge_into_base"] {
        let request: Result<briareu_core::api::ApiRequest, _> = serde_json::from_value(json!({
            "method": name,
            "params": { "orchestration_id": "00000000-0000-4000-8000-0000000000aa" }
        }));
        assert!(request.is_err(), "{name} must not parse");
    }
}
