//! `cancel_worker` through the public API.

mod api_support;
mod support;

use api_support::{Env, fixture_task, scenario_task, wait_finished};
use orquestra_core::api::{ApiErrorCode, WorkerState};
use serde_json::json;

#[tokio::test(flavor = "multi_thread")]
async fn cancelling_a_final_worker_is_a_conflict_and_an_unknown_one_is_not_found() {
    let env = Env::new().await;
    let detail = env
        .create(vec![fixture_task("a", "bash_tool.jsonl")], 1)
        .await;
    let worker = detail.workers[0].id;
    let finished = wait_finished(&env.core, detail.summary.id).await;
    assert_eq!(finished.workers[0].state, WorkerState::Succeeded);

    let conflict = env.core.cancel_worker(worker).await.unwrap_err();
    let missing = env
        .core
        .cancel_worker("00000000-0000-4000-8000-0000000000aa".parse().unwrap())
        .await
        .unwrap_err();

    assert_eq!(conflict.code, ApiErrorCode::Conflict);
    assert_eq!(missing.code, ApiErrorCode::NotFound);
    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_queued_worker_is_cancelled_at_once_and_a_running_one_soon() {
    let env = Env::new().await;
    // One slot: the second worker waits queued behind the first.
    let detail = env
        .create(
            vec![
                scenario_task("running", &json!({ "hang": true })),
                scenario_task("queued", &json!({ "hang": true })),
            ],
            1,
        )
        .await;
    let (running, queued) = (detail.workers[0].id, detail.workers[1].id);
    assert!(
        detail
            .workers
            .iter()
            .all(|w| w.state == WorkerState::Queued)
    );

    let cancelled = env.core.cancel_worker(queued).await.unwrap();
    assert_eq!(cancelled.state, WorkerState::Cancelled);
    assert_eq!(cancelled.title, "queued");
    env.core.cancel_worker(running).await.unwrap();

    let finished = wait_finished(&env.core, detail.summary.id).await;
    assert!(
        finished
            .workers
            .iter()
            .all(|w| w.state == WorkerState::Cancelled)
    );
    assert_eq!(finished.summary.worker_counts.cancelled, 2);
    // The queued one never spawned a process.
    let log = api_support::worker_log(&env.core, queued).await;
    assert!(log.iter().all(|e| !matches!(
        &e.body,
        orquestra_core::api::EntryBody::Runner {
            record: orquestra_core::api::RunnerRecord::Spawned { .. }
        }
    )));
    env.shutdown().await;
}
