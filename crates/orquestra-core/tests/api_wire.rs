//! The wire format: every request is answered by the response of the same method, and the
//! messages survive JSON round trips with the exact shape remote clients will depend on.

mod api_support;
mod support;

use api_support::{Env, fixture_cost, fixture_task, wait_finished};
use orquestra_core::api::{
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
        "/nonexistent/orquestra-agent",
        "orquestra-no-such-program-anywhere",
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
