//! Agent configuration on the API (spec 7): the source of each role, what an agent loaded, the
//! defaults, the preflight notes and the two hints computed in the views.

mod api_support;
mod support;

use api_support::{
    Env, end_turn, fixture_task, leader_scenario, scenario_task, wait_detail, wait_finished,
};
use briareu_core::adapter::ConfigSource::{Isolated, Mine};
use briareu_core::api::{
    AgentDefaults, ApiRequest, ApiResponse, ConfigSources, NewLeaderOrchestration,
    OrchestratorRecord, PreflightRepositoryParams, SubagentRefusal, UserConfigNotes,
    UserConfigSupport, WorkerHint, WorkerView,
};
use briareu_core::event::{LoadedConfig, LoadedPlugin};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

fn round_trip<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(value: &T) -> Value {
    let json = serde_json::to_value(value).expect("serializes");
    let back: T = serde_json::from_value(json.clone()).expect("deserializes");
    assert_eq!(&back, value, "round trip changed the value: {json}");
    json
}

/// A `result` line whose permission denials name `tools`, printed before anything else.
fn result_denying(tools: &[&str]) -> String {
    let denials: Vec<Value> = tools
        .iter()
        .enumerate()
        .map(|(n, tool)| json!({ "tool_name": tool, "tool_use_id": format!("t{n}"), "tool_input": {} }))
        .collect();
    json!({
        "type": "result", "subtype": "success", "is_error": false, "result": "done",
        "session_id": "s", "total_cost_usd": 0.0,
        "usage": { "input_tokens": 1, "output_tokens": 1 },
        "permission_denials": denials,
    })
    .to_string()
}

async fn only_worker(env: &Env, mine: bool, scenario: &Value) -> WorkerView {
    let mut input = env.input(vec![scenario_task("a", scenario)], 1);
    if mine {
        input.workers_config = Mine;
    }
    let created = env.core.create_orchestration(input).await.unwrap();
    let detail = wait_finished(&env.core, created.summary.id).await;
    detail.workers.into_iter().next().expect("one worker")
}

// ---- the wire -----------------------------------------------------------------------------

#[test]
fn the_new_types_have_the_wire_shape_of_the_spec() {
    let defaults = AgentDefaults {
        leader: Isolated,
        workers: Mine,
    };
    assert_eq!(
        round_trip(&defaults),
        json!({ "leader": "isolated", "workers": "mine" })
    );
    assert_eq!(
        round_trip(&UserConfigSupport {
            provider: "claude_code".into(),
            supported: true
        }),
        json!({ "provider": "claude_code", "supported": true })
    );
    assert_eq!(
        round_trip(&ConfigSources {
            leader: None,
            workers: Mine
        }),
        json!({ "leader": null, "workers": "mine" })
    );
    assert_eq!(
        round_trip(&UserConfigNotes {
            left_out: vec!["CLAUDE.local.md".into()],
            left_out_more: 3,
            local_settings_load: false,
            isolated_agents: vec!["reviewer".into()],
            isolated_agents_more: 1,
        }),
        json!({
            "left_out": ["CLAUDE.local.md"], "left_out_more": 3, "local_settings_load": false,
            "isolated_agents": ["reviewer"], "isolated_agents_more": 1
        })
    );
    assert_eq!(
        round_trip(&WorkerHint::UsedYourConfiguration),
        json!({ "kind": "used_your_configuration" })
    );
    assert_eq!(
        round_trip(&WorkerHint::BriareuToolDenied {
            tool: "mcp__briareu__propose_plan".into()
        }),
        json!({ "kind": "briareu_tool_denied", "tool": "mcp__briareu__propose_plan" })
    );
    assert_eq!(
        round_trip(&OrchestratorRecord::SubagentRefused {
            tool_use_id: "t1".into(),
            agent: "reviewer".into(),
            reason: SubagentRefusal::UnknownDefinition,
        }),
        json!({
            "kind": "subagent_refused", "tool_use_id": "t1", "agent": "reviewer",
            "reason": "unknown_definition"
        })
    );
    let loaded = LoadedConfig {
        plugins: vec![
            LoadedPlugin {
                name: "mine".into(),
                builtin: false,
                path: Some("/p/mine".into()),
            },
            LoadedPlugin {
                name: "core".into(),
                builtin: true,
                path: None,
            },
        ],
        ..LoadedConfig::default()
    };
    let json = round_trip(&loaded);
    assert_eq!(json["plugins"][0]["path"], "/p/mine");
    assert_eq!(json["plugins"][1]["path"], Value::Null);
}

#[test]
fn a_source_left_out_of_the_input_is_isolated() {
    let leader: NewLeaderOrchestration = serde_json::from_value(json!({
        "goal": "g", "repo_path": "/r", "leader": { "provider": "claude_code" }
    }))
    .unwrap();
    assert_eq!(
        (leader.leader_config, leader.workers_config),
        (Isolated, Isolated)
    );
    let leader: NewLeaderOrchestration = serde_json::from_value(json!({
        "goal": "g", "repo_path": "/r", "leader": { "provider": "claude_code" },
        "leader_config": "mine"
    }))
    .unwrap();
    assert_eq!(
        (leader.leader_config, leader.workers_config),
        (Mine, Isolated)
    );
    round_trip(&leader);

    let ApiRequest::CreateOrchestration(manual) = serde_json::from_value(json!({
        "method": "create_orchestration",
        "params": { "goal": "g", "repo_path": "/r", "tasks": [], "workers_config": "mine" }
    }))
    .unwrap() else {
        panic!("wrong request");
    };
    assert_eq!(manual.workers_config, Mine);
    assert!(
        serde_json::from_value::<AgentDefaults>(json!({ "leader": "other", "workers": "mine" }))
            .is_err(),
        "an unknown value is refused"
    );
}

// ---- defaults and capabilities ------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn app_info_has_isolated_defaults_and_the_support_of_each_provider() {
    let env = Env::new().await;

    let info = env.core.app_info().await.unwrap();

    assert_eq!(info.agent_defaults, AgentDefaults::default());
    assert_eq!(
        info.user_config,
        [UserConfigSupport {
            provider: "claude_code".into(),
            supported: true
        }]
    );
    assert_eq!(
        info.user_config
            .iter()
            .map(|s| &s.provider)
            .collect::<Vec<_>>(),
        info.leaders.iter().map(|l| &l.provider).collect::<Vec<_>>()
    );
    let json = round_trip(&info);
    assert_eq!(
        json["agent_defaults"],
        json!({ "leader": "isolated", "workers": "isolated" })
    );
    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn set_agent_defaults_stores_and_the_next_app_info_returns_it() {
    let env = Env::new().await;
    let wanted = AgentDefaults {
        leader: Mine,
        workers: Mine,
    };

    let stored = env.core.set_agent_defaults(wanted).await.unwrap();

    assert_eq!(stored, wanted);
    assert_eq!(env.core.app_info().await.unwrap().agent_defaults, wanted);

    // The same call through the method-tagged wire.
    let request = ApiRequest::SetAgentDefaults(AgentDefaults {
        leader: Isolated,
        workers: Mine,
    });
    assert_eq!(
        round_trip(&request),
        json!({ "method": "set_agent_defaults", "params": { "leader": "isolated", "workers": "mine" } })
    );
    let response = env.core.dispatch(request).await.unwrap();
    assert!(matches!(&response, ApiResponse::SetAgentDefaults(d) if d.workers == Mine));
    assert_eq!(round_trip(&response)["method"], "set_agent_defaults");
    assert_eq!(
        env.core.app_info().await.unwrap().agent_defaults,
        AgentDefaults {
            leader: Isolated,
            workers: Mine
        }
    );
    // The preference is not an orchestration's source: a new one still takes its input.
    let created = env
        .create(vec![fixture_task("a", "bash_tool.jsonl")], 1)
        .await;
    assert_eq!(created.summary.config.workers, Isolated);
    wait_finished(&env.core, created.summary.id).await;
    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_preflight_carries_what_mine_leaves_out() {
    let env = Env::new().await;
    std::fs::write(env.repo.path().join(".gitignore"), "CLAUDE.local.md\n").unwrap();
    std::fs::write(env.repo.path().join("CLAUDE.local.md"), "mine").unwrap();
    std::fs::create_dir_all(env.repo.path().join(".claude/agents")).unwrap();
    std::fs::write(
        env.repo.path().join(".claude/agents/solo.md"),
        "---\nname: solo\nisolation: worktree\n---\nbody\n",
    )
    .unwrap();
    let path = env.repo.path().display().to_string();

    let preflight = env.core.preflight_repository(&path).await.unwrap();

    let notes = &preflight.user_config;
    assert!(
        notes.left_out.iter().any(|name| name == "CLAUDE.local.md"),
        "{notes:?}"
    );
    assert_eq!(notes.left_out_more, 0);
    assert_eq!(notes.isolated_agents, ["solo"]);
    assert_eq!(notes.isolated_agents_more, 0);
    let response = env
        .core
        .dispatch(ApiRequest::PreflightRepository(PreflightRepositoryParams {
            path,
        }))
        .await
        .unwrap();
    round_trip(&response);
    env.shutdown().await;
}

// ---- sources and what the agent loaded ------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn a_mine_manual_orchestration_shows_its_sources_and_what_the_worker_loaded() {
    let env = Env::new().await;
    let mut input = env.input(vec![fixture_task("mine", "mine_worker_init.jsonl")], 1);
    input.workers_config = Mine;
    let created = env.core.create_orchestration(input).await.unwrap();
    assert_eq!(
        created.summary.config,
        ConfigSources {
            leader: None,
            workers: Mine
        }
    );
    assert_eq!(created.workers[0].config_source, Mine);
    assert_eq!(created.workers[0].loaded, None, "nothing reported yet");

    let detail = wait_finished(&env.core, created.summary.id).await;

    let worker = &detail.workers[0];
    assert_eq!(worker.config_source, Mine);
    let loaded = worker.loaded.as_ref().expect("the init line was reported");
    assert!(
        !loaded.skills.is_empty() && !loaded.mcp_servers.is_empty(),
        "{loaded:?}"
    );
    assert!(worker.hints.is_empty(), "{:?}", worker.hints);
    // The list and the stream carry the same source.
    let listed = env.core.list_orchestrations().await.unwrap();
    assert_eq!(listed.items[0].config.workers, Mine);
    round_trip(&detail);
    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_isolated_worker_says_so() {
    let env = Env::new().await;
    let created = env
        .create(vec![fixture_task("a", "bash_tool.jsonl")], 1)
        .await;
    assert_eq!(
        created.summary.config,
        ConfigSources {
            leader: None,
            workers: Isolated
        }
    );

    let detail = wait_finished(&env.core, created.summary.id).await;

    assert_eq!(detail.workers[0].config_source, Isolated);
    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_leader_orchestration_keeps_the_source_of_each_role() {
    let env = Env::new().await;
    let mut input = env.leader_input(&leader_scenario(vec![end_turn()]));
    input.leader_config = Mine;
    input.workers_config = Isolated;

    let created = env.core.create_leader_orchestration(input).await.unwrap();

    assert_eq!(
        created.summary.config,
        ConfigSources {
            leader: Some(Mine),
            workers: Isolated
        }
    );
    assert_eq!(created.workers[0].config_source, Mine, "the leader row");
    let detail = env
        .core
        .get_orchestration(created.summary.id)
        .await
        .unwrap();
    assert_eq!(detail.summary.config, created.summary.config);
    env.core
        .cancel_orchestration(created.summary.id)
        .await
        .unwrap();
    wait_detail(&env.core, created.summary.id, "the end", |d| {
        d.summary.state == briareu_core::api::OrchestrationState::Finished
    })
    .await;
    env.shutdown().await;
}

// ---- the two hints ----------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_mine_worker_gets_the_configuration_hint_and_an_isolated_one_does_not() {
    let env = Env::new().await;
    let failing = json!({ "exit_code": 1 });

    let mine = only_worker(&env, true, &failing).await;
    let isolated = only_worker(&env, false, &failing).await;

    assert_eq!(mine.state, briareu_core::api::WorkerState::Failed);
    assert!(
        mine.hints.contains(&WorkerHint::UsedYourConfiguration),
        "{:?}",
        mine.hints
    );
    assert_eq!(isolated.state, briareu_core::api::WorkerState::Failed);
    assert!(!isolated.hints.contains(&WorkerHint::UsedYourConfiguration));
    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cancelled_or_successful_mine_worker_has_no_configuration_hint() {
    let env = Env::new().await;
    let created = {
        let mut input = env.input(vec![scenario_task("hang", &json!({ "hang": true }))], 1);
        input.workers_config = Mine;
        env.core.create_orchestration(input).await.unwrap()
    };
    env.core.cancel_worker(created.workers[0].id).await.unwrap();
    let detail = wait_finished(&env.core, created.summary.id).await;
    assert_eq!(
        detail.workers[0].state,
        briareu_core::api::WorkerState::Cancelled
    );
    assert!(
        detail.workers[0].hints.is_empty(),
        "{:?}",
        detail.workers[0].hints
    );

    let ok = only_worker(
        &env,
        true,
        &json!({ "fixture": support::fake_agent::claude_fixture("bash_tool.jsonl") }),
    )
    .await;

    assert!(ok.hints.is_empty(), "{:?}", ok.hints);
    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_denied_briareu_tool_gets_its_hint_only_with_mine() {
    let env = Env::new().await;
    let scenario = json!({ "stdout_before": [result_denying(&[
        "mcp__briareu__propose_plan",
        "mcp__briareu__propose_plan",
        "mcp__other__propose_plan",
        "Bash",
    ])] });

    let mine = only_worker(&env, true, &scenario).await;
    let isolated = only_worker(&env, false, &scenario).await;

    assert_eq!(
        mine.denials.len(),
        4,
        "the denials are parsed: {:?}",
        mine.denials
    );
    assert_eq!(
        mine.hints,
        [WorkerHint::BriareuToolDenied {
            tool: "mcp__briareu__propose_plan".into()
        }],
        "once per tool, and only Briareu's server"
    );
    assert_eq!(isolated.denials.len(), 4);
    assert!(isolated.hints.is_empty(), "{:?}", isolated.hints);
    env.shutdown().await;
}
