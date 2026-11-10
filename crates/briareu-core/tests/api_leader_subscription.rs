//! Subscriptions and the leader detail rows: scoping like entries, catch-up equal to the
//! snapshot, subtasks following their workers, and `needs_user` changing exactly when a new
//! item needs the user.

mod api_support;
mod support;

use std::collections::HashMap;

use api_support::{
    Env, call, end_turn, next_message, plan_subtask, planning, subscribe, wait_detail, wait_for,
    writes,
};
use briareu_core::api::{
    Briareu, EntryScope, LogBatch, NeedsUser, OrchestrationDetail, OrchestrationId,
    OrchestrationSummary, StreamMessage, SubtaskStatus, WorkerState,
};
use serde_json::{Value, json};

/// A leader that asks, plans, gets the subtask done, checks and submits.
fn flow() -> Value {
    let mut scenario = planning(
        json!([plan_subtask(
            "a",
            "Add model",
            &writes("model.txt", "m"),
            &[]
        )]),
        vec![
            wait_for("worker_succeeded"),
            call("accept_result", json!({"subtask": "s1"})),
            end_turn(),
            wait_for("all_accepted"),
            call("run_checks", json!({"commands": ["./big.sh"]})),
            end_turn(),
            wait_for("check_finished"),
            call(
                "submit_summary",
                json!({"subtasks": [{"subtask": "s1", "summary": "ok"}], "checks": ["c1"],
                       "known_issues": "none", "verdict": "ready", "recommendation": "merge"}),
            ),
            end_turn(),
            wait_for("user_message"),
            end_turn(),
        ],
    );
    let steps = scenario["steps"].as_array_mut().unwrap();
    // The question comes first.
    let rest = steps.split_off(1);
    steps.push(call(
        "ask_user",
        json!({"question": "Which?", "suggestion": "A"}),
    ));
    steps.push(end_turn());
    steps.push(wait_for("user_answer"));
    steps.push(end_turn());
    steps.extend(rest);
    scenario
}

/// The rows a client keeps: the newest `last_event_id` wins per row.
#[derive(Default)]
struct Client {
    summary: Option<OrchestrationSummary>,
    rows: HashMap<String, Value>,
    needs: Vec<NeedsUser>,
    cursor: u64,
}

impl Client {
    fn from_detail(detail: &OrchestrationDetail) -> Self {
        let mut client = Self {
            cursor: detail.cursor,
            ..Self::default()
        };
        client.put_summary(&detail.summary);
        for (kind, rows) in detail_rows(detail) {
            for row in rows {
                client.put(kind, row);
            }
        }
        client
    }

    fn put(&mut self, kind: &str, row: Value) {
        let key = format!("{kind}:{}", row_key(&row));
        let newer = |old: &Value| old["last_event_id"].as_u64() <= row["last_event_id"].as_u64();
        if self.rows.get(&key).is_none_or(newer) {
            self.rows.insert(key, row);
        }
    }

    fn put_summary(&mut self, summary: &OrchestrationSummary) {
        if self
            .summary
            .as_ref()
            .is_none_or(|old| old.last_event_id <= summary.last_event_id)
        {
            if self.needs.last() != Some(&summary.needs_user) {
                self.needs.push(summary.needs_user.clone());
            }
            self.summary = Some(summary.clone());
        }
    }

    fn apply(&mut self, message: &StreamMessage) {
        match message {
            StreamMessage::Batch(batch) => {
                self.cursor = self.cursor.max(batch.cursor);
                for summary in &batch.orchestrations {
                    self.put_summary(summary);
                }
                for (kind, rows) in batch_rows(batch) {
                    for row in rows {
                        self.put(kind, row);
                    }
                }
            }
            StreamMessage::CaughtUp { cursor } => self.cursor = self.cursor.max(*cursor),
        }
    }

    fn assert_matches(&self, detail: &OrchestrationDetail) {
        assert_eq!(self.summary.as_ref(), Some(&detail.summary));
        let mut expected = HashMap::new();
        for (kind, rows) in detail_rows(detail) {
            for row in rows {
                expected.insert(format!("{kind}:{}", row_key(&row)), row);
            }
        }
        let leader_rows: HashMap<_, _> = self
            .rows
            .iter()
            .filter(|(key, _)| !key.starts_with("worker:") || expected.contains_key(*key))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        assert_eq!(leader_rows, expected);
    }
}

fn row_key(row: &Value) -> String {
    row.get("id")
        .or_else(|| row.get("version"))
        .map_or_else(String::new, |v| v.to_string())
}

fn to_values<T: serde::Serialize>(rows: &[T]) -> Vec<Value> {
    rows.iter()
        .map(|r| serde_json::to_value(r).unwrap())
        .collect()
}

fn detail_rows(d: &OrchestrationDetail) -> Vec<(&'static str, Vec<Value>)> {
    vec![
        ("worker", to_values(&d.workers)),
        ("subtask", to_values(&d.subtasks)),
        ("plan", to_values(&d.plans)),
        ("question", to_values(&d.questions)),
        ("check", to_values(&d.checks)),
        ("summary", to_values(&d.summaries)),
        ("message", to_values(&d.leader_messages)),
    ]
}

fn batch_rows(b: &LogBatch) -> Vec<(&'static str, Vec<Value>)> {
    vec![
        ("worker", to_values(&b.workers)),
        ("subtask", to_values(&b.subtasks)),
        ("plan", to_values(&b.plans)),
        ("question", to_values(&b.questions)),
        ("check", to_values(&b.checks)),
        ("summary", to_values(&b.summaries)),
        ("message", to_values(&b.leader_messages)),
    ]
}

/// Drives the whole flow as the user would; returns the id when the leader is done.
async fn drive(env: &Env, id: OrchestrationId) {
    let core = &env.core;
    let asked = wait_detail(core, id, "the question", |d| !d.questions.is_empty()).await;
    core.answer_question(asked.questions[0].id, "A".into())
        .await
        .unwrap();
    wait_detail(core, id, "the plan", |d| {
        d.summary.needs_user.plan_version.is_some()
    })
    .await;
    core.approve_plan(id, 1, None).await.unwrap();
    let review = wait_detail(core, id, "the summary", |d| {
        d.summary.needs_user.review.is_some()
    })
    .await;
    core.send_leader_message(id, "thanks".into()).await.unwrap();
    core.approve_result(id, review.summaries[0].id)
        .await
        .unwrap();
    wait_detail(core, id, "the clean-up", |d| {
        d.summary.cleanup.is_some()
            && d.workers
                .iter()
                .all(|w| !matches!(w.state, WorkerState::Running | WorkerState::Idle))
    })
    .await;
}

async fn start(env: &Env) -> OrchestrationId {
    env.add_big_script();
    let mut input = env.leader_input(&flow());
    input.allowed_commands = vec!["./big.sh".to_owned()];
    env.core
        .create_leader_orchestration(input)
        .await
        .unwrap()
        .summary
        .id
}

/// Reads until the client holds everything up to `cursor`.
async fn catch_up(client: &mut Client, sub: &mut briareu_core::api::Subscription, cursor: u64) {
    while client.cursor < cursor {
        let message = next_message(sub).await;
        client.apply(&message);
    }
}

async fn settle(core: &Briareu, id: OrchestrationId) -> OrchestrationDetail {
    core.get_orchestration(id).await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn catch_up_and_the_live_stream_both_equal_the_snapshot() {
    let env = Env::new().await;
    let id = start(&env).await;
    // Live from before anything happens.
    let first = settle(&env.core, id).await;
    let mut live = subscribe(&env.core, first.cursor, EntryScope::Orchestration { id }).await;
    let mut live_client = Client::from_detail(&first);
    // A snapshot in the middle of the flow, to resume from.
    let asked = wait_detail(&env.core, id, "the question", |d| !d.questions.is_empty()).await;
    let middle = Client::from_detail(&asked);
    drive(&env, id).await;
    let last = settle(&env.core, id).await;

    catch_up(&mut live_client, &mut live, last.cursor).await;
    live_client.assert_matches(&last);

    // Catch-up from the middle snapshot, then from the very start.
    let mut from_middle = middle;
    let mut sub = subscribe(&env.core, asked.cursor, EntryScope::Orchestration { id }).await;
    catch_up(&mut from_middle, &mut sub, last.cursor).await;
    from_middle.assert_matches(&last);
    let mut from_zero = Client::default();
    let mut sub = subscribe(&env.core, 0, EntryScope::All).await;
    catch_up(&mut from_zero, &mut sub, last.cursor).await;
    from_zero.assert_matches(&last);

    // The subtask followed its worker: the final view is accepted with one attempt.
    assert_eq!(last.subtasks[0].status, SubtaskStatus::Accepted);
    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn needs_user_changes_exactly_when_a_new_item_needs_the_user() {
    let env = Env::new().await;
    let id = start(&env).await;
    let mut sub = subscribe(&env.core, 0, EntryScope::None).await;
    drive(&env, id).await;
    let last = settle(&env.core, id).await;
    let mut client = Client::default();
    while client.cursor < last.cursor {
        client.apply(&next_message(&mut sub).await);
    }
    let kinds: Vec<String> = client
        .needs
        .iter()
        .map(|n| {
            if let Some(v) = n.plan_version {
                format!("plan{v}")
            } else if !n.questions.is_empty() {
                n.questions.join(",")
            } else if n.review.is_some() {
                "review".to_owned()
            } else if n.leader_action.is_some() {
                "leader".to_owned()
            } else {
                "nothing".to_owned()
            }
        })
        .collect();
    assert_eq!(
        kinds,
        [
            "nothing", "q1", "nothing", "plan1", "nothing", "review", "nothing"
        ],
        "{kinds:?}"
    );
    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn detail_rows_are_scoped_like_entries_and_summaries_are_not() {
    let env = Env::new().await;
    let id = start(&env).await;
    let other = env
        .create(
            vec![api_support::scenario_task("m", &json!({"hang": true}))],
            1,
        )
        .await
        .summary
        .id;
    let mut none = subscribe(&env.core, 0, EntryScope::None).await;
    let mut elsewhere = subscribe(&env.core, 0, EntryScope::Orchestration { id: other }).await;
    let mut own = subscribe(&env.core, 0, EntryScope::Orchestration { id }).await;
    drive(&env, id).await;
    let last = settle(&env.core, id).await;

    let mut scoped = HashMap::new();
    for (name, sub) in [
        ("none", &mut none),
        ("elsewhere", &mut elsewhere),
        ("own", &mut own),
    ] {
        let mut client = Client::default();
        let mut detail_rows = 0;
        while client.cursor < last.cursor {
            let message = next_message(sub).await;
            if let StreamMessage::Batch(batch) = &message {
                detail_rows += batch_rows(batch)
                    .iter()
                    .filter(|(kind, _)| *kind != "worker")
                    .map(|(_, rows)| rows.len())
                    .sum::<usize>();
                // Summaries and workers are never scoped.
                assert!(
                    batch
                        .orchestrations
                        .iter()
                        .all(|s| s.id == id || s.id == other)
                );
            }
            client.apply(&message);
        }
        assert!(client.summary.is_some(), "{name}");
        scoped.insert(name, (detail_rows, client));
    }
    assert_eq!(scoped["none"].0, 0);
    assert_eq!(scoped["elsewhere"].0, 0);
    assert!(scoped["own"].0 > 0);
    scoped["own"].1.assert_matches(&last);
    env.core
        .cancel_worker(env.core.get_orchestration(other).await.unwrap().workers[0].id)
        .await
        .ok();
    env.shutdown().await;
}
