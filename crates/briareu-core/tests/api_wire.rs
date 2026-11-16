//! The wire format: every request is answered by the response of the same method, and the
//! messages survive JSON round trips with the exact shape remote clients will depend on.

mod api_support;
mod support;

use api_support::{Env, fixture_cost, fixture_task, wait_finished};
use briareu_core::api::{
    ApiError, ApiErrorCode, ApiErrorDetails, ApiRequest, ApiResponse, CancelWorkerParams,
    EntryScope, FieldError, GetLogEntryParams, GetOrchestrationParams, GetRawLineParams,
    GetRawLinesParams, GetWorkerLogParams, PreflightRepositoryParams, StreamMessage,
    SubscribeRequest, SubscriptionId,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

fn round_trip<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(value: &T) -> Value {
    let json = serde_json::to_value(value).expect("serializes");
    let text = serde_json::to_string(&json).unwrap();
    let back: T = serde_json::from_str(&text).expect("deserializes");
    assert_eq!(&back, value, "round trip changed the value: {text}");
    json
}

fn method(response: &ApiResponse) -> String {
    serde_json::to_value(response).unwrap()["method"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn every_request_gets_the_response_with_the_same_method_tag() {
    let env = Env::new().await;
    let repo = env.repo.path().display().to_string();
    let created = env
        .core
        .dispatch(ApiRequest::CreateOrchestration(
            env.input(vec![fixture_task("a", "bash_tool.jsonl")], 1),
        ))
        .await
        .unwrap();
    let ApiResponse::CreateOrchestration(detail) = &created else {
        panic!("wrong response: {created:?}");
    };
    let (id, worker) = (detail.summary.id, detail.workers[0].id);
    wait_finished(&env.core, id).await;

    let requests = vec![
        ApiRequest::AppInfo,
        ApiRequest::PreflightRepository(PreflightRepositoryParams { path: repo }),
        ApiRequest::ListOrchestrations,
        ApiRequest::GetOrchestration(GetOrchestrationParams { id }),
        ApiRequest::GetWorkerLog(GetWorkerLogParams {
            worker_id: worker,
            after_seq: 0,
            limit: 10,
        }),
        ApiRequest::GetLogEntry(GetLogEntryParams {
            worker_id: worker,
            seq: 1,
        }),
        ApiRequest::GetRawLines(GetRawLinesParams {
            worker_id: worker,
            after_line_seq: 0,
            limit: 10,
        }),
        ApiRequest::GetRawLine(GetRawLineParams {
            worker_id: worker,
            line_seq: 1,
        }),
    ];
    let mut tags = vec![method(&created)];
    for request in requests {
        let expected = serde_json::to_value(&request).unwrap()["method"].clone();
        let response = env.core.dispatch(request.clone()).await.expect("answers");
        assert_eq!(method(&response), expected.as_str().unwrap());
        // The request and the response both survive JSON.
        round_trip(&request);
        round_trip(&response);
        tags.push(method(&response));
    }
    // cancel_worker on a final worker is a conflict, still through the same path.
    let cancel = ApiRequest::CancelWorker(CancelWorkerParams { worker_id: worker });
    round_trip(&cancel);
    assert_eq!(
        env.core.dispatch(cancel).await.unwrap_err().code,
        ApiErrorCode::Conflict
    );
    tags.sort();
    tags.dedup();
    assert_eq!(tags.len(), 9, "{tags:?}");
    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cancel_worker_answers_with_its_own_method() {
    let env = Env::new().await;
    let detail = env
        .create(
            vec![api_support::scenario_task("a", &json!({ "hang": true }))],
            1,
        )
        .await;
    let worker = detail.workers[0].id;

    let response = env
        .core
        .dispatch(ApiRequest::CancelWorker(CancelWorkerParams {
            worker_id: worker,
        }))
        .await
        .unwrap();

    assert_eq!(method(&response), "cancel_worker");
    round_trip(&response);
    wait_finished(&env.core, detail.summary.id).await;
    env.shutdown().await;
}

#[test]
fn request_json_shape_is_method_and_params() {
    let request = ApiRequest::GetWorkerLog(GetWorkerLogParams {
        worker_id: "11111111-1111-4111-8111-111111111111".parse().unwrap(),
        after_seq: 5,
        limit: 100,
    });

    assert_eq!(
        round_trip(&request),
        json!({
            "method": "get_worker_log",
            "params": {
                "worker_id": "11111111-1111-4111-8111-111111111111",
                "after_seq": 5,
                "limit": 100
            }
        })
    );
    assert_eq!(
        round_trip(&ApiRequest::AppInfo),
        json!({ "method": "app_info" })
    );
    // A client may also send `params: null` for a method without parameters.
    let parsed: ApiRequest =
        serde_json::from_value(json!({ "method": "list_orchestrations", "params": null })).unwrap();
    assert_eq!(parsed, ApiRequest::ListOrchestrations);
    // Omitted optional fields of a new orchestration take their defaults.
    let parsed: ApiRequest = serde_json::from_value(json!({
        "method": "create_orchestration",
        "params": { "goal": "g", "repo_path": "/r", "tasks": [{ "title": "t", "brief": "b" }] }
    }))
    .unwrap();
    let ApiRequest::CreateOrchestration(input) = parsed else {
        panic!("wrong request");
    };
    assert!(!input.confirm_dirty && !input.bypass_permissions && input.concurrency.is_none());
    assert!(
        serde_json::from_value::<ApiRequest>(json!({ "method": "nope" })).is_err(),
        "unknown methods are refused"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn response_json_shape_is_method_and_result() {
    let env = Env::new().await;
    let detail = env
        .create(vec![fixture_task("a", "bash_tool.jsonl")], 1)
        .await;
    let id = detail.summary.id;
    wait_finished(&env.core, id).await;

    let response = env
        .core
        .dispatch(ApiRequest::GetOrchestration(GetOrchestrationParams { id }))
        .await
        .unwrap();

    let json = round_trip(&response);
    assert_eq!(json["method"], "get_orchestration");
    let result = &json["result"];
    assert!(result["cursor"].as_u64().unwrap() > 0);
    let summary = &result["summary"];
    assert_eq!(summary["id"], id.to_string());
    assert_eq!(summary["state"], "finished");
    assert_eq!(summary["permission_mode"], "accept_edits");
    assert_eq!(summary["worker_counts"]["succeeded"], 1);
    assert_eq!(summary["repo_missing"], false);
    assert_eq!(
        summary["totals"]["cost_usd"],
        fixture_cost("bash_tool.jsonl")
    );
    assert_eq!(summary["totals"]["usage_is_estimate"], false);
    assert_eq!(summary["totals"]["cost_is_estimate"], false);
    let worker = &result["workers"][0];
    assert_eq!(worker["state"], "succeeded");
    assert_eq!(worker["title"], "a");
    assert_eq!(worker["usage_final"], true);
    assert_eq!(worker["changed_files"], json!([]));
    assert_eq!(result["tasks"][0]["slug"], "a");
    env.shutdown().await;
}

#[test]
fn errors_and_stream_messages_round_trip() {
    let error = ApiError {
        code: ApiErrorCode::DirtyTreeUnconfirmed,
        message: "dirty".into(),
        fields: vec![FieldError {
            field: "goal".into(),
            message: "empty".into(),
        }],
        details: Some(ApiErrorDetails::DirtyTree {
            dirty_count: 3,
            dirty_paths: vec!["a".into(), "b".into()],
        }),
    };
    assert_eq!(
        round_trip(&error),
        json!({
            "code": "dirty_tree_unconfirmed",
            "message": "dirty",
            "fields": [{ "field": "goal", "message": "empty" }],
            "details": { "kind": "dirty_tree", "dirty_count": 3, "dirty_paths": ["a", "b"] }
        })
    );
    // `fields` and `details` may be missing from an error sent by a simpler peer.
    let minimal: ApiError =
        serde_json::from_value(json!({ "code": "not_found", "message": "m" })).unwrap();
    assert!(minimal.fields.is_empty() && minimal.details.is_none());
    for code in [
        "invalid_input",
        "repo_not_found",
        "repo_not_git",
        "repo_bare",
        "repo_no_commits",
        "dirty_tree_unconfirmed",
        "git_unavailable",
        "not_found",
        "conflict",
        "shutting_down",
        "internal",
    ] {
        let parsed: ApiErrorCode = serde_json::from_value(json!(code)).unwrap();
        assert_eq!(serde_json::to_value(parsed).unwrap(), json!(code));
    }

    let caught_up = StreamMessage::CaughtUp { cursor: 42 };
    assert_eq!(
        round_trip(&caught_up),
        json!({ "type": "caught_up", "cursor": 42 })
    );

    let request = SubscribeRequest {
        from: 7,
        entries: EntryScope::Worker {
            id: "11111111-1111-4111-8111-111111111111".parse().unwrap(),
        },
    };
    assert_eq!(
        round_trip(&request),
        json!({ "from": 7, "entries": { "scope": "worker", "id": "11111111-1111-4111-8111-111111111111" } })
    );
    assert_eq!(round_trip(&EntryScope::None), json!({ "scope": "none" }));
    assert_eq!(round_trip(&SubscriptionId(9)), json!(9));
}

#[tokio::test(flavor = "multi_thread")]
async fn batches_survive_json() {
    let env = Env::new().await;
    let detail = env
        .create(vec![fixture_task("a", "write_edit.jsonl")], 1)
        .await;
    wait_finished(&env.core, detail.summary.id).await;
    let mut subscription = api_support::subscribe(&env.core, 0, EntryScope::All).await;

    let messages = api_support::read_until(&mut subscription, |m| {
        matches!(m, StreamMessage::CaughtUp { .. })
    })
    .await;

    assert!(messages.len() >= 2);
    for message in &messages {
        let json = round_trip(message);
        assert!(json["type"] == "batch" || json["type"] == "caught_up");
    }
    let StreamMessage::Batch(batch) = &messages[0] else {
        panic!("a batch comes first");
    };
    let json = serde_json::to_value(&messages[0]).unwrap();
    assert_eq!(json["cursor"], batch.cursor);
    assert_eq!(json["entries"][0]["body"]["source"], "runner");
    assert_eq!(
        json["entries"][0]["body"]["record"]["kind"],
        "state_changed"
    );
    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn app_info_reports_version_limits_directories_and_tools() {
    let env = Env::new().await;

    let info = env.core.app_info().await.unwrap();

    assert_eq!(info.version, env!("CARGO_PKG_VERSION"));
    assert_eq!(info.host.os, std::env::consts::OS);
    assert!(!info.host.hostname.is_empty());
    let data = std::path::Path::new(&info.host.data_dir);
    assert!(data.is_absolute() && data.ends_with(env.data.path().file_name().unwrap()));
    assert_eq!(
        std::path::Path::new(&info.host.worktrees_dir),
        data.join("worktrees")
    );
    assert_eq!(info.limits.concurrency.min, 1);
    assert_eq!(info.limits.concurrency.max, 8);
    assert_eq!(info.limits.concurrency.default, 4);
    assert_eq!(info.limits.title_max, 120);
    assert_eq!(info.limits.brief_max, 100_000);
    assert_eq!(info.limits.goal_max, 4000);
    assert_eq!(info.limits.tasks_max, 50);
    assert_eq!(info.limits.allowed_commands_max, 50);
    assert_eq!(info.limits.allowed_command_max, 200);
    assert!(
        info.tools
            .git_version
            .is_some_and(|v| v.starts_with("git version"))
    );
    // The fake agent is an executable path.
    assert!(info.tools.claude_found);
    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn claude_found_is_false_for_a_missing_program() {
    for program in [
        "/nonexistent/briareu-agent",
        "briareu-no-such-program-anywhere",
    ] {
        let env = Env::with(|config| config.claude_program = program.into()).await;
        assert!(
            !env.core.app_info().await.unwrap().tools.claude_found,
            "{program}"
        );
        env.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn claude_found_searches_path_for_a_bare_name() {
    // git is required by every test here, so it is on PATH.
    let env = Env::with(|config| config.claude_program = "git".into()).await;
    assert!(env.core.app_info().await.unwrap().tools.claude_found);
    env.shutdown().await;
}

#[test]
fn apply_types_round_trip_with_the_wire_shape() {
    use briareu_core::api::{
        ApplyBlocker, ApplyParams, DismissNoticeParams, GitReach, HeadChange, MarkersConfirmation,
        NoticeKind, NoticeView, PreviewApplyParams, RefChange, RefChangeKind, SandboxSupport,
        UndoApplyParams,
    };

    let id = "00000000-0000-4000-8000-0000000000aa";
    let requests = [
        ApiRequest::PreviewApply(PreviewApplyParams {
            orchestration_id: id.parse().unwrap(),
            worker_id: None,
        }),
        ApiRequest::Apply(ApplyParams {
            orchestration_id: id.parse().unwrap(),
            worker_id: Some(id.parse().unwrap()),
            token: "t".into(),
            conflict_markers: Some(MarkersConfirmation {
                with_markers: 1,
                keep_yours: 2,
            }),
        }),
        ApiRequest::UndoApply(UndoApplyParams {
            orchestration_id: id.parse().unwrap(),
            apply_id: id.parse().unwrap(),
        }),
        ApiRequest::DismissNotice(DismissNoticeParams {
            orchestration_id: id.parse().unwrap(),
            notice_id: id.parse().unwrap(),
        }),
    ];
    let methods: Vec<_> = requests
        .iter()
        .map(|r| round_trip(r)["method"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        methods,
        ["preview_apply", "apply", "undo_apply", "dismiss_notice"]
    );
    // `worker_id` may be left out.
    let parsed: ApiRequest = serde_json::from_value(
        json!({"method": "preview_apply", "params": {"orchestration_id": id}}),
    )
    .unwrap();
    assert_eq!(parsed, requests[0]);

    for kind in [
        NoticeKind::ConflictMarkers,
        NoticeKind::GitRemoteCommand,
        NoticeKind::RepositoryChanged,
        NoticeKind::RepositoryUnchecked,
    ] {
        let notice = NoticeView {
            id: id.parse().unwrap(),
            orchestration_id: id.parse().unwrap(),
            kind,
            worker_id: id.parse().unwrap(),
            apply_id: None,
            files: vec!["a.txt".into()],
            command: Some("git push".into()),
            reach: Some(GitReach::Remote { op: "push".into() }),
            refs: vec![RefChange {
                name: "refs/heads/x".into(),
                change: RefChangeKind::Moved,
                from: Some("a".into()),
                to: Some("b".into()),
            }],
            head: Some(HeadChange {
                from: "refs/heads/main".into(),
                to: "refs/heads/x".into(),
            }),
            message: Some("could not read refs".into()),
            created_at: 1,
            dismissed_at: None,
            last_event_id: 2,
        };
        let json = round_trip(&notice);
        assert_eq!(json["kind"], serde_json::to_value(kind).unwrap());
        assert_eq!(json["refs"][0]["change"], "moved");
        assert_eq!(json["head"]["to"], "refs/heads/x");
        assert_eq!(json["message"], "could not read refs");
    }

    for blocker in [
        ApplyBlocker::NothingToApply,
        ApplyBlocker::OperationInProgress {
            operation: "rebase".into(),
        },
        ApplyBlocker::NotApplicable { reason: "r".into() },
        ApplyBlocker::NotLastApply,
    ] {
        let details = ApiErrorDetails::ApplyBlocked { blocker };
        let error = ApiError {
            code: ApiErrorCode::ApplyBlocked,
            message: "m".into(),
            fields: Vec::new(),
            details: Some(details),
        };
        let json = round_trip(&error);
        assert_eq!(json["code"], "apply_blocked");
        assert_eq!(json["details"]["kind"], "apply_blocked");
    }
    assert_eq!(
        round_trip(&ApiErrorCode::ApplyFailed),
        json!("apply_failed")
    );
    assert_eq!(round_trip(&ApiErrorCode::GitTimeout), json!("git_timeout"));
    assert_eq!(
        round_trip(&ApiErrorCode::PreviewExpired),
        json!("preview_expired")
    );
    assert_eq!(
        round_trip(&SandboxSupport::Missing {
            packages: vec!["bubblewrap".into()]
        }),
        json!({"kind": "missing", "packages": ["bubblewrap"]})
    );
    assert_eq!(
        round_trip(&SandboxSupport::Available),
        json!({"kind": "available"})
    );
    assert_eq!(
        round_trip(&SandboxSupport::UnsupportedPlatform),
        json!({"kind": "unsupported_platform"})
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn app_info_reports_the_sandbox_and_the_claude_version() {
    let env = Env::new().await;
    let before = env.core.app_info().await.unwrap();
    assert_eq!(before.tools.claude_version, None);
    let json = serde_json::to_value(&before.tools).unwrap();
    assert!(json["sandbox"]["kind"].is_string());
    let created = env
        .create(vec![fixture_task("a", "bash_tool.jsonl")], 1)
        .await;
    wait_finished(&env.core, created.summary.id).await;
    let after = env.core.app_info().await.unwrap();
    assert!(after.tools.claude_version.is_some());
    env.shutdown().await;
}

#[test]
fn diff_types_round_trip_with_the_wire_shape() {
    use briareu_core::api::{
        ApplyConflict, ApplyDiffView, ApplyFileDiff, ApplyFileView, ChangeDiff, ChangeSource,
        CodeChange, CodeDiff, CodeDiffBody, ConflictKind, ConflictResolution, DiffReadFrom,
        GetApplyDiffParams, GetChangeDiffParams, MarkersConfirmation, MarkersView, SideAction,
        SideChange,
    };

    let id = "00000000-0000-4000-8000-0000000000aa";
    let diff = |path: &str| CodeDiff {
        path: path.into(),
        old_path: None,
        change: CodeChange::Modified,
        old: None,
        new: None,
        mode: None,
        added: Some(1),
        removed: Some(0),
        body: CodeDiffBody::NoTextChange,
    };
    let requests = [
        ApiRequest::GetApplyDiff(GetApplyDiffParams {
            orchestration_id: id.parse().unwrap(),
            worker_id: None,
            token: "t".into(),
            path: "a.txt".into(),
            whole_file: Some(ApplyDiffView::Markers),
        }),
        ApiRequest::GetChangeDiff(GetChangeDiffParams {
            orchestration_id: id.parse().unwrap(),
            source: ChangeSource::Worker {
                worker_id: id.parse().unwrap(),
            },
            path: "a.txt".into(),
            whole_file: false,
        }),
        ApiRequest::GetChangeDiff(GetChangeDiffParams {
            orchestration_id: id.parse().unwrap(),
            source: ChangeSource::Branch {
                summary_id: id.parse().unwrap(),
            },
            path: "b.txt".into(),
            whole_file: true,
        }),
    ];
    let json = round_trip(&requests[0]);
    assert_eq!(json["method"], "get_apply_diff");
    assert_eq!(json["params"]["whole_file"], "markers");
    let json = round_trip(&requests[1]);
    assert_eq!(json["params"]["source"]["kind"], "worker");
    assert_eq!(
        round_trip(&requests[2])["params"]["source"]["kind"],
        "branch"
    );
    // `worker_id` and `whole_file` may be left out.
    let parsed: ApiRequest = serde_json::from_value(json!({"method": "get_apply_diff", "params":
        {"orchestration_id": id, "token": "t", "path": "a"}}))
    .unwrap();
    assert!(matches!(parsed, ApiRequest::GetApplyDiff(p) if p.whole_file.is_none()));

    let conflict = ApplyConflict {
        path: "a.txt".into(),
        old_path: None,
        kind: ConflictKind::SameLines,
        yours: SideChange {
            action: SideAction::Modified,
            to: None,
        },
        agent: SideChange {
            action: SideAction::Modified,
            to: None,
        },
        resolution: ConflictResolution::KeepYours,
        agent_version: Some("branch briareu/x".into()),
    };
    let json = round_trip(&conflict);
    assert_eq!(json["resolution"], "keep_yours");
    assert_eq!(json["agent_version"], "branch briareu/x");
    assert_eq!(
        MarkersConfirmation::of(std::slice::from_ref(&conflict)),
        MarkersConfirmation {
            with_markers: 0,
            keep_yours: 1
        }
    );

    let responses = [
        ApiResponse::GetApplyDiff(ApplyFileDiff {
            path: "a.txt".into(),
            as_of: 5,
            view: ApplyFileView::Write {
                diff: diff("a.txt"),
                combined: true,
            },
        }),
        ApiResponse::GetApplyDiff(ApplyFileDiff {
            path: "a.txt".into(),
            as_of: 5,
            view: ApplyFileView::AlreadyInFolder,
        }),
        ApiResponse::GetApplyDiff(ApplyFileDiff {
            path: "a.txt".into(),
            as_of: 5,
            view: ApplyFileView::Conflict {
                conflict: Box::new(conflict),
                yours: Box::new(diff("a.txt")),
                agents: Box::new(diff("a.txt")),
                markers: Box::new(MarkersView::KeepsYours {
                    agent_version: None,
                }),
            },
        }),
        ApiResponse::GetApplyDiff(ApplyFileDiff {
            path: "a.txt".into(),
            as_of: 5,
            view: ApplyFileView::Conflict {
                conflict: Box::new(ApplyConflict {
                    path: "a.txt".into(),
                    old_path: None,
                    kind: ConflictKind::BothAdded,
                    yours: SideChange {
                        action: SideAction::Added,
                        to: None,
                    },
                    agent: SideChange {
                        action: SideAction::Added,
                        to: None,
                    },
                    resolution: ConflictResolution::Markers,
                    agent_version: None,
                }),
                yours: Box::new(diff("a.txt")),
                agents: Box::new(diff("a.txt")),
                markers: Box::new(MarkersView::WithMarkers {
                    diff: diff("a.txt"),
                    marker_lines: 5,
                }),
            },
        }),
        ApiResponse::GetChangeDiff(ChangeDiff {
            diff: diff("a.txt"),
            read_from: DiffReadFrom::Commit {
                commit: "abc".into(),
            },
            uncommitted_unavailable: false,
        }),
        ApiResponse::GetChangeDiff(ChangeDiff {
            diff: diff("a.txt"),
            read_from: DiffReadFrom::None,
            uncommitted_unavailable: true,
        }),
    ];
    for response in &responses {
        round_trip(response);
    }
    let kinds: Vec<_> = responses
        .iter()
        .map(|r| round_trip(r)["result"]["view"]["kind"].clone())
        .take(4)
        .collect();
    assert_eq!(
        kinds,
        [
            json!("write"),
            json!("already_in_folder"),
            json!("conflict"),
            json!("conflict")
        ]
    );
    assert_eq!(
        round_trip(&responses[2])["result"]["view"]["markers"]["kind"],
        "keeps_yours"
    );
    assert_eq!(
        round_trip(&responses[3])["result"]["view"]["markers"]["kind"],
        "with_markers"
    );
    assert_eq!(
        round_trip(&responses[4])["result"]["read_from"],
        json!({"kind": "commit", "commit": "abc"})
    );
    assert_eq!(
        round_trip(&responses[5])["result"]["read_from"],
        json!({"kind": "none"})
    );
}

#[test]
fn first_commit_types_round_trip_with_the_wire_shape() {
    use briareu_core::api::{
        CancelFirstCommitPreviewParams, CancelledPreview, EntryKind, FirstCommitAction,
        FirstCommitBlocker, FirstCommitBrief, FirstCommitEntries, FirstCommitEntry,
        FirstCommitFailure, FirstCommitOffer, FirstCommitOutcome, FirstCommitPreview,
        FirstCommitStage, FlagKind, FlaggedEntry, GetFirstCommitEntriesParams, IdentityDefaults,
        MakeFirstCommitParams, PreviewFirstCommitParams, ProtectedFolder,
    };

    let offer = FirstCommitOffer::Offered {
        folder: "/p".into(),
        init: true,
    };
    assert_eq!(
        round_trip(&offer),
        json!({"kind": "offered", "folder": "/p", "init": true})
    );
    assert_eq!(
        round_trip(&FirstCommitOffer::InsideRepository { root: "/r".into() }),
        json!({"kind": "inside_repository", "root": "/r"})
    );
    assert_eq!(
        round_trip(&FirstCommitOffer::ProtectedFolder {
            reason: ProtectedFolder::DriveRoot
        }),
        json!({"kind": "protected_folder", "reason": "drive_root"})
    );
    for blocker in [
        FirstCommitBlocker::HasCommits,
        FirstCommitBlocker::InsideRepository { root: "/r".into() },
        FirstCommitBlocker::ProtectedFolder {
            reason: ProtectedFolder::Home,
        },
        FirstCommitBlocker::BareRepository,
    ] {
        let error = ApiError {
            code: ApiErrorCode::FirstCommitBlocked,
            message: "m".into(),
            fields: Vec::new(),
            details: Some(ApiErrorDetails::FirstCommitBlocked { blocker }),
        };
        let json = round_trip(&error);
        assert_eq!(json["code"], "first_commit_blocked");
        assert_eq!(json["details"]["kind"], "first_commit_blocked");
    }
    let failure = FirstCommitFailure {
        stage: FirstCommitStage::HookChangedFiles,
        message: "m".into(),
        output: "o".into(),
        initialized: true,
    };
    let json = round_trip(&ApiError {
        code: ApiErrorCode::FirstCommitFailed,
        message: "m".into(),
        fields: Vec::new(),
        details: Some(ApiErrorDetails::FirstCommitFailed { failure }),
    });
    assert_eq!(json["details"]["failure"]["stage"], "hook_changed_files");
    let json = round_trip(&ApiError {
        code: ApiErrorCode::RepoNotGit,
        message: "m".into(),
        fields: Vec::new(),
        details: Some(ApiErrorDetails::FirstCommitOffer { offer }),
    });
    assert_eq!(json["details"]["kind"], "first_commit_offer");
    assert_eq!(json["details"]["offer"]["kind"], "offered");
    assert_eq!(round_trip(&ApiErrorCode::Cancelled), json!("cancelled"));

    let entry = FirstCommitEntry {
        path: "src".into(),
        name: "src".into(),
        kind: EntryKind::Folder,
        files: 2,
        bytes: 30,
    };
    let preview = FirstCommitPreview {
        token: "t".into(),
        folder: "/p".into(),
        as_of: 5,
        action: FirstCommitAction::InitAndCommit,
        branch: "main".into(),
        message: "Initial commit".into(),
        identity: IdentityDefaults {
            name: Some("n".into()),
            email: None,
        },
        files: 2,
        bytes: 30,
        staged: 0,
        top_gitignore: false,
        folder_empty: false,
        nested_repositories: vec!["vendor".into()],
        top: vec![entry.clone()],
        flagged: vec![FlaggedEntry {
            kind: FlagKind::LargeCommit,
            path: None,
            files: 2,
            bytes: 30,
        }],
        flagged_omitted: 0,
    };
    let json = round_trip(&preview);
    assert_eq!(json["action"], "init_and_commit");
    assert_eq!(json["identity"]["email"], Value::Null);
    assert_eq!(json["flagged"][0]["kind"], "large_commit");
    let brief = FirstCommitBrief {
        commit: "abc".into(),
        branch: "main".into(),
        files: 2,
        made_at: 7,
    };
    assert_eq!(
        round_trip(&FirstCommitOutcome::Committed {
            first_commit: brief
        })["outcome"],
        "committed"
    );
    assert_eq!(
        round_trip(&FirstCommitOutcome::Changed {
            preview: Box::new(preview)
        })["preview"]["token"],
        "t"
    );
    assert_eq!(
        round_trip(&FirstCommitOutcome::AlreadyHasCommit {
            head_ref: None,
            head_commit: "h".into()
        }),
        json!({"outcome": "already_has_commit", "head_ref": null, "head_commit": "h"})
    );
    round_trip(&FirstCommitEntries {
        dir: "".into(),
        entries: vec![entry],
    });
    round_trip(&CancelledPreview { cancelled: true });
    for request in [
        ApiRequest::PreviewFirstCommit(PreviewFirstCommitParams {
            folder: "/p".into(),
        }),
        ApiRequest::GetFirstCommitEntries(GetFirstCommitEntriesParams {
            folder: "/p".into(),
            token: "t".into(),
            dir: "src".into(),
            recursive: true,
        }),
        ApiRequest::CancelFirstCommitPreview(CancelFirstCommitPreviewParams {
            folder: "/p".into(),
        }),
        ApiRequest::MakeFirstCommit(MakeFirstCommitParams {
            folder: "/p".into(),
            token: "t".into(),
            name: "n".into(),
            email: "e".into(),
            files_checked: true,
        }),
    ] {
        round_trip(&request);
    }
    assert_eq!(
        round_trip(&ApiRequest::PreviewFirstCommit(PreviewFirstCommitParams {
            folder: "/p".into()
        })),
        json!({"method": "preview_first_commit", "params": {"folder": "/p"}})
    );
}
