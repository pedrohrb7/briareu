//! The wire format of the leader methods: requests and responses keep their method tags and
//! survive JSON round trips, with the field names remote clients depend on.

mod api_support;
mod support;

use api_support::{Env, call, end_turn, leader_scenario, wait_detail};
use orquestra_core::api::{
    ApiError, ApiErrorCode, ApiRequest, ApiResponse, LogBatch, MergeOutcome, MergeStatus,
    OrchestrationDetail, StreamMessage,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

const ID: &str = "6f1d2c3b-0000-4000-8000-000000000001";

fn round_trip<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(value: &Value) -> T {
    let parsed: T = serde_json::from_value(value.clone()).expect("deserializes");
    assert_eq!(
        &serde_json::to_value(&parsed).unwrap(),
        value,
        "the shape changed"
    );
    parsed
}

#[test]
fn every_leader_request_has_its_method_tag_and_params() {
    let cases = [
        (
            "create_leader_orchestration",
            json!({"goal": "g", "repo_path": "/r", "leader": {"provider": "claude_code"}, "concurrency": null, "model": null, "allowed_commands": [], "bypass_permissions": false, "confirm_dirty": false}),
        ),
        (
            "get_plan_version",
            json!({"orchestration_id": ID, "version": 2}),
        ),
        (
            "approve_plan",
            json!({"orchestration_id": ID, "version": 2, "edited": {"subtasks": [{"key": "a", "title": "t", "brief": "b", "depends_on": [], "rerun": false}]}}),
        ),
        (
            "reject_plan",
            json!({"orchestration_id": ID, "version": 2, "feedback": "no"}),
        ),
        (
            "answer_question",
            json!({"question_id": ID, "answer": "yes"}),
        ),
        (
            "send_leader_message",
            json!({"orchestration_id": ID, "text": "hi"}),
        ),
        (
            "approve_result",
            json!({"orchestration_id": ID, "summary_id": ID}),
        ),
        (
            "request_changes",
            json!({"orchestration_id": ID, "summary_id": ID, "feedback": "more"}),
        ),
        ("get_merge_status", json!({"orchestration_id": ID})),
        ("merge_into_base", json!({"orchestration_id": ID})),
        ("restart_leader", json!({"orchestration_id": ID})),
        ("cancel_orchestration", json!({"orchestration_id": ID})),
    ];
    for (method, params) in cases {
        let wire = json!({"method": method, "params": params});
        let parsed: ApiRequest = serde_json::from_value(wire.clone())
            .unwrap_or_else(|error| panic!("{method}: {error}"));
        let back = serde_json::to_value(&parsed).unwrap();
        assert_eq!(back["method"], method);
        // Optional fields may be written as absent or null; the rest is exact.
        let again: ApiRequest = serde_json::from_value(back).unwrap();
        assert_eq!(again, parsed, "{method}");
    }
}

#[test]
fn optional_request_fields_may_be_left_out() {
    let minimal = json!({"method": "create_leader_orchestration", "params": {
        "goal": "g", "repo_path": "/r", "leader": {"provider": "claude_code"}}});
    let ApiRequest::CreateLeaderOrchestration(input) = serde_json::from_value(minimal).unwrap()
    else {
        panic!("wrong variant");
    };
    assert_eq!(input.leader.model, None);
    assert_eq!(input.concurrency, None);
    assert!(!input.bypass_permissions && !input.confirm_dirty);
    let approve: ApiRequest = serde_json::from_value(
        json!({"method": "approve_plan", "params": {"orchestration_id": ID, "version": 1}}),
    )
    .unwrap();
    assert!(matches!(approve, ApiRequest::ApprovePlan(p) if p.edited.is_none()));
}

#[test]
fn merge_views_and_error_codes_have_stable_names() {
    let status = json!({"target_branch": "main", "orchestration_branch": "orquestra/x-1",
        "available": false, "blocker": {"kind": "dirty_tree", "count": 2, "paths": ["a", "b"]},
        "merged_at": null, "merge_commit": null});
    let parsed: MergeStatus = round_trip(&status);
    assert!(!parsed.available);
    let outcome = json!({"merged": false, "commit": null, "blocker": null, "conflicts": ["a.txt"]});
    round_trip::<MergeOutcome>(&outcome);
    let response = json!({"method": "merge_into_base", "result": outcome});
    assert!(matches!(
        round_trip::<ApiResponse>(&response),
        ApiResponse::MergeIntoBase(_)
    ));

    for (code, name) in [
        (ApiErrorCode::LeaderUnavailable, "leader_unavailable"),
        (
            ApiErrorCode::OrchestrationBranchMissing,
            "orchestration_branch_missing",
        ),
        (
            ApiErrorCode::OrchestrationBranchChanged,
            "orchestration_branch_changed",
        ),
        (ApiErrorCode::RepoNotFound, "repo_not_found"),
        (ApiErrorCode::Conflict, "conflict"),
    ] {
        let error = ApiError {
            code,
            message: "m".into(),
            fields: Vec::new(),
            details: None,
        };
        let wire = serde_json::to_value(&error).unwrap();
        assert_eq!(wire["code"], name);
        assert_eq!(serde_json::from_value::<ApiError>(wire).unwrap(), error);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_live_leader_detail_and_batch_survive_json_with_the_wire_names() {
    let env = Env::new().await;
    let scenario = leader_scenario(vec![
        call("ask_user", json!({"question": "Which?", "suggestion": "A"})),
        end_turn(),
    ]);
    let id = env.create_leader(&scenario).await.summary.id;
    let detail = wait_detail(&env.core, id, "the question", |d| !d.questions.is_empty()).await;
    let wire = serde_json::to_value(&detail).unwrap();
    assert_eq!(round_trip::<OrchestrationDetail>(&wire), detail);
    assert_eq!(wire["questions"][0]["ref"], "q1");
    assert_eq!(wire["questions"][0]["suggestion"], "A");
    assert_eq!(wire["summary"]["mode"], "leader");
    assert_eq!(wire["summary"]["needs_user"]["questions"], json!(["q1"]));
    assert_eq!(wire["workers"][0]["role"], "leader");
    assert!(wire["workers"][0]["task_id"].is_null());

    let mut subscription =
        api_support::subscribe(&env.core, 0, orquestra_core::api::EntryScope::All).await;
    let messages = api_support::read_until(&mut subscription, |m| {
        matches!(m, StreamMessage::CaughtUp { .. })
    })
    .await;
    for message in &messages {
        let wire = serde_json::to_value(message).unwrap();
        assert_eq!(&round_trip::<StreamMessage>(&wire), message);
        if let StreamMessage::Batch(LogBatch { questions, .. }) = message {
            assert!(questions.iter().all(|q| q.reference == "q1"));
        }
    }
    env.shutdown().await;
}
