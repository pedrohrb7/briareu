//! Conductor tests for step 10: dispatch, worker questions, accept and merge, failure and
//! cancel, replans and reruns. The leader and the workers are scripted fake agents.

use serde_json::{Value, json};

use super::*;
use crate::state::CancelledBy;
use crate::store::rows::{TaskRow, WorkerRow};

pub(super) fn workers_of_task(
    conn: &Connection,
    id: OrchestrationId,
    reference: &str,
) -> Vec<WorkerRow> {
    let tasks = read::tasks(conn, id).expect("tasks");
    let Some(task) = tasks
        .iter()
        .find(|t| t.reference.as_deref() == Some(reference))
    else {
        return Vec::new();
    };
    let mut workers: Vec<WorkerRow> = read::workers_of(conn, id)
        .expect("workers")
        .into_iter()
        .filter(|w| w.task_id == Some(task.id))
        .collect();
    workers.sort_by_key(|w| w.attempt);
    workers
}

pub(super) fn task_of(conn: &Connection, id: OrchestrationId, reference: &str) -> TaskRow {
    read::tasks(conn, id)
        .expect("tasks")
        .into_iter()
        .find(|t| t.reference.as_deref() == Some(reference))
        .expect("the task")
}

pub(super) fn latest(conn: &Connection, id: OrchestrationId, reference: &str) -> Option<WorkerRow> {
    workers_of_task(conn, id, reference).pop()
}

pub(super) fn sub(key: &str, title: &str, scenario: &Value, depends_on: &[&str]) -> Value {
    json!({
        "key": key,
        "title": title,
        "brief": scripted(&format!("Do {title}."), scenario.clone()),
        "depends_on": depends_on,
    })
}

pub(super) fn hang() -> Value {
    json!({"hang": true})
}

pub(super) fn dies() -> Value {
    json!({"exit_code": 1})
}

fn asks(question: &str) -> Value {
    json!({
        "steps": [
            {"call": {"tool": "ask_leader", "arguments": {"question": question}}},
            {"say": {"text": "done"}},
            end_turn(),
        ]
    })
}

/// A leader that proposes `subtasks`, waits for the approval and then runs `steps`.
pub(super) fn planning(subtasks: Value, steps: Vec<Value>) -> Value {
    let mut all = vec![
        propose(subtasks),
        end_turn(),
        wait_for("plan_approved"),
        end_turn(),
    ];
    all.extend(steps);
    leader(all)
}

pub(super) async fn approve_pending(h: &mut Harness, id: OrchestrationId) {
    let version = h.wait_pending_plan(id).await;
    h.orch()
        .approve_plan(id, version, None)
        .await
        .expect("approved");
}

pub(super) fn orch_row(conn: &Connection, id: OrchestrationId) -> OrchestrationRow {
    read::orchestration(conn, id).expect("query").expect("row")
}

// ---- dispatch ---------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn dispatch_follows_plan_order_dependencies_and_the_concurrency_limit() {
    let mut h = Harness::new().await;
    let subtasks = json!([
        sub("a", "First", &hang(), &[]),
        sub("b", "Second", &hang(), &["a"]),
        sub("c", "Third", &hang(), &[]),
        sub("d", "Fourth", &hang(), &[]),
    ]);
    let id = h
        .create_with(planning(subtasks, vec![]), |input| {
            input.concurrency = Some(2);
        })
        .await;
    approve_pending(&mut h, id).await;
    h.wait("two workers to run", move |conn| {
        read::workers_of(conn, id)
            .expect("workers")
            .iter()
            .filter(|w| w.role == WorkerRole::Worker && w.state == WorkerState::Running)
            .count()
            == 2
    })
    .await;
    h.wait_idle_and_settled(id).await;

    // Plan order among the ready ones: a and c; b waits for a, d for a slot. The leader does
    // not count.
    assert!(latest(&h.conn, id, "s1").is_some());
    assert!(latest(&h.conn, id, "s3").is_some());
    assert!(latest(&h.conn, id, "s2").is_none());
    assert!(latest(&h.conn, id, "s4").is_none());
    let first = latest(&h.conn, id, "s1").expect("s1");
    let tip = h.orchestration(id).orchestration_tip;
    assert_eq!(first.base_commit, tip);
    assert!(first.branch.ends_with("/first"), "{}", first.branch);
    assert!(h.records(id).iter().any(|r| matches!(
        r,
        OrchestratorRecord::WorkerQueued { reference, attempt: 1, .. } if reference == "s1"
    )));

    // Cancelling the first by the user frees a slot: the fourth starts (b still waits for a
    // result that will never be accepted).
    h.orch().cancel(first.id).await.expect("cancelled");
    h.wait("the fourth to start", move |conn| {
        latest(conn, id, "s4").is_some()
    })
    .await;
    assert!(latest(&h.conn, id, "s2").is_none());
    h.finish().await;
}

/// Found in the real run (step 14): the workers' model of the orchestration was ignored and the
/// CLI's default (a far more expensive model) ran every subtask.
#[tokio::test(flavor = "multi_thread")]
async fn workers_use_the_orchestration_model_unless_the_subtask_names_its_own() {
    let mut h = Harness::new().await;
    let mut own = sub("b", "Second", &hang(), &[]);
    own["model"] = json!("subtask-model");
    let subtasks = json!([sub("a", "First", &hang(), &[]), own]);
    let id = h
        .create_with(planning(subtasks, vec![]), |input| {
            input.model = Some("workers-model".to_owned());
        })
        .await;
    approve_pending(&mut h, id).await;
    h.wait("two workers to run", move |conn| {
        read::workers_of(conn, id)
            .expect("workers")
            .iter()
            .filter(|w| w.role == WorkerRole::Worker && w.state == WorkerState::Running)
            .count()
            == 2
    })
    .await;
    let model_of = |reference: &str| latest(&h.conn, id, reference).expect("the worker").model;
    assert_eq!(model_of("s1").as_deref(), Some("workers-model"));
    assert_eq!(model_of("s2").as_deref(), Some("subtask-model"));
    let spawned: Vec<Vec<String>> = h
        .log(id)
        .into_iter()
        .filter_map(|e| match e.body {
            EntryBody::Runner {
                record: RunnerRecord::Spawned { args, .. },
            } => Some(args),
            _ => None,
        })
        .collect();
    for model in ["workers-model", "subtask-model"] {
        assert!(
            spawned
                .iter()
                .any(|args| args.contains(&format!("--model={model}"))),
            "{model}: {spawned:?}"
        );
    }
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_branch_changed_by_hand_stops_dispatch() {
    let mut h = Harness::new().await;
    let id = h
        .create(planning(json!([sub("a", "First", &hang(), &[])]), vec![]))
        .await;
    let version = h.wait_pending_plan(id).await;
    h.wait_idle_and_settled(id).await;
    let worktree = h
        .orchestration(id)
        .orchestration_worktree
        .expect("worktree");
    let output = std::process::Command::new("git")
        .args(["-C", &worktree])
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(["commit", "--allow-empty", "-m", "by hand", "--quiet"])
        .output()
        .expect("git");
    assert!(output.status.success());

    h.orch()
        .approve_plan(id, version, None)
        .await
        .expect("approved");
    h.wait("the halt to be recorded", move |conn| {
        read::entries_after(conn, 0, Some(id), 1_000_000)
            .expect("log")
            .iter()
            .any(|e| {
                matches!(
                    &e.body,
                    EntryBody::Orchestrator {
                        record: OrchestratorRecord::DispatchHalted { reason, .. }
                    } if reason == "orchestration_branch_changed"
                )
            })
    })
    .await;
    assert!(latest(&h.conn, id, "s1").is_none());
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_starts_while_the_leader_is_stopped_and_dispatch_resumes_with_it() {
    let mut h = Harness::new().await;
    let state = h.state_dir();
    let subtasks = json!([
        sub("a", "First", &hang(), &[]),
        sub("b", "Second", &hang(), &[])
    ]);
    let mut all = vec![
        propose(subtasks),
        end_turn(),
        wait_for("plan_approved"),
        end_turn(),
        json!({"exit": {"code": 1}}),
    ];
    all.insert(0, json!({"wait": {"contains": ""}}));
    let scenario = json!({
        "echo_input": true,
        "session_id": "leader-session",
        "state_dir": state,
        "steps": all,
        "resume_steps": [wait_for("restarted"), end_turn()],
    });
    let id = h
        .create_with(scenario, |input| input.concurrency = Some(1))
        .await;
    approve_pending(&mut h, id).await;
    h.wait_leader(id, WorkerState::Failed).await;
    let first = latest(&h.conn, id, "s1").expect("s1 runs while the leader lives");

    // The slot frees while the leader is down: the second subtask must not start.
    h.orch().cancel(first.id).await.expect("cancelled");
    h.wait("the notice about the cancel", move |conn| {
        read::inbox(conn, id)
            .expect("inbox")
            .iter()
            .any(|row| row.kind == "worker_cancelled")
    })
    .await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(latest(&h.conn, id, "s2").is_none());

    h.orch().restart_leader(id).await.expect("restarted");
    h.wait("the second subtask to start", move |conn| {
        latest(conn, id, "s2").is_some()
    })
    .await;
    h.finish().await;
}

// ---- accept ----------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn accepting_merges_and_the_dependent_starts_from_the_new_tip() {
    let mut h = Harness::new().await;
    let subtasks = json!([
        sub("a", "Add model", &writes("model.txt", "m"), &[]),
        sub("b", "Add API", &writes("api.txt", "a"), &["a"]),
    ]);
    let id = h
        .create(planning(
            subtasks,
            vec![
                wait_for("worker_succeeded"),
                call("read_result", json!({"subtask": "s1"})),
                call("read_result", json!({"subtask": "s1", "path": "model.txt"})),
                call("accept_result", json!({"subtask": "s1"})),
                call_error("accept_result", json!({"subtask": "s1"})),
                end_turn(),
                wait_for("worker_succeeded"),
                call("accept_result", json!({"subtask": "s2"})),
                end_turn(),
                wait_for("all_accepted"),
                end_turn(),
            ],
        ))
        .await;
    approve_pending(&mut h, id).await;
    h.wait("the review phase", move |conn| {
        orch_row(conn, id).phase == Some(OrchestrationPhase::Reviewing)
    })
    .await;
    h.wait_idle_and_settled(id).await;

    let first = task_of(&h.conn, id, "s1");
    let second = task_of(&h.conn, id, "s2");
    let merge = first.accept_commit.clone().expect("a merge commit");
    assert!(first.accepted_at.is_some() && second.accepted_at.is_some());
    // Rule 16: the dependent started from the tip the first acceptance made.
    let worker = latest(&h.conn, id, "s2").expect("s2");
    assert_eq!(worker.base_commit.as_deref(), Some(merge.as_str()));
    let row = h.orchestration(id);
    let worktree = PathBuf::from(row.orchestration_worktree.expect("worktree"));
    assert!(worktree.join("model.txt").is_file() && worktree.join("api.txt").is_file());
    assert_eq!(
        row.orchestration_tip.as_deref(),
        second.accept_commit.as_deref()
    );
    // The worker's notice said what it did, and the leader was told to review.
    let kinds: Vec<String> = h.inbox(id).into_iter().map(|r| r.kind).collect();
    assert!(kinds.contains(&"all_accepted".to_owned()), "{kinds:?}");
    assert!(
        h.records(id)
            .iter()
            .any(|r| matches!(r, OrchestratorRecord::ResultAccepted { commit: Some(_) }))
    );
    let notice = h
        .inbox(id)
        .into_iter()
        .find(|r| r.kind == "worker_succeeded")
        .expect("notice");
    assert!(
        notice.body.to_string().contains("model.txt"),
        "{}",
        notice.body
    );
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn accepting_a_worker_that_changed_nothing_merges_nothing() {
    let mut h = Harness::new().await;
    let quiet = json!({"steps": [{"say": {"text": "nothing to do"}}, end_turn()]});
    let id = h
        .create(planning(
            json!([sub("a", "Look", &quiet, &[])]),
            vec![
                wait_for("worker_succeeded"),
                call("accept_result", json!({"subtask": "s1"})),
                end_turn(),
            ],
        ))
        .await;
    let tip = h.orchestration(id).orchestration_tip;
    approve_pending(&mut h, id).await;
    h.wait("the acceptance", move |conn| {
        task_of(conn, id, "s1").accepted_at.is_some()
    })
    .await;
    let task = task_of(&h.conn, id, "s1");
    assert_eq!(task.accept_commit, None);
    assert_eq!(h.orchestration(id).orchestration_tip, tip);
    assert!(
        h.records(id)
            .iter()
            .any(|r| matches!(r, OrchestratorRecord::ResultAccepted { commit: None }))
    );
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_merge_conflict_between_parallel_workers_changes_nothing_and_lists_the_files() {
    let mut h = Harness::new().await;
    let subtasks = json!([
        sub("a", "Left", &writes("shared.txt", "left\n"), &[]),
        sub("b", "Right", &writes("shared.txt", "right\n"), &[]),
    ]);
    let id = h
        .create(planning(
            subtasks,
            vec![
                wait_for("worker_succeeded"),
                wait_for("worker_succeeded"),
                call("accept_result", json!({"subtask": "s1"})),
                call("accept_result", json!({"subtask": "s2"})),
                end_turn(),
            ],
        ))
        .await;
    approve_pending(&mut h, id).await;
    h.wait("the conflict to be recorded", move |conn| {
        task_of(conn, id, "s2").conflict.is_some()
    })
    .await;
    h.wait_idle_and_settled(id).await;

    let first = task_of(&h.conn, id, "s1");
    let second = task_of(&h.conn, id, "s2");
    assert!(first.accepted_at.is_some());
    assert!(second.accepted_at.is_none());
    let conflict = second.conflict.expect("conflict");
    assert_eq!(conflict["files"], json!(["shared.txt"]));
    // The branch is where the first acceptance left it, and the worktree is clean.
    let row = h.orchestration(id);
    assert_eq!(row.orchestration_tip, first.accept_commit);
    let worktree = row.orchestration_worktree.expect("worktree");
    let status = std::process::Command::new("git")
        .args(["-C", &worktree, "status", "--porcelain"])
        .output()
        .expect("git");
    assert!(status.stdout.is_empty(), "{:?}", status.stdout);
    let head = h.repo.git(&[
        "rev-parse",
        row.orchestration_branch.as_deref().expect("branch"),
    ]);
    assert_eq!(Some(head.trim()), first.accept_commit.as_deref());
    assert!(h.records(id).iter().any(|r| matches!(
        r,
        OrchestratorRecord::MergeConflict { files } if files == &["shared.txt"]
    )));
    h.finish().await;
}

// ---- failure and cancel ----------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_worker_blocks_its_dependents_and_the_leader_may_cancel_another() {
    let mut h = Harness::new().await;
    let subtasks = json!([
        sub("a", "Breaks", &dies(), &[]),
        sub("b", "After", &hang(), &["a"]),
        sub("c", "Stuck", &hang(), &[]),
    ]);
    let id = h
        .create(planning(
            subtasks,
            vec![
                wait_for("worker_failed"),
                call_error("cancel_worker", json!({"subtask": "s2", "reason": "nope"})),
                call_error("cancel_worker", json!({"subtask": "s3", "reason": " "})),
                call(
                    "cancel_worker",
                    json!({"subtask": "s3", "reason": "it loops"}),
                ),
                end_turn(),
                wait_for("worker_cancelled"),
                end_turn(),
            ],
        ))
        .await;
    approve_pending(&mut h, id).await;
    h.wait("the leader to hear both endings", move |conn| {
        let kinds: Vec<String> = read::inbox(conn, id)
            .expect("inbox")
            .into_iter()
            .filter(|r| r.settled_at.is_some())
            .map(|r| r.kind)
            .collect();
        kinds.contains(&"worker_failed".to_owned())
            && kinds.contains(&"worker_cancelled".to_owned())
    })
    .await;

    let failed = latest(&h.conn, id, "s1").expect("s1");
    assert_eq!(failed.state, WorkerState::Failed);
    // Rule 21: the dependent never started.
    assert!(latest(&h.conn, id, "s2").is_none());
    // Rule 22: who and why.
    let cancelled = latest(&h.conn, id, "s3").expect("s3");
    assert_eq!(cancelled.state, WorkerState::Cancelled);
    assert_eq!(cancelled.cancel_by, Some(CancelledBy::Leader));
    assert_eq!(cancelled.cancel_message.as_deref(), Some("it loops"));
    let texts = leader_input_texts(&h.records(id));
    let told = texts
        .iter()
        .find(|t| t.contains("worker_cancelled"))
        .expect("told");
    assert!(
        told.contains("it loops") && told.contains("by you"),
        "{told}"
    );
    h.finish().await;
}

// ---- questions -------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn a_worker_waits_for_the_leader_and_keeps_its_slot() {
    let mut h = Harness::new().await;
    let subtasks = json!([
        sub("a", "Asks", &asks("Which database?"), &[]),
        sub("b", "Other", &hang(), &[])
    ]);
    let id = h
        .create_with(
            planning(
                subtasks,
                vec![
                    wait_for("worker_question"),
                    end_turn(),
                    wait_for("go"),
                    call(
                        "answer_worker",
                        json!({"question": "q1", "answer": "Use sqlite."}),
                    ),
                    call_error(
                        "answer_worker",
                        json!({"question": "q1", "answer": "again"}),
                    ),
                    end_turn(),
                ],
            ),
            |input| input.concurrency = Some(1),
        )
        .await;
    approve_pending(&mut h, id).await;
    h.wait_idle_and_settled(id).await;
    h.wait("the worker to wait", move |conn| {
        latest(conn, id, "s1").is_some_and(|w| w.state == WorkerState::Waiting)
    })
    .await;
    let waiting = latest(&h.conn, id, "s1").expect("s1");
    let question = read::questions(&h.conn, id).expect("questions").remove(0);
    assert_eq!(waiting.waiting_question_id, Some(question.id));
    assert!(waiting.waiting_since.is_some());
    assert_eq!(question.addressed_to, Party::Leader);
    assert_eq!(question.asked_by_worker_id, waiting.id);
    // The slot is kept: concurrency 1, so the other subtask has not started.
    assert!(latest(&h.conn, id, "s2").is_none());

    h.orch()
        .send_leader_message(id, "go".to_owned())
        .await
        .expect("sent");
    h.wait("the worker to finish", move |conn| {
        latest(conn, id, "s1").is_some_and(|w| w.state == WorkerState::Succeeded)
    })
    .await;
    let question = read::questions(&h.conn, id).expect("questions").remove(0);
    assert_eq!(question.state, QuestionState::Answered);
    assert_eq!(question.answered_by, Some(Party::Leader));
    // The answer was the tool's result in the worker's log.
    let worker = latest(&h.conn, id, "s1").expect("s1");
    let log = read::worker_log_page(&h.conn, worker.id, 0, 1000).expect("log");
    assert!(
        log.iter()
            .any(|e| format!("{:?}", e.body).contains("Use sqlite.")),
        "the answer reached the worker"
    );
    // Then the freed slot started the other subtask.
    h.wait("the other subtask", move |conn| {
        latest(conn, id, "s2").is_some()
    })
    .await;
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_question_passed_on_to_the_user_is_answered_back_through_the_leader() {
    let mut h = Harness::new().await;
    let id = h
        .create(planning(
            json!([sub("a", "Asks", &asks("Which database?"), &[])]),
            vec![
                wait_for("worker_question"),
                call(
                    "ask_user",
                    json!({"question": "Postgres or sqlite?", "about_question": "q1"}),
                ),
                end_turn(),
                wait_for("user_answer"),
                call(
                    "answer_worker",
                    json!({"question": "q1", "answer": "sqlite"}),
                ),
                end_turn(),
            ],
        ))
        .await;
    approve_pending(&mut h, id).await;
    h.wait("the user's question", move |conn| {
        read::questions(conn, id)
            .expect("questions")
            .iter()
            .any(|q| q.reference == "q2" && q.state == QuestionState::Open)
    })
    .await;
    let q2 = read::questions(&h.conn, id).expect("questions").remove(1);
    assert!(q2.forwards_question_id.is_some());
    assert_eq!(
        latest(&h.conn, id, "s1").expect("s1").state,
        WorkerState::Waiting
    );

    h.orch()
        .answer_question(id, "q2".to_owned(), "sqlite".to_owned())
        .await
        .expect("answered");
    h.wait("the worker to finish", move |conn| {
        latest(conn, id, "s1").is_some_and(|w| w.state == WorkerState::Succeeded)
    })
    .await;
    let texts = leader_input_texts(&h.records(id));
    let answer = texts
        .iter()
        .find(|t| t.contains("user_answer"))
        .expect("answer");
    assert!(
        answer.contains("q1") && answer.contains("Which database?"),
        "{answer}"
    );
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cancelling_a_waiting_worker_closes_its_question_and_tells_the_leader() {
    let mut h = Harness::new().await;
    let id = h
        .create(planning(
            json!([sub("a", "Asks", &asks("Which database?"), &[])]),
            vec![
                wait_for("worker_question"),
                end_turn(),
                wait_for("worker_cancelled"),
                end_turn(),
            ],
        ))
        .await;
    approve_pending(&mut h, id).await;
    h.wait("the worker to wait", move |conn| {
        latest(conn, id, "s1").is_some_and(|w| w.state == WorkerState::Waiting)
    })
    .await;
    let worker = latest(&h.conn, id, "s1").expect("s1");
    h.orch().cancel(worker.id).await.expect("cancelled");
    h.wait("the leader to hear it", move |conn| {
        read::inbox(conn, id)
            .expect("inbox")
            .iter()
            .any(|r| r.kind == "worker_cancelled" && r.settled_at.is_some())
    })
    .await;
    let worker = latest(&h.conn, id, "s1").expect("s1");
    assert_eq!(worker.state, WorkerState::Cancelled);
    assert_eq!(worker.cancel_by, Some(CancelledBy::User));
    let question = read::questions(&h.conn, id).expect("questions").remove(0);
    assert_eq!(question.state, QuestionState::Closed);
    assert_eq!(question.close_reason.as_deref(), Some("worker_ended"));
    h.finish().await;
}

// ---- replans ---------------------------------------------------------------------------------

pub(super) fn replan(subtasks: Value) -> Value {
    call(
        "propose_plan",
        json!({"rationale": "Change of plans.", "subtasks": subtasks}),
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn a_replan_that_removes_a_waiting_worker_cancels_it_and_closes_its_question() {
    let mut h = Harness::new().await;
    let id = h
        .create(planning(
            json!([sub("a", "Asks", &asks("Which database?"), &[])]),
            vec![
                wait_for("worker_question"),
                replan(json!([sub("c", "Instead", &hang(), &[])])),
                end_turn(),
            ],
        ))
        .await;
    approve_pending(&mut h, id).await;
    h.wait("the worker to wait", move |conn| {
        latest(conn, id, "s1").is_some_and(|w| w.state == WorkerState::Waiting)
    })
    .await;
    h.wait("the replan to be pending", move |conn| {
        pending_plan(conn, id).is_some()
    })
    .await;
    // While the replan waits, the worker it removes keeps waiting (rule 25).
    assert_eq!(
        latest(&h.conn, id, "s1").expect("s1").state,
        WorkerState::Waiting
    );
    approve_pending(&mut h, id).await;
    h.wait("the removed worker to be cancelled", move |conn| {
        latest(conn, id, "s1").is_some_and(|w| w.state == WorkerState::Cancelled)
    })
    .await;
    let worker = latest(&h.conn, id, "s1").expect("s1");
    assert_eq!(worker.cancel_by, Some(CancelledBy::Replan));
    let question = read::questions(&h.conn, id).expect("questions").remove(0);
    assert_eq!(question.state, QuestionState::Closed);
    assert_eq!(question.close_reason.as_deref(), Some("removed_by_replan"));
    assert!(task_of(&h.conn, id, "s1").removed_in_version.is_some());
    // The new subtask starts.
    h.wait("the new subtask", move |conn| {
        latest(conn, id, "s2").is_some()
    })
    .await;
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_changed_subtask_is_cancelled_and_runs_again_with_its_new_brief() {
    let mut h = Harness::new().await;
    let id = h
        .create(planning(
            json!([
                sub("a", "Thing", &hang(), &[]),
                sub("b", "Other", &hang(), &[])
            ]),
            vec![
                wait_for("go"),
                replan(json!([
                    sub("s1", "Thing", &writes("thing.txt", "new"), &[]),
                    sub("s2", "Other", &hang(), &[]),
                ])),
                end_turn(),
                wait_for("worker_succeeded"),
                end_turn(),
            ],
        ))
        .await;
    approve_pending(&mut h, id).await;
    h.wait("both to run", move |conn| {
        latest(conn, id, "s1").is_some_and(|w| w.state == WorkerState::Running)
            && latest(conn, id, "s2").is_some_and(|w| w.state == WorkerState::Running)
    })
    .await;
    h.wait_idle_and_settled(id).await;
    h.orch()
        .send_leader_message(id, "go".to_owned())
        .await
        .expect("sent");
    let version = h.wait_pending_plan(id).await;
    // Held: the changed subtask's worker still runs, the untouched one is not disturbed.
    assert_eq!(
        latest(&h.conn, id, "s1").expect("s1").state,
        WorkerState::Running
    );
    h.orch()
        .approve_plan(id, version, None)
        .await
        .expect("approved");
    h.wait("the second attempt to succeed", move |conn| {
        workers_of_task(conn, id, "s1")
            .get(1)
            .is_some_and(|w| w.state == WorkerState::Succeeded)
    })
    .await;
    let attempts = workers_of_task(&h.conn, id, "s1");
    assert_eq!(attempts[0].state, WorkerState::Cancelled);
    assert_eq!(attempts[0].cancel_by, Some(CancelledBy::Replan));
    assert!(
        attempts[1].branch.ends_with("/thing.2"),
        "{}",
        attempts[1].branch
    );
    assert_eq!(workers_of_task(&h.conn, id, "s2").len(), 1);
    assert_eq!(
        workers_of_task(&h.conn, id, "s2")[0].state,
        WorkerState::Running
    );
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rerun_starts_a_new_attempt_from_the_current_tip_and_held_results_are_not_accepted() {
    let mut h = Harness::new().await;
    let echoing = json!({
        "echo_input": true,
        "write_files": [{"path": "fixed.txt", "content": "ok"}],
        "commit": true,
        "steps": [{"say": {"text": "fixed"}}, end_turn()],
    });
    let mut again = sub("s1", "Breaks", &echoing, &[]);
    again["rerun"] = json!(true);
    let id = h
        .create(planning(
            json!([
                sub("a", "Breaks", &dies(), &[]),
                sub("b", "Fine", &writes("fine.txt", "f"), &[]),
                sub("c", "Held", &writes("held.txt", "h"), &[]),
            ]),
            vec![
                wait_for("worker_failed"),
                wait_for("worker_succeeded"),
                wait_for("worker_succeeded"),
                call("accept_result", json!({"subtask": "s2"})),
                replan(json!([
                    again,
                    sub("s2", "Fine", &writes("fine.txt", "f"), &[]),
                    sub("s3", "Held", &writes("held.txt", "changed"), &[]),
                ])),
                // Rule 25: a result the pending replan touches is not accepted.
                call_error("accept_result", json!({"subtask": "s3"})),
                end_turn(),
                wait_for("plan_approved"),
                end_turn(),
                wait_for("worker_succeeded"),
                call("accept_result", json!({"subtask": "s1"})),
                end_turn(),
            ],
        ))
        .await;
    approve_pending(&mut h, id).await;
    let version = h.wait_pending_plan(id).await;
    h.wait_idle_and_settled(id).await;
    let tip = h.orchestration(id).orchestration_tip;
    assert_eq!(task_of(&h.conn, id, "s2").accept_commit, tip);
    // The rerun is held until the user decides.
    assert_eq!(workers_of_task(&h.conn, id, "s1").len(), 1);
    h.orch()
        .approve_plan(id, version, None)
        .await
        .expect("approved");
    h.wait("the rerun to be accepted", move |conn| {
        task_of(conn, id, "s1").accepted_at.is_some()
    })
    .await;
    let attempts = workers_of_task(&h.conn, id, "s1");
    assert_eq!(attempts.len(), 2);
    assert!(
        attempts[1].branch.ends_with("/breaks.2"),
        "{}",
        attempts[1].branch
    );
    assert_eq!(attempts[1].base_commit, tip);
    // The brief pointed at the previous attempt's branch.
    let log = read::worker_log_page(&h.conn, attempts[1].id, 0, 1000).expect("log");
    assert!(
        log.iter()
            .any(|e| format!("{:?}", e.body).contains("attempt 2 of this subtask")),
        "the rerun brief"
    );
    h.finish().await;
}

#[test]
fn read_result_finds_the_old_path_of_a_renamed_file_only() {
    use crate::log::{ChangedFile, ChangedFileStatus};
    use crate::orchestrator::leader::accept::old_path_of;

    let files = vec![
        ChangedFile {
            path: "src/new.rs".to_owned(),
            status: ChangedFileStatus::Renamed,
            old_path: Some("src/old.rs".to_owned()),
        },
        ChangedFile {
            path: "a.rs".to_owned(),
            status: ChangedFileStatus::Modified,
            old_path: None,
        },
    ];
    assert_eq!(old_path_of(Some(&files), "src/new.rs"), Some("src/old.rs"));
    assert_eq!(old_path_of(Some(&files), "a.rs"), None);
    assert_eq!(old_path_of(Some(&files), "missing.rs"), None);
    assert_eq!(old_path_of(None, "src/new.rs"), None);
}
