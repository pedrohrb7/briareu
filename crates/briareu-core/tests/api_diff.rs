//! The code diffs and the conflict-markers confirmation through the public API only (spec 16.5
//! to 16.7), with the fake agent as the worker.

mod api_support;
mod support;

use api_support::{Env, scenario_task, wait_finished, writes};
use briareu_core::api::{
    ApiError, ApiErrorCode, ApiRequest, ApiResponse, ApplyDiffView, ApplyFileView, ApplyMode,
    ApplyOutcome, ChangeSource, CodeChange, CodeDiff, CodeDiffBody, ConflictResolution,
    DiffReadFrom, GetApplyDiffParams, GetChangeDiffParams, MarkersConfirmation, MarkersView,
    OrchestrationId, WorkerId, WorkerState,
};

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

fn added_lines(diff: &CodeDiff) -> Vec<String> {
    match &diff.body {
        CodeDiffBody::Text { hunks, .. } => hunks
            .iter()
            .flat_map(|hunk| &hunk.lines)
            .filter(|line| line.new_number.is_some() && line.old_number.is_none())
            .map(|line| line.text.clone())
            .collect(),
        other => panic!("expected a text diff: {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_preview_file_has_a_diff_until_the_preview_is_replaced_or_applied() {
    let env = Env::new().await;
    let (id, worker) = finished_manual(&env).await;
    let preview = env.core.preview_apply(id, Some(worker)).await.unwrap();
    assert!(preview.as_of > 0);

    let file = env
        .core
        .get_apply_diff(
            id,
            Some(worker),
            preview.token.clone(),
            "hello.txt".into(),
            None,
        )
        .await
        .unwrap();
    assert_eq!(file.path, "hello.txt");
    assert_eq!(file.as_of, preview.as_of);
    let ApplyFileView::Write { diff, combined } = file.view else {
        panic!("a new file is written");
    };
    assert!(!combined);
    assert_eq!(diff.change, CodeChange::Added);
    assert_eq!(added_lines(&diff), ["hello"]);

    // The whole file of the one view asked for.
    let whole = env
        .core
        .get_apply_diff(
            id,
            Some(worker),
            preview.token.clone(),
            "hello.txt".into(),
            Some(ApplyDiffView::Write),
        )
        .await
        .unwrap();
    let ApplyFileView::Write { diff, .. } = whole.view else {
        panic!("a new file is written");
    };
    assert!(matches!(
        diff.body,
        CodeDiffBody::Text {
            whole_file: true,
            ..
        }
    ));

    // The edit after the preview does not change what the preview shows (rule 41).
    env.repo.write("hello.txt", b"mine\n");
    let again = env
        .core
        .get_apply_diff(
            id,
            Some(worker),
            preview.token.clone(),
            "hello.txt".into(),
            None,
        )
        .await
        .unwrap();
    assert_eq!(again.as_of, preview.as_of);
    assert!(matches!(again.view, ApplyFileView::Write { .. }));

    let unknown = env
        .core
        .get_apply_diff(
            id,
            Some(worker),
            preview.token.clone(),
            "nope.txt".into(),
            None,
        )
        .await
        .unwrap_err();
    assert_eq!(unknown.code, ApiErrorCode::NotFound, "{unknown:?}");
    let stale = env
        .core
        .get_apply_diff(id, Some(worker), "stale".into(), "hello.txt".into(), None)
        .await
        .unwrap_err();
    assert_eq!(stale.code, ApiErrorCode::PreviewExpired, "{stale:?}");

    // Nothing was written to the folder or the log by the diff calls.
    assert!(
        env.core
            .get_orchestration(id)
            .await
            .unwrap()
            .applies
            .is_empty()
    );
    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_applied_preview_expires_and_a_clean_apply_records_no_confirmation() {
    let env = Env::new().await;
    let (id, worker) = finished_manual(&env).await;
    let preview = env.core.preview_apply(id, Some(worker)).await.unwrap();

    // Counts sent for a preview without conflicts change nothing: the apply is clean.
    let ApplyOutcome::Applied { apply } = env
        .core
        .apply(
            id,
            Some(worker),
            preview.token.clone(),
            Some(MarkersConfirmation::of(&preview.conflicts)),
        )
        .await
        .unwrap()
    else {
        panic!("a clean preview applies");
    };
    assert_eq!(apply.mode, ApplyMode::Clean);
    assert_eq!(apply.conflicts_confirmed_at, None);

    let expired = env
        .core
        .get_apply_diff(id, Some(worker), preview.token, "hello.txt".into(), None)
        .await
        .unwrap_err();
    assert_eq!(expired.code, ApiErrorCode::PreviewExpired, "{expired:?}");
    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn markers_are_written_only_with_the_counts_of_the_preview() {
    let env = Env::new().await;
    let (id, worker) = finished_manual(&env).await;
    env.repo.write("hello.txt", b"mine\n");
    let preview = env.core.preview_apply(id, Some(worker)).await.unwrap();
    assert_eq!(preview.conflicts.len(), 1);
    let conflict = &preview.conflicts[0];
    assert_eq!(conflict.resolution, ConflictResolution::Markers);
    assert_eq!(conflict.agent_version, None);
    assert_eq!(
        MarkersConfirmation::of(&preview.conflicts),
        MarkersConfirmation {
            with_markers: 1,
            keep_yours: 0
        }
    );

    // The three views of the conflicting file.
    let file = env
        .core
        .get_apply_diff(
            id,
            Some(worker),
            preview.token.clone(),
            "hello.txt".into(),
            None,
        )
        .await
        .unwrap();
    let ApplyFileView::Conflict {
        conflict,
        markers,
        agents,
        ..
    } = file.view
    else {
        panic!("a file both sides added conflicts");
    };
    assert_eq!(conflict.path, "hello.txt");
    assert_eq!(added_lines(&agents), ["hello"]);
    let MarkersView::WithMarkers { diff, marker_lines } = *markers else {
        panic!("a both-added file gets markers");
    };
    assert!(marker_lines >= 3, "{marker_lines}");
    assert!(
        added_lines(&diff)
            .iter()
            .any(|line| line.starts_with("<<<<<<<"))
    );

    // No confirmation: the conflicts stop the apply and nothing is written.
    let outcome = env
        .core
        .apply(id, Some(worker), preview.token.clone(), None)
        .await
        .unwrap();
    assert!(
        matches!(outcome, ApplyOutcome::Conflicts { .. }),
        "{outcome:?}"
    );
    // The `conflicts` outcome keeps the preview for its diffs.
    env.core
        .get_apply_diff(
            id,
            Some(worker),
            preview.token.clone(),
            "hello.txt".into(),
            None,
        )
        .await
        .unwrap();

    // Counts that are not the preview's groups: refused, nothing written.
    let wrong = env
        .core
        .apply(
            id,
            Some(worker),
            preview.token.clone(),
            Some(MarkersConfirmation {
                with_markers: 0,
                keep_yours: 1,
            }),
        )
        .await
        .unwrap_err();
    assert_eq!(wrong.code, ApiErrorCode::InvalidInput, "{wrong:?}");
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

    // A stale token voids the confirmation: the new preview comes back, nothing is written.
    let stale = env
        .core
        .apply(
            id,
            Some(worker),
            "stale".into(),
            Some(MarkersConfirmation::of(&preview.conflicts)),
        )
        .await
        .unwrap();
    assert!(matches!(stale, ApplyOutcome::Changed { .. }), "{stale:?}");
    assert_eq!(
        std::fs::read_to_string(env.repo.path().join("hello.txt")).unwrap(),
        "mine\n"
    );

    // The matching counts write the markers and record when they were confirmed.
    let before = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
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
        panic!("the confirmed markers are written");
    };
    assert_eq!(apply.mode, ApplyMode::ConflictMarkers);
    let confirmed = apply.conflicts_confirmed_at.expect("confirmed");
    assert!(confirmed >= before, "{confirmed} < {before}");
    assert_eq!(confirmed, apply.created_at);
    assert!(
        std::fs::read_to_string(env.repo.path().join("hello.txt"))
            .unwrap()
            .contains("<<<<<<<")
    );
    let detail = env.core.get_orchestration(id).await.unwrap();
    assert_eq!(
        detail.applies[0].conflicts_confirmed_at,
        Some(apply.created_at)
    );
    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worker_result_has_a_diff_and_the_methods_work_through_dispatch() {
    let env = Env::new().await;
    let (id, worker) = finished_manual(&env).await;

    let change = env
        .core
        .get_change_diff(
            id,
            ChangeSource::Worker { worker_id: worker },
            "hello.txt".into(),
            false,
        )
        .await
        .unwrap();
    assert_eq!(change.diff.change, CodeChange::Added);
    assert_eq!(added_lines(&change.diff), ["hello"]);
    assert_ne!(change.read_from, DiffReadFrom::None);
    assert!(!change.uncommitted_unavailable);

    let missing = env
        .core
        .get_change_diff(
            id,
            ChangeSource::Worker { worker_id: worker },
            "nope.txt".into(),
            false,
        )
        .await
        .unwrap_err();
    assert_eq!(missing.code, ApiErrorCode::NotFound, "{missing:?}");

    // The same calls as wire requests.
    let response = env
        .core
        .dispatch(ApiRequest::GetChangeDiff(GetChangeDiffParams {
            orchestration_id: id,
            source: ChangeSource::Worker { worker_id: worker },
            path: "hello.txt".into(),
            whole_file: true,
        }))
        .await
        .unwrap();
    let ApiResponse::GetChangeDiff(whole) = response else {
        panic!("answers with the same method");
    };
    assert!(matches!(
        whole.diff.body,
        CodeDiffBody::Text {
            whole_file: true,
            ..
        }
    ));

    let preview = env.core.preview_apply(id, Some(worker)).await.unwrap();
    let response = env
        .core
        .dispatch(ApiRequest::GetApplyDiff(GetApplyDiffParams {
            orchestration_id: id,
            worker_id: Some(worker),
            token: preview.token,
            path: "hello.txt".into(),
            whole_file: None,
        }))
        .await
        .unwrap();
    assert!(matches!(response, ApiResponse::GetApplyDiff(_)));
    let error: ApiError = env
        .core
        .dispatch(ApiRequest::GetApplyDiff(GetApplyDiffParams {
            orchestration_id: id,
            worker_id: Some(worker),
            token: "stale".into(),
            path: "hello.txt".into(),
            whole_file: None,
        }))
        .await
        .unwrap_err();
    assert_eq!(error.code, ApiErrorCode::PreviewExpired);
    env.shutdown().await;
}
