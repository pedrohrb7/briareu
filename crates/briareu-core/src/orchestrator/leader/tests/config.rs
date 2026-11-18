//! Conductor tests for the configuration source: every launch site passes the source stored at
//! creation (rule 18), whatever the defaults say afterwards.

use serde_json::json;

use super::workers::{approve_pending, dies, hang, planning, replan, sub, workers_of_task};
use super::*;
use crate::adapter::ConfigSource;
use crate::id::WorkerId;
use crate::log::EntryBody;
use crate::store::rows::AgentDefaults;

const MINE_ARG: &str = "--setting-sources=user,project,local";

/// Both defaults flipped to `source`, as if the user changed Settings after creating.
async fn flip_defaults(h: &Harness, source: ConfigSource) {
    h.orch()
        .set_agent_defaults(AgentDefaults {
            leader: source,
            workers: source,
        })
        .await
        .expect("defaults stored");
}

/// The arguments of every spawn of `worker`, oldest first.
fn spawns(h: &Harness, id: OrchestrationId, worker: WorkerId) -> Vec<Vec<String>> {
    h.log(id)
        .into_iter()
        .filter(|entry| entry.worker_id == worker)
        .filter_map(|entry| match entry.body {
            EntryBody::Runner {
                record: RunnerRecord::Spawned { args, .. },
            } => Some(args),
            _ => None,
        })
        .collect()
}

fn loads_mine(args: &[String]) -> bool {
    args.iter().any(|arg| arg == MINE_ARG)
}

fn has_settings_file(args: &[String]) -> bool {
    args.iter().any(|arg| arg.starts_with("--settings"))
}

fn with_sources(
    leader: ConfigSource,
    workers: ConfigSource,
) -> impl FnOnce(&mut NewLeaderOrchestration) {
    move |input| {
        input.leader_config = leader;
        input.workers_config = workers;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_first_runs_use_the_stored_sources_per_role_after_the_defaults_change() {
    let mut h = Harness::new().await;
    let id = h
        .create_with(
            planning(
                json!([sub("a", "Thing", &writes("thing.txt", "x"), &[])]),
                vec![wait_for("worker_succeeded"), end_turn()],
            ),
            with_sources(ConfigSource::Mine, ConfigSource::Isolated),
        )
        .await;
    flip_defaults(&h, ConfigSource::Isolated).await;
    approve_pending(&mut h, id).await;
    h.wait("the worker to succeed", move |conn| {
        workers_of_task(conn, id, "s1")
            .first()
            .is_some_and(|w| w.state == WorkerState::Succeeded)
    })
    .await;
    flip_defaults(&h, ConfigSource::Mine).await;

    let row = h.orchestration(id);
    assert_eq!(row.leader_config, Some(ConfigSource::Mine));
    assert_eq!(row.workers_config, ConfigSource::Isolated);
    let leader = spawns(&h, id, h.leader(id).id);
    assert!(loads_mine(&leader[0]), "{:?}", leader[0]);
    assert!(
        has_settings_file(&leader[0]),
        "the Mine leader carries the guard"
    );
    let worker = workers_of_task(&h.conn, id, "s1").remove(0);
    let worker = spawns(&h, id, worker.id);
    assert!(!loads_mine(&worker[0]), "{:?}", worker[0]);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_isolated_leader_stays_isolated_under_mine_defaults() {
    let mut h = Harness::new().await;
    flip_defaults(&h, ConfigSource::Mine).await;
    let id = h
        .create_with(
            leader(vec![end_turn()]),
            with_sources(ConfigSource::Isolated, ConfigSource::Mine),
        )
        .await;
    h.wait_leader(id, WorkerState::Idle).await;
    let leader = spawns(&h, id, h.leader(id).id);
    assert!(!loads_mine(&leader[0]), "{:?}", leader[0]);
    assert!(!has_settings_file(&leader[0]));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restart_keeps_the_leaders_stored_source() {
    let mut h = Harness::new().await;
    let state = h.state_dir();
    let id = h
        .create_with(
            resumable(
                &state,
                vec![end_turn(), json!({"exit": {"code": 1}})],
                vec![wait_for("restarted"), end_turn()],
            ),
            with_sources(ConfigSource::Mine, ConfigSource::Isolated),
        )
        .await;
    h.wait_leader(id, WorkerState::Failed).await;
    flip_defaults(&h, ConfigSource::Isolated).await;
    h.orch().restart_leader(id).await.expect("restarted");
    h.wait_idle_and_settled(id).await;

    let spawned = spawns(&h, id, h.leader(id).id);
    assert_eq!(spawned.len(), 2);
    for args in &spawned {
        assert!(loads_mine(args), "{args:?}");
        assert!(has_settings_file(args), "{args:?}");
    }
    assert!(spawned[1].iter().any(|arg| arg.starts_with("--resume=")));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_resume_after_the_app_restarts_keeps_the_leaders_stored_source() {
    let mut h = Harness::new().await;
    let state = h.state_dir();
    let id = h
        .create_with(
            resumable(
                &state,
                vec![propose(two_subtasks()), end_turn()],
                vec![wait_for("plan_approved"), end_turn()],
            ),
            with_sources(ConfigSource::Mine, ConfigSource::Mine),
        )
        .await;
    let version = h.wait_pending_plan(id).await;
    h.wait_idle_and_settled(id).await;
    h.reopen().await;
    flip_defaults(&h, ConfigSource::Isolated).await;
    h.orch()
        .approve_plan(id, version, None)
        .await
        .expect("approved");
    h.wait_idle_and_settled(id).await;

    let spawned = spawns(&h, id, h.leader(id).id);
    assert_eq!(spawned.len(), 2, "the first run and the resume");
    assert!(spawned[1].iter().any(|arg| arg.starts_with("--resume=")));
    for args in &spawned {
        assert!(loads_mine(args), "{args:?}");
    }
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_replans_new_worker_and_a_rerun_use_the_stored_workers_source() {
    let mut h = Harness::new().await;
    let mut again = sub("s1", "Breaks", &writes("fixed.txt", "ok"), &[]);
    again["rerun"] = json!(true);
    let id = h
        .create_with(
            planning(
                json!([
                    sub("a", "Breaks", &dies(), &[]),
                    sub("b", "Other", &hang(), &[])
                ]),
                vec![
                    wait_for("worker_failed"),
                    replan(json!([
                        again,
                        sub("s2", "Other", &hang(), &[]),
                        sub("added", "Added", &hang(), &[]),
                    ])),
                    end_turn(),
                    wait_for("plan_approved"),
                    end_turn(),
                ],
            ),
            with_sources(ConfigSource::Isolated, ConfigSource::Mine),
        )
        .await;
    approve_pending(&mut h, id).await;
    let version = h.wait_pending_plan(id).await;
    flip_defaults(&h, ConfigSource::Isolated).await;
    h.orch()
        .approve_plan(id, version, None)
        .await
        .expect("approved");
    h.wait("the rerun and the new worker to start", move |conn| {
        workers_of_task(conn, id, "s1").len() == 2
            && workers_of_task(conn, id, "s3")
                .first()
                .is_some_and(|w| w.state == WorkerState::Running)
    })
    .await;

    let first = workers_of_task(&h.conn, id, "s1");
    let added = workers_of_task(&h.conn, id, "s3");
    for worker in first.iter().chain(&added) {
        let spawned = spawns(&h, id, worker.id);
        assert!(
            loads_mine(&spawned[0]),
            "attempt {}: {:?}",
            worker.attempt,
            spawned[0]
        );
    }
    h.finish().await;
}

/// An adapter that cannot load the user's configuration; validation refuses before any launch.
struct NoUserConfig;

impl crate::adapter::AgentAdapter for NoUserConfig {
    fn provider(&self) -> crate::adapter::Provider {
        crate::adapter::Provider::ClaudeCode
    }

    fn launch_spec(
        &self,
        _request: &crate::adapter::LaunchRequest,
    ) -> Result<crate::adapter::LaunchSpec, crate::adapter::LaunchError> {
        unreachable!("never launched")
    }

    fn parser(&self) -> Box<dyn crate::adapter::StreamParser> {
        unreachable!("never launched")
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn mine_is_refused_for_an_unsupported_adapter_on_the_field_of_each_role() {
    let data = tempfile::tempdir().expect("data");
    let orch = Orchestrator::open_with_adapter(
        config(data.path()),
        Handle::current(),
        Arc::new(NoUserConfig),
    )
    .await
    .expect("opens");
    let repo = temp_repo();
    let attempt = |leader_config, workers_config| NewLeaderOrchestration {
        goal: "Build the thing.".to_owned(),
        repo_path: repo.path().display().to_string(),
        leader_provider: None,
        leader_model: None,
        model: None,
        concurrency: None,
        allowed_commands: Vec::new(),
        bypass_permissions: false,
        confirm_dirty: false,
        allow_git_remotes: false,
        leader_config,
        workers_config,
    };
    let fields = |result: Res<super::super::create::CreatedLeaderOrchestration>| match result {
        Err(OrchestratorError::InvalidInput(errors)) => {
            errors.into_iter().map(|e| e.field).collect::<Vec<_>>()
        }
        other => panic!("{other:?}"),
    };
    assert_eq!(
        fields(
            orch.create_leader_orchestration(attempt(ConfigSource::Mine, ConfigSource::Isolated))
                .await
        ),
        ["leader_config"]
    );
    assert_eq!(
        fields(
            orch.create_leader_orchestration(attempt(ConfigSource::Isolated, ConfigSource::Mine))
                .await
        ),
        ["workers_config"]
    );
    assert_eq!(
        fields(
            orch.create_leader_orchestration(attempt(ConfigSource::Mine, ConfigSource::Mine))
                .await
        ),
        ["workers_config", "leader_config"]
    );
    orch.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_mine_leader_is_registered_with_the_guard_and_its_agent_hook_is_answered() {
    let mut h = Harness::new().await;
    let id = h
        .create_with(
            leader(vec![
                json!({ "agent": { "subagent_type": "ghost", "description": "d", "prompt": "p" } }),
                json!({ "agent": { "subagent_type": "Explore", "description": "d", "prompt": "p" } }),
                end_turn(),
            ]),
            with_sources(ConfigSource::Mine, ConfigSource::Isolated),
        )
        .await;
    h.wait_leader(id, WorkerState::Idle).await;

    let leader_id = h.leader(id).id;
    assert!(h.orch().inner.guard.is_registered(leader_id));
    let refused: Vec<_> = h
        .log(id)
        .into_iter()
        .filter(|entry| entry.worker_id == leader_id)
        .filter_map(|entry| match entry.body {
            EntryBody::Orchestrator {
                record: OrchestratorRecord::SubagentRefused { agent, reason, .. },
            } => Some((agent, reason)),
            _ => None,
        })
        .collect();
    assert_eq!(
        refused,
        [(
            "ghost".to_owned(),
            crate::log::SubagentRefusal::UnknownDefinition
        )]
    );
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_isolated_leader_is_not_registered_with_the_guard() {
    let mut h = Harness::new().await;
    let id = h
        .create_with(
            leader(vec![end_turn()]),
            with_sources(ConfigSource::Isolated, ConfigSource::Isolated),
        )
        .await;
    h.wait_leader(id, WorkerState::Idle).await;
    assert!(!h.orch().inner.guard.is_registered(h.leader(id).id));
    h.finish().await;
}
