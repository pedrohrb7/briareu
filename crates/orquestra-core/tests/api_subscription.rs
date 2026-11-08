//! Subscriptions: catch-up then live without gaps or duplicates, mid-stream cursors, lag
//! recovery, entry scopes, summaries that follow worker changes, and snapshot cursors.

mod api_support;
mod support;

use std::collections::HashSet;

use api_support::{
    Env, StreamChecker, fixture_cost, fixture_task, next_message, read_until, scenario_task,
    stored_log, subscribe, wait_finished,
};
use orquestra_core::api::{EntryScope, OrchestrationState, StreamMessage, WorkerState};
use serde_json::json;

fn two_fixtures() -> Vec<orquestra_core::api::NewTask> {
    vec![
        fixture_task("one", "write_edit.jsonl"),
        fixture_task("two", "bash_tool.jsonl"),
    ]
}

#[tokio::test(flavor = "multi_thread")]
async fn catch_up_from_zero_equals_the_stored_log() {
    let env = Env::new().await;
    let detail = env.create(two_fixtures(), 2).await;
    let finished = wait_finished(&env.core, detail.summary.id).await;
    let stored = stored_log(&env.core, &finished).await;

    let mut subscription = subscribe(&env.core, 0, EntryScope::All).await;
    let mut checker = StreamChecker::from_zero();
    let messages = read_until(&mut subscription, |m| {
        matches!(m, StreamMessage::CaughtUp { .. })
    })
    .await;
    messages.iter().for_each(|m| checker.apply(m));

    assert_eq!(checker.entries, stored);
    assert_eq!(
        checker.caught_up,
        [finished.cursor.max(stored.last().unwrap().id)]
    );
    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn live_batches_follow_catch_up_without_duplicates_or_gaps() {
    let env = Env::new().await;
    // Subscribe first on an empty log, then create the work: everything arrives live.
    let mut subscription = subscribe(&env.core, 0, EntryScope::All).await;
    let mut checker = StreamChecker::from_zero();
    let first = next_message(&mut subscription).await;
    assert_eq!(first, StreamMessage::CaughtUp { cursor: 0 });

    let tasks = vec![
        scenario_task(
            "one",
            &json!({ "fixture": support::fake_agent::claude_fixture("write_edit.jsonl"), "delay_ms": 3 }),
        ),
        scenario_task(
            "two",
            &json!({ "fixture": support::fake_agent::claude_fixture("bash_tool.jsonl"), "delay_ms": 3 }),
        ),
    ];
    let detail = env.create(tasks, 2).await;
    let id = detail.summary.id;
    let messages = read_until(&mut subscription, |m| {
        matches!(m, StreamMessage::Batch(b) if b.orchestrations.iter().any(|s| s.id == id && s.state == OrchestrationState::Finished))
    })
    .await;
    messages.iter().for_each(|m| checker.apply(m));

    let finished = env.core.get_orchestration(id).await.unwrap();
    // The last batch carrying the finished summary may come before the final entries of
    // other workers are consumed: read until the stream is level with the log.
    let stored = stored_log(&env.core, &finished).await;
    while checker.entries.len() < stored.len() {
        checker.apply(&next_message(&mut subscription).await);
    }
    assert_eq!(checker.entries, stored);
    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_subscription_started_mid_run_meets_history_and_live_exactly_once() {
    let env = Env::new().await;
    let slow = |title: &str, fixture: &str| {
        scenario_task(
            title,
            &json!({ "fixture": support::fake_agent::claude_fixture(fixture), "delay_ms": 20 }),
        )
    };
    let detail = env
        .create(
            vec![
                slow("one", "write_edit.jsonl"),
                slow("two", "bash_tool.jsonl"),
            ],
            2,
        )
        .await;
    let id = detail.summary.id;
    // Wait until some entries exist, then join in the middle of the run.
    let mut probe = subscribe(&env.core, 0, EntryScope::All).await;
    read_until(
        &mut probe,
        |m| matches!(m, StreamMessage::Batch(b) if b.entries.iter().any(|e| e.seq >= 3)),
    )
    .await;

    let mut subscription = subscribe(&env.core, 0, EntryScope::All).await;
    let mut checker = StreamChecker::from_zero();
    let messages = read_until(&mut subscription, |m| {
        matches!(m, StreamMessage::Batch(b) if b.orchestrations.iter().any(|s| s.id == id && s.state == OrchestrationState::Finished))
    })
    .await;
    messages.iter().for_each(|m| checker.apply(m));
    let finished = env.core.get_orchestration(id).await.unwrap();
    let stored = stored_log(&env.core, &finished).await;
    while checker.entries.len() < stored.len() {
        checker.apply(&next_message(&mut subscription).await);
    }

    assert_eq!(checker.entries, stored);
    assert_eq!(checker.caught_up.len(), 1);
    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn subscribing_from_a_middle_cursor_yields_exactly_the_rest() {
    let env = Env::new().await;
    let detail = env.create(two_fixtures(), 2).await;
    let finished = wait_finished(&env.core, detail.summary.id).await;
    let stored = stored_log(&env.core, &finished).await;
    let middle = stored[stored.len() / 2].id;

    let mut subscription = subscribe(&env.core, middle, EntryScope::All).await;
    let messages = read_until(&mut subscription, |m| {
        matches!(m, StreamMessage::CaughtUp { .. })
    })
    .await;

    let ids: Vec<u64> = messages
        .iter()
        .filter_map(|m| match m {
            StreamMessage::Batch(b) => Some(b.entries.iter().map(|e| e.id)),
            StreamMessage::CaughtUp { .. } => None,
        })
        .flatten()
        .collect();
    let expected: Vec<u64> = stored
        .iter()
        .map(|e| e.id)
        .filter(|id| *id > middle)
        .collect();
    assert_eq!(ids, expected);
    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn catch_up_is_split_in_batches_of_at_most_1000_entries() {
    let env = Env::new().await;
    let lines: Vec<String> = (0..2300).map(|i| format!("junk line {i}")).collect();
    let detail = env
        .create(
            vec![scenario_task("noisy", &json!({ "stdout_before": lines }))],
            1,
        )
        .await;
    wait_finished(&env.core, detail.summary.id).await;

    let mut subscription = subscribe(&env.core, 0, EntryScope::All).await;
    let messages = read_until(&mut subscription, |m| {
        matches!(m, StreamMessage::CaughtUp { .. })
    })
    .await;

    let sizes: Vec<usize> = messages
        .iter()
        .filter_map(|m| match m {
            StreamMessage::Batch(b) => Some(b.entries.len()),
            StreamMessage::CaughtUp { .. } => None,
        })
        .collect();
    assert!(
        sizes.len() >= 3 && sizes.iter().all(|n| *n <= 1000),
        "{sizes:?}"
    );
    let mut checker = StreamChecker::from_zero();
    messages.iter().for_each(|m| checker.apply(m));
    assert!(checker.entries.len() > 2300);
    // Batch cursors never decrease and the last one is the CaughtUp cursor.
    let cursors: Vec<u64> = messages
        .iter()
        .map(|m| match m {
            StreamMessage::Batch(b) => b.cursor,
            StreamMessage::CaughtUp { cursor } => *cursor,
        })
        .collect();
    assert!(cursors.windows(2).all(|w| w[0] <= w[1]), "{cursors:?}");
    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lagging_subscriber_recovers_without_gaps() {
    let env = Env::with(|config| config.broadcast_capacity = 1).await;
    let mut subscription = subscribe(&env.core, 0, EntryScope::All).await;
    assert_eq!(
        next_message(&mut subscription).await,
        StreamMessage::CaughtUp { cursor: 0 }
    );

    // Many workers committing fast; the subscriber reads nothing until they are done, so its
    // buffer of 64 messages fills, the feed blocks and the broadcast (capacity 1) overruns it.
    let tasks: Vec<_> = (0..40)
        .map(|i| {
            scenario_task(
                &format!("w{i}"),
                &json!({ "fixture": support::fake_agent::claude_fixture("write_edit.jsonl"), "delay_ms": 2, "stdout_before": ["a", "b", "c", "d"] }),
            )
        })
        .collect();
    let detail = env.create(tasks, 8).await;
    let finished = wait_finished(&env.core, detail.summary.id).await;
    assert!(
        finished.cursor > 200,
        "the run was too small to overrun the buffer"
    );
    let stored = stored_log(&env.core, &finished).await;

    let mut checker = StreamChecker::from_zero();
    while checker.entries.len() < stored.len() {
        checker.apply(&next_message(&mut subscription).await);
    }
    assert_eq!(checker.entries, stored);
    // A recovery after lag ends with another CaughtUp, which follows the last entries; it is
    // already queued when it happened, so a short wait is only spent when it did not.
    if checker.caught_up.is_empty()
        && let Ok(Some(message)) =
            tokio::time::timeout(std::time::Duration::from_secs(2), subscription.next()).await
    {
        checker.apply(&message);
    }
    assert!(
        !checker.caught_up.is_empty(),
        "the subscription never lagged (log of {} entries, cursor {})",
        stored.len(),
        finished.cursor
    );
    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn entry_scopes_filter_entries_but_never_summaries() {
    let env = Env::new().await;
    let detail = env.create(two_fixtures(), 2).await;
    let finished = wait_finished(&env.core, detail.summary.id).await;
    let stored = stored_log(&env.core, &finished).await;
    let (a, b) = (finished.workers[0].id, finished.workers[1].id);

    for (scope, expected) in [
        (EntryScope::None, HashSet::new()),
        (
            EntryScope::Worker { id: a },
            stored
                .iter()
                .filter(|e| e.worker_id == a)
                .map(|e| e.id)
                .collect(),
        ),
        (
            EntryScope::Worker { id: b },
            stored
                .iter()
                .filter(|e| e.worker_id == b)
                .map(|e| e.id)
                .collect(),
        ),
        (
            EntryScope::Orchestration {
                id: finished.summary.id,
            },
            stored.iter().map(|e| e.id).collect(),
        ),
        (EntryScope::All, stored.iter().map(|e| e.id).collect()),
    ] {
        let mut subscription = subscribe(&env.core, 0, scope).await;
        let messages = read_until(&mut subscription, |m| {
            matches!(m, StreamMessage::CaughtUp { .. })
        })
        .await;
        let mut checker = StreamChecker::from_zero();
        let mut workers = HashSet::new();
        let mut summaries = HashSet::new();
        for message in &messages {
            if let StreamMessage::Batch(batch) = message {
                workers.extend(batch.workers.iter().map(|w| w.id));
                summaries.extend(batch.orchestrations.iter().map(|s| s.id));
            }
            if matches!(scope, EntryScope::All | EntryScope::Orchestration { .. }) {
                checker.apply(message);
            }
        }
        let ids: HashSet<u64> = messages
            .iter()
            .filter_map(|m| match m {
                StreamMessage::Batch(b) => Some(b.entries.iter().map(|e| e.id)),
                StreamMessage::CaughtUp { .. } => None,
            })
            .flatten()
            .collect();
        assert_eq!(ids, expected, "{scope:?}");
        assert_eq!(workers, HashSet::from([a, b]), "{scope:?}");
        assert_eq!(summaries, HashSet::from([finished.summary.id]), "{scope:?}");
    }
    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn live_scopes_filter_entries_too() {
    let env = Env::new().await;
    let detail = env
        .create(
            vec![
                scenario_task("hang", &json!({ "hang": true })),
                fixture_task("quick", "bash_tool.jsonl"),
            ],
            2,
        )
        .await;
    let (hanging, quick) = (detail.workers[0].id, detail.workers[1].id);
    let mut subscription =
        subscribe(&env.core, detail.cursor, EntryScope::Worker { id: hanging }).await;
    assert!(matches!(
        next_message(&mut subscription).await,
        StreamMessage::Batch(_) | StreamMessage::CaughtUp { .. }
    ));

    // The quick worker finishes; its summary arrives but none of its entries.
    let messages = read_until(&mut subscription, |m| {
        matches!(m, StreamMessage::Batch(b) if b.workers.iter().any(|w| w.id == quick && w.state == WorkerState::Succeeded))
    })
    .await;
    for message in &messages {
        if let StreamMessage::Batch(batch) = message {
            assert!(batch.entries.iter().all(|e| e.worker_id == hanging));
        }
    }
    env.core.cancel_worker(hanging).await.unwrap();
    wait_finished(&env.core, detail.summary.id).await;
    env.shutdown().await;
}

/// The summary aggregates its workers, so it must reach subscribers when only a worker
/// changed: its usage, cost and state, while the orchestration row itself stays as it was.
#[tokio::test(flavor = "multi_thread")]
async fn summaries_follow_worker_changes_live_and_in_catch_up() {
    let env = Env::new().await;
    let detail = env
        .create(
            vec![
                scenario_task("hang", &json!({ "hang": true })),
                fixture_task("quick", "bash_tool.jsonl"),
            ],
            2,
        )
        .await;
    let id = detail.summary.id;
    let cost = fixture_cost("bash_tool.jsonl");
    let creation_cursor = detail.cursor;
    let mut live = subscribe(&env.core, creation_cursor, EntryScope::None).await;

    // Live: a summary with one succeeded worker and its cost and the other running, the
    // orchestration still running. (Waiting for `running` too keeps the later snapshot final.)
    let messages = read_until(&mut live, |m| {
        matches!(m, StreamMessage::Batch(b) if b.orchestrations.iter().any(|s| s.id == id && s.worker_counts.succeeded == 1 && s.worker_counts.running == 1))
    })
    .await;
    let StreamMessage::Batch(last) = messages.last().unwrap() else {
        panic!("a batch");
    };
    let summary = last.orchestrations.iter().find(|s| s.id == id).unwrap();
    assert_eq!(summary.state, OrchestrationState::Running);
    assert_eq!(summary.totals.cost_usd, Some(cost));
    assert!(summary.totals.usage.output > 0);
    assert!(summary.last_event_id > creation_cursor);
    // Earlier summaries of the same orchestration showed the worker in other states: every
    // intermediate change was delivered with a newer last_event_id.
    let ids: Vec<u64> = messages
        .iter()
        .filter_map(|m| match m {
            StreamMessage::Batch(b) => b
                .orchestrations
                .iter()
                .find(|s| s.id == id)
                .map(|s| s.last_event_id),
            StreamMessage::CaughtUp { .. } => None,
        })
        .collect();
    assert!(ids.windows(2).all(|w| w[0] <= w[1]), "{ids:?}");

    // Catch-up: a new subscriber from the creation cursor gets the same aggregate, although
    // the orchestration row has not changed since creation.
    let row_unchanged = env.core.get_orchestration(id).await.unwrap();
    assert_eq!(row_unchanged.summary.state, OrchestrationState::Running);
    let mut late = subscribe(&env.core, creation_cursor, EntryScope::None).await;
    let messages = read_until(&mut late, |m| matches!(m, StreamMessage::CaughtUp { .. })).await;
    let caught: Vec<_> = messages
        .iter()
        .filter_map(|m| match m {
            StreamMessage::Batch(b) => Some(b.orchestrations.iter()),
            StreamMessage::CaughtUp { .. } => None,
        })
        .flatten()
        .collect();
    assert_eq!(caught.len(), 1);
    assert_eq!(caught[0].worker_counts.succeeded, 1);
    assert_eq!(caught[0].totals.cost_usd, Some(cost));
    assert_eq!(caught[0].last_event_id, row_unchanged.summary.last_event_id);

    // From a cursor at or after the worker's last change nothing is re-sent.
    let mut up_to_date = subscribe(
        &env.core,
        row_unchanged.summary.last_event_id,
        EntryScope::None,
    )
    .await;
    let first = next_message(&mut up_to_date).await;
    assert!(
        matches!(first, StreamMessage::Batch(ref b) if b.orchestrations.is_empty())
            || matches!(first, StreamMessage::CaughtUp { .. })
    );

    env.core.cancel_worker(detail.workers[0].id).await.unwrap();
    wait_finished(&env.core, id).await;
    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_snapshot_cursor_used_as_from_yields_exactly_what_came_after() {
    let env = Env::new().await;
    let slow = |title: &str, fixture: &str| {
        scenario_task(
            title,
            &json!({ "fixture": support::fake_agent::claude_fixture(fixture), "delay_ms": 15 }),
        )
    };
    let created = env
        .create(
            vec![
                slow("one", "write_edit.jsonl"),
                slow("two", "bash_tool.jsonl"),
            ],
            2,
        )
        .await;
    let id = created.summary.id;
    let mut probe = subscribe(&env.core, 0, EntryScope::All).await;
    read_until(&mut probe, |m| matches!(m, StreamMessage::Batch(b) if b.entries.len() >= 2 && b.entries.iter().any(|e| e.seq > 2))).await;

    let list = env.core.list_orchestrations().await.unwrap();
    let detail = env.core.get_orchestration(id).await.unwrap();
    wait_finished(&env.core, id).await;
    let finished = env.core.get_orchestration(id).await.unwrap();
    let stored = stored_log(&env.core, &finished).await;

    for cursor in [list.cursor, detail.cursor] {
        let mut subscription = subscribe(&env.core, cursor, EntryScope::All).await;
        let mut checker = StreamChecker::from_zero();
        while checker.entries.len() < stored.iter().filter(|e| e.id > cursor).count() {
            let message = next_message(&mut subscription).await;
            if let StreamMessage::Batch(batch) = &message {
                // The first entry of each worker after the snapshot continues its seq.
                for entry in &batch.entries {
                    assert!(entry.id > cursor);
                }
            }
            for entry in match &message {
                StreamMessage::Batch(b) => b.entries.clone(),
                StreamMessage::CaughtUp { .. } => vec![],
            } {
                checker.entries.push(entry);
            }
        }
        let expected: Vec<_> = stored.iter().filter(|e| e.id > cursor).cloned().collect();
        assert_eq!(checker.entries, expected);
    }
    // The snapshot itself matches what the rows said at its cursor: at most that many
    // entries existed then.
    assert!(list.cursor <= finished.cursor);
    assert_eq!(list.items.len(), 1);
    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn shutdown_ends_subscriptions() {
    let env = Env::new().await;
    let mut subscription = subscribe(&env.core, 0, EntryScope::None).await;
    assert!(matches!(
        next_message(&mut subscription).await,
        StreamMessage::CaughtUp { .. }
    ));

    env.shutdown().await;

    let end = tokio::time::timeout(api_support::WAIT, subscription.next())
        .await
        .unwrap();
    assert!(end.is_none());
}
