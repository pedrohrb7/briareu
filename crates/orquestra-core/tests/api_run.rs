//! A whole run through the public API only.

mod api_support;
mod support;

use api_support::{
    Env, StreamChecker, core_config, fixture_cost, fixture_task, next_message, stored_log,
    subscribe,
};
use orquestra_core::api::{EntryScope, OrchestrationState, Orquestra, StreamMessage, WorkerState};
use tokio::runtime::Handle;

#[tokio::test(flavor = "multi_thread")]
async fn two_workers_run_to_success_through_the_api() {
    let env = Env::new().await;
    let created = env
        .create(
            vec![
                fixture_task("write", "write_edit.jsonl"),
                fixture_task("shell", "bash_tool.jsonl"),
            ],
            2,
        )
        .await;
    let id = created.summary.id;
    assert_eq!(created.summary.state, OrchestrationState::Running);
    assert_eq!(created.summary.worker_counts.queued, 2);
    assert!(
        created
            .workers
            .iter()
            .all(|w| w.state == WorkerState::Queued)
    );

    let mut subscription = subscribe(&env.core, created.cursor, EntryScope::All).await;
    let mut checker = StreamChecker::default();
    let mut latest_summary = None;
    let mut succeeded = std::collections::HashSet::new();
    loop {
        let message = next_message(&mut subscription).await;
        checker.apply(&message);
        if let StreamMessage::Batch(batch) = &message {
            for worker in &batch.workers {
                if worker.state == WorkerState::Succeeded {
                    succeeded.insert(worker.id);
                }
            }
            if let Some(summary) = batch.orchestrations.iter().find(|s| s.id == id) {
                latest_summary = Some(summary.clone());
            }
        }
        if succeeded.len() == 2
            && latest_summary
                .as_ref()
                .is_some_and(|s| s.state == OrchestrationState::Finished)
        {
            break;
        }
    }

    let expected_cost = fixture_cost("write_edit.jsonl") + fixture_cost("bash_tool.jsonl");
    let streamed = latest_summary.unwrap();
    assert_eq!(streamed.totals.cost_usd, Some(expected_cost));
    assert!(
        !streamed.totals.usage_is_estimate
            && !streamed.totals.cost_is_estimate
            && !streamed.totals.cost_partial
    );
    assert_eq!(streamed.worker_counts.succeeded, 2);

    // Snapshots agree with the stream.
    let detail = env.core.get_orchestration(id).await.unwrap();
    let list = env.core.list_orchestrations().await.unwrap();
    assert_eq!(list.items, vec![detail.summary.clone()]);
    assert_eq!(detail.summary, streamed);
    assert_eq!(detail.summary.state, OrchestrationState::Finished);
    assert_eq!(detail.summary.totals.cost_usd, Some(expected_cost));
    assert_eq!(detail.workers.len(), 2);
    for worker in &detail.workers {
        assert_eq!(worker.state, WorkerState::Succeeded);
        assert!(worker.usage_final && worker.cost_final);
        assert!(
            worker
                .branch
                .starts_with(&format!("orquestra/{}/", detail.summary.short_id))
        );
        assert!(std::path::Path::new(&worker.worktree_path).is_dir());
        assert!(worker.started_at.is_some() && worker.ended_at.is_some());
        assert_eq!(worker.exit.map(|e| e.code), Some(Some(0)));
        assert!(worker.changed_files.is_some());
    }
    let usage_sum: u64 = detail.workers.iter().map(|w| w.usage.output).sum();
    assert_eq!(detail.summary.totals.usage.output, usage_sum);
    assert_eq!(detail.summary.worker_counts.succeeded, 2);
    let write_worker = detail.workers.iter().find(|w| w.title == "write").unwrap();
    assert_eq!(write_worker.position, Some(0));
    assert!(
        detail
            .workers
            .iter()
            .find(|w| w.title == "shell")
            .unwrap()
            .position
            == Some(1)
    );
    assert!(write_worker.last_step.is_some());

    // The streamed entries are the stored log, and the user's repository was left alone.
    let stored = stored_log(&env.core, &detail).await;
    let after_creation: Vec<_> = stored
        .iter()
        .filter(|e| e.id > created.cursor)
        .cloned()
        .collect();
    assert_eq!(checker.entries, after_creation);
    assert_eq!(env.repo.git(&["status", "--porcelain"]), "");
    assert!(
        env.repo
            .git(&["branch", "--list", "orquestra/*"])
            .lines()
            .count()
            == 2
    );

    // A raw line behind an entry is reachable and matches.
    let entry = stored.iter().find(|e| e.raw_line_seq.is_some()).unwrap();
    let raw = env
        .core
        .get_raw_line(entry.worker_id, entry.raw_line_seq.unwrap())
        .await
        .unwrap();
    assert!(raw.valid_utf8 && raw.text.starts_with('{'));

    // Shutdown releases the data directory: the same directory opens again, with the history.
    let data = env.data.path().to_owned();
    let Env {
        core,
        data: data_guard,
        repo,
        ..
    } = env;
    core.shutdown().await;
    let reopened = Orquestra::open(core_config(&data), Handle::current())
        .await
        .unwrap();
    let again = reopened.get_orchestration(id).await.unwrap();
    assert_eq!(again.summary.totals.cost_usd, Some(expected_cost));
    assert_eq!(again.workers.len(), 2);
    reopened.shutdown().await;
    drop((data_guard, repo));
}

#[tokio::test(flavor = "multi_thread")]
async fn repo_missing_is_computed_on_every_read() {
    let env = Env::new().await;
    let detail = env
        .create(
            vec![api_support::scenario_task(
                "a",
                &serde_json::json!({ "hang": true }),
            )],
            1,
        )
        .await;
    assert!(!detail.summary.repo_missing);
    // Delete the repository only once the worker runs: removing it while the worktree is
    // still being created fails the worker with `worktree_failed` instead (a race seen under
    // the full parallel suite).
    let worker_id = detail.workers[0].id;
    let mut subscription = api_support::subscribe(
        &env.core,
        detail.cursor,
        orquestra_core::api::EntryScope::None,
    )
    .await;
    api_support::read_until(&mut subscription, |message| {
        matches!(message, orquestra_core::api::StreamMessage::Batch(batch)
            if batch.workers.iter().any(|w| w.id == worker_id && w.state == WorkerState::Running))
    })
    .await;
    drop(subscription);

    // Gone: the watcher fails the worker, and the summary says so.
    let Env {
        core, data, repo, ..
    } = env;
    let path = repo.path().to_owned();
    std::fs::remove_dir_all(&path).unwrap();
    let finished = api_support::wait_finished(&core, detail.summary.id).await;

    assert!(finished.summary.repo_missing);
    assert!(core.list_orchestrations().await.unwrap().items[0].repo_missing);
    let worker = &finished.workers[0];
    assert_eq!(worker.state, WorkerState::Failed);
    assert_eq!(
        worker.failure.as_ref().map(|f| f.reason),
        Some(orquestra_core::api::WorkerFailureReason::RepoMissing)
    );
    core.shutdown().await;
    drop(data);
    drop(repo);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worker_without_a_result_makes_tokens_an_estimate_and_cost_partial_not_estimated() {
    // One worker finishes with the provider's totals, one fails before any result. The cost
    // total is the exact final cost of the first (a lower bound overall), not an estimate; only
    // the token counts include unconfirmed numbers.
    let env = Env::new().await;
    let created = env
        .create(
            vec![
                fixture_task("shell", "bash_tool.jsonl"),
                api_support::scenario_task("broken", &serde_json::json!({ "exit_code": 3 })),
            ],
            2,
        )
        .await;

    let detail = api_support::wait_finished(&env.core, created.summary.id).await;

    let totals = detail.summary.totals;
    assert_eq!(totals.cost_usd, Some(fixture_cost("bash_tool.jsonl")));
    assert!(totals.cost_partial, "the failed worker has no cost");
    assert!(!totals.cost_is_estimate, "every included cost is final");
    assert!(
        totals.usage_is_estimate,
        "the failed worker's tokens are unconfirmed"
    );
    env.shutdown().await;
}
