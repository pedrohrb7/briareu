//! The leader orchestration methods of the core API (spec 7), one success path and every error
//! code, driven by the fake agent as the leader. Nothing here calls the real CLI.

mod api_support;
mod support;

use api_support::{
    Env, call, end_turn, leader_scenario, plan_subtask, planning, resumable_scenario,
    state_wrapper, wait_detail, wait_for, writes,
};
use briareu_core::api::{
    ApiErrorCode, CheckState, LeaderAction, MergeBlocker, OrchestrationMode, OrchestrationStage,
    Party, PlanInput, PlanStatus, PlanSubtaskInput, QuestionState, SubtaskStatus, SummaryState,
    WorkerRole, WorkerState,
};
use serde_json::json;

fn one_subtask() -> serde_json::Value {
    json!([plan_subtask(
        "a",
        "Add model",
        &writes("model.txt", "m"),
        &[]
    )])
}

/// A leader that gets one subtask accepted, checks and submits its summary.
fn full_flow() -> serde_json::Value {
    planning(
        one_subtask(),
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
                json!({
                    "subtasks": [{"subtask": "s1", "summary": "model added"}],
                    "checks": ["c1"],
                    "known_issues": "none",
                    "verdict": "ready",
                    "recommendation": "merge",
                }),
            ),
            end_turn(),
        ],
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn a_leader_orchestration_runs_from_creation_to_merge_through_the_api() {
    let env = Env::new().await;
    env.add_big_script();
    let mut input = env.leader_input(&full_flow());
    input.allowed_commands = vec!["./big.sh".to_owned()];
    let created = env.core.create_leader_orchestration(input).await.unwrap();
    let id = created.summary.id;

    // The creation answer: a leader, no subtasks yet, nothing for the user.
    assert_eq!(created.summary.mode, OrchestrationMode::Leader);
    assert_eq!(created.summary.stage, Some(OrchestrationStage::Planning));
    assert_eq!(created.workers.len(), 1);
    let leader = &created.workers[0];
    assert_eq!(leader.role, WorkerRole::Leader);
    assert_eq!((leader.task_id, leader.position), (None, None));
    assert_eq!(leader.state, WorkerState::Starting);
    assert_eq!(leader.attempt, 1);
    assert!(created.tasks.is_empty() && created.subtasks.is_empty());
    assert_eq!(created.summary.needs_user, Default::default());
    assert!(created.summary.orchestration_branch.is_some());
    assert_eq!(
        created.summary.leader.as_ref().unwrap().worker_id,
        leader.id
    );
    assert_eq!(created.summary.worker_counts, Default::default());

    // The leader proposes: the plan waits for the user.
    let pending = wait_detail(&env.core, id, "a pending plan", |d| {
        d.summary.needs_user.plan_version.is_some()
    })
    .await;
    assert_eq!(
        pending.summary.stage,
        Some(OrchestrationStage::AwaitingApproval)
    );
    assert_eq!(pending.summary.needs_user.plan_version, Some(1));
    let plan = &pending.plans[0];
    assert_eq!(
        (plan.version, plan.status, plan.author),
        (1, PlanStatus::Pending, Party::Leader)
    );
    assert_eq!(plan.subtasks[0].reference, "s1");
    assert_eq!(plan.diff, None);
    assert_eq!(env.core.get_plan_version(id, 1).await.unwrap(), *plan);
    assert_eq!(
        env.core.get_plan_version(id, 7).await.unwrap_err().code,
        ApiErrorCode::NotFound
    );
    // Nothing runs before the approval, and a subtask exists only after it.
    assert!(pending.subtasks.is_empty());

    // Refusals: empty feedback, a version that is not pending.
    let empty = env.core.reject_plan(id, 1, "  ".into()).await.unwrap_err();
    assert_eq!(empty.code, ApiErrorCode::InvalidInput);
    assert_eq!(empty.fields[0].field, "feedback");
    let stale = env.core.approve_plan(id, 9, None).await.unwrap_err();
    assert_eq!(stale.code, ApiErrorCode::Conflict);
    let invalid = env
        .core
        .approve_plan(
            id,
            1,
            Some(PlanInput {
                subtasks: vec![PlanSubtaskInput {
                    key: "x".into(),
                    title: " ".into(),
                    brief: "b".into(),
                    provider: None,
                    model: None,
                    depends_on: vec!["nope".into()],
                    rerun: false,
                }],
            }),
        )
        .await
        .unwrap_err();
    assert_eq!(invalid.code, ApiErrorCode::InvalidInput);
    assert!(invalid.fields.len() >= 2, "{:?}", invalid.fields);

    let approved = env.core.approve_plan(id, 1, None).await.unwrap();
    assert_eq!(approved.plans[0].status, PlanStatus::Approved);
    assert_eq!(approved.subtasks.len(), 1);
    assert_eq!(approved.subtasks[0].reference, "s1");
    assert!(approved.summary.needs_user.plan_version.is_none());

    // The subtask runs, is accepted, the checks run and the summary arrives.
    let review = wait_detail(&env.core, id, "the summary", |d| {
        d.summary.needs_user.review.is_some()
    })
    .await;
    assert_eq!(
        review.summary.stage,
        Some(OrchestrationStage::AwaitingReview)
    );
    let subtask = &review.subtasks[0];
    assert_eq!(subtask.status, SubtaskStatus::Accepted);
    assert_eq!(subtask.attempts, 1);
    assert!(subtask.accepted.is_some() && subtask.latest_worker_id.is_some());
    assert!(subtask.blocked_by.is_empty() && subtask.held_by_version.is_none());
    let worker = review
        .workers
        .iter()
        .find(|w| w.role == WorkerRole::Worker)
        .unwrap();
    assert_eq!(worker.task_id, Some(subtask.id));
    assert_eq!(worker.position, Some(0));
    assert_eq!(worker.title, "Add model");
    assert!(worker.base_commit.is_some());
    // The leader counts in the totals, not in the worker counts.
    assert_eq!(review.summary.worker_counts.succeeded, 1);
    let leader_row = review
        .workers
        .iter()
        .find(|w| w.role == WorkerRole::Leader)
        .unwrap();
    let summed: u64 = review.workers.iter().map(|w| w.usage.output).sum();
    assert_eq!(review.summary.totals.usage.output, summed);
    assert!(leader_row.cost_usd.is_some());
    assert!(
        review.summary.totals.cost_usd.unwrap() >= leader_row.cost_usd.unwrap(),
        "the leader's cost is in the total"
    );

    // The check output is cut to 4 KiB and the full text is one log entry away.
    let check = &review.checks[0];
    assert_eq!(
        (check.reference.as_str(), check.state),
        ("c1", CheckState::Finished)
    );
    let result = &check.results[0];
    assert!(result.output_truncated && result.output.len() <= 4096);
    assert!(result.output.trim_end().ends_with("3000"));
    let entry = env
        .core
        .get_log_entry(leader_row.id, result.output_seq.expect("the entry"))
        .await
        .unwrap();
    let briareu_core::api::EntryBody::Orchestrator {
        record: briareu_core::api::OrchestratorRecord::CheckCommandFinished { output, .. },
    } = entry.body
    else {
        panic!("not a check entry");
    };
    assert!(output.len() > 4096 && output.starts_with("1\n"));

    let summary = &review.summaries[0];
    assert_eq!((summary.round, summary.state), (1, SummaryState::Pending));
    assert_eq!(summary.body.subtasks[0].reference, "s1");
    assert_eq!(summary.body.checks, vec!["c1".to_owned()]);
    assert_eq!(summary.changed_files[0].path, "model.txt");
    assert_eq!(review.summary.needs_user.review, Some(summary.id));

    // The merge is not available before the approval.
    let status = env.core.get_merge_status(id).await.unwrap();
    assert!(!status.available);
    assert_eq!(status.blocker, Some(MergeBlocker::NotCompleted));
    assert_eq!(status.target_branch.as_deref(), Some("main"));
    let blocked = env.core.merge_into_base(id).await.unwrap();
    assert_eq!(
        (blocked.merged, blocked.blocker),
        (false, Some(MergeBlocker::NotCompleted))
    );

    // Approval completes it; the clean-up report arrives; the merge works once.
    let done = env.core.approve_result(id, summary.id).await.unwrap();
    assert_eq!(done.summary.stage, Some(OrchestrationStage::Completed));
    assert_eq!(done.summary.needs_user, Default::default());
    assert!(done.summary.finished_at.is_some());
    let stale = env.core.approve_result(id, summary.id).await.unwrap_err();
    assert_eq!(stale.code, ApiErrorCode::Conflict);
    let cleaned = wait_detail(
        &env.core,
        id,
        "the clean-up and the end of the leader",
        |d| {
            d.summary.cleanup.is_some()
                && d.workers
                    .iter()
                    .all(|w| !matches!(w.state, WorkerState::Running | WorkerState::Idle))
        },
    )
    .await;
    let report = cleaned.summary.cleanup.as_ref().unwrap();
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(report.deleted_branches.len(), 1);
    assert_eq!(
        cleaned
            .workers
            .iter()
            .find(|w| w.role == WorkerRole::Leader)
            .unwrap()
            .state,
        WorkerState::Succeeded
    );

    let status = env.core.get_merge_status(id).await.unwrap();
    assert!(status.available && status.blocker.is_none());
    let merged = env.core.merge_into_base(id).await.unwrap();
    assert!(merged.merged);
    let commit = merged.commit.unwrap();
    assert_eq!(env.repo.git(&["rev-parse", "HEAD"]).trim(), commit);
    let after = env.core.get_orchestration(id).await.unwrap();
    assert_eq!(after.summary.merge.as_ref().unwrap().commit, commit);
    let again = env.core.merge_into_base(id).await.unwrap();
    assert_eq!(
        (again.merged, again.blocker),
        (false, Some(MergeBlocker::AlreadyMerged))
    );

    // A finished orchestration takes no more decisions.
    assert_eq!(
        env.core.cancel_orchestration(id).await.unwrap_err().code,
        ApiErrorCode::Conflict
    );
    assert_eq!(
        env.core
            .send_leader_message(id, "late".into())
            .await
            .unwrap_err()
            .code,
        ApiErrorCode::Conflict
    );
    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn questions_messages_and_changes_requests() {
    let env = Env::new().await;
    let scenario = leader_scenario(vec![
        call(
            "ask_user",
            json!({"question": "Which database?", "context": "It shapes the plan.", "suggestion": "Postgres."}),
        ),
        end_turn(),
        wait_for("user_answer"),
        end_turn(),
        wait_for("user_message"),
        end_turn(),
    ]);
    let id = env.create_leader(&scenario).await.summary.id;

    let asked = wait_detail(&env.core, id, "the question", |d| {
        !d.summary.needs_user.questions.is_empty()
    })
    .await;
    assert_eq!(asked.summary.needs_user.questions, vec!["q1".to_owned()]);
    let question = &asked.questions[0];
    assert_eq!(question.state, QuestionState::Open);
    assert_eq!(question.addressed_to, Party::User);
    assert_eq!(question.suggestion.as_deref(), Some("Postgres."));
    assert_eq!(question.context.as_deref(), Some("It shapes the plan."));
    assert_eq!(question.asked_by.role, WorkerRole::Leader);
    assert_eq!(question.asked_by.subtask_ref, None);

    let empty = env
        .core
        .answer_question(question.id, " ".into())
        .await
        .unwrap_err();
    assert_eq!(empty.code, ApiErrorCode::InvalidInput);
    assert_eq!(empty.fields[0].field, "answer");
    let unknown = env
        .core
        .answer_question(
            "00000000-0000-4000-8000-000000000001".parse().unwrap(),
            "x".into(),
        )
        .await
        .unwrap_err();
    assert_eq!(unknown.code, ApiErrorCode::NotFound);

    let answered = env
        .core
        .answer_question(question.id, "Postgres.".into())
        .await
        .unwrap();
    assert_eq!(answered.state, QuestionState::Answered);
    assert_eq!(answered.answer.as_deref(), Some("Postgres."));
    assert_eq!(answered.answered_by, Some(Party::User));
    let twice = env
        .core
        .answer_question(question.id, "Again".into())
        .await
        .unwrap_err();
    assert_eq!(twice.code, ApiErrorCode::Conflict);

    // A message to the leader is stored, delivered and shown in the detail.
    let too_long = env
        .core
        .send_leader_message(id, "x".repeat(20_001))
        .await
        .unwrap_err();
    assert_eq!(too_long.code, ApiErrorCode::InvalidInput);
    assert_eq!(
        env.core
            .send_leader_message(id, "".into())
            .await
            .unwrap_err()
            .fields[0]
            .field,
        "text"
    );
    let message = env
        .core
        .send_leader_message(id, "  Do not touch the database layer.  ".into())
        .await
        .unwrap();
    assert_eq!(message.text, "Do not touch the database layer.");
    assert!(message.seq >= 1 && message.delivered_at.is_none() || message.delivered_at.is_some());
    let settled = wait_detail(&env.core, id, "the message to be settled", |d| {
        d.leader_messages
            .first()
            .is_some_and(|m| m.settled_at.is_some())
    })
    .await;
    assert_eq!(settled.leader_messages.len(), 1);
    assert!(settled.leader_messages[0].delivered_at.is_some());
    assert!(settled.summary.needs_user.questions.is_empty());

    // Cancelling ends it; the message and the answer are refused after that.
    let cancelled = env.core.cancel_orchestration(id).await.unwrap();
    assert_eq!(cancelled.summary.stage, Some(OrchestrationStage::Cancelled));
    assert!(cancelled.summary.finished_at.is_some());
    assert_eq!(
        env.core
            .send_leader_message(id, "hi".into())
            .await
            .unwrap_err()
            .code,
        ApiErrorCode::Conflict
    );
    assert_eq!(
        env.core.cancel_orchestration(id).await.unwrap_err().code,
        ApiErrorCode::Conflict
    );
    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn requested_changes_send_the_orchestration_back_to_planning() {
    let env = Env::new().await;
    let scenario = planning(
        one_subtask(),
        vec![
            wait_for("worker_succeeded"),
            call("accept_result", json!({"subtask": "s1"})),
            end_turn(),
            wait_for("all_accepted"),
            call(
                "submit_summary",
                json!({
                    "subtasks": [{"subtask": "s1", "summary": "done"}],
                    "checks": [],
                    "known_issues": "none",
                    "verdict": "ready",
                    "recommendation": "merge",
                }),
            ),
            end_turn(),
            wait_for("changes_requested"),
            end_turn(),
        ],
    );
    let id = env.create_leader(&scenario).await.summary.id;
    let pending = wait_detail(&env.core, id, "the plan", |d| {
        d.summary.needs_user.plan_version.is_some()
    })
    .await;
    // A rejection is recorded with its feedback and the leader gets another turn.
    let wrong = env
        .core
        .reject_plan(
            id,
            pending.summary.needs_user.plan_version.unwrap(),
            "x".repeat(20_001),
        )
        .await
        .unwrap_err();
    assert_eq!(wrong.code, ApiErrorCode::InvalidInput);
    env.core.approve_plan(id, 1, None).await.unwrap();
    let review = wait_detail(&env.core, id, "the summary", |d| {
        d.summary.needs_user.review.is_some()
    })
    .await;
    let summary = review.summaries[0].id;

    let blank = env
        .core
        .request_changes(id, summary, "  ".into())
        .await
        .unwrap_err();
    assert_eq!(blank.code, ApiErrorCode::InvalidInput);
    let changed = env
        .core
        .request_changes(id, summary, "Also add docs".into())
        .await
        .unwrap();
    assert_eq!(changed.summary.stage, Some(OrchestrationStage::Planning));
    assert_eq!(changed.summaries[0].state, SummaryState::ChangesRequested);
    assert_eq!(
        changed.summaries[0].feedback.as_deref(),
        Some("Also add docs")
    );
    assert_eq!(changed.summary.needs_user, Default::default());
    let stale = env.core.approve_result(id, summary).await.unwrap_err();
    assert_eq!(stale.code, ApiErrorCode::Conflict);
    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_leader_is_restarted_and_the_branch_is_checked() {
    let env = Env::with(|config| config.claude_program = state_wrapper(&config.data_dir)).await;
    let state = env.data.path().join("fake-state");
    let scenario = resumable_scenario(
        &state,
        vec![json!({"end_turn": {"is_error": true}})],
        vec![wait_for("restarted"), end_turn()],
    );
    let id = env.create_leader(&scenario).await.summary.id;

    let failed = wait_detail(&env.core, id, "the failed leader", |d| {
        d.summary.needs_user.leader_action.is_some()
    })
    .await;
    assert_eq!(
        failed.summary.needs_user.leader_action,
        Some(LeaderAction::Restart)
    );
    assert_eq!(
        failed.summary.stage,
        Some(OrchestrationStage::LeaderStopped)
    );
    let leader = failed
        .workers
        .iter()
        .find(|w| w.role == WorkerRole::Leader)
        .unwrap();
    assert_eq!(leader.state, WorkerState::Failed);
    assert!(leader.failure.is_some() && leader.ended_at.is_some());

    // The orchestration branch gone, then moved: no restart.
    let branch = failed.summary.orchestration_branch.clone().unwrap();
    let tip = env
        .repo
        .git(&["rev-parse", &format!("refs/heads/{branch}")]);
    let tip = tip.trim();
    env.repo
        .git(&["update-ref", "-d", &format!("refs/heads/{branch}")]);
    assert_eq!(
        env.core.restart_leader(id).await.unwrap_err().code,
        ApiErrorCode::OrchestrationBranchMissing
    );
    env.repo.git(&[
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@localhost",
        "commit",
        "--allow-empty",
        "-q",
        "--no-verify",
        "-m",
        "moved",
    ]);
    env.repo
        .git(&["update-ref", &format!("refs/heads/{branch}"), "main"]);
    assert_eq!(
        env.core.restart_leader(id).await.unwrap_err().code,
        ApiErrorCode::OrchestrationBranchChanged
    );
    env.repo
        .git(&["update-ref", &format!("refs/heads/{branch}"), tip]);

    let restarted = env.core.restart_leader(id).await.unwrap();
    assert_eq!(restarted.workers[0].attempt, 2);
    let running = wait_detail(&env.core, id, "the leader to run again", |d| {
        d.workers
            .iter()
            .any(|w| w.role == WorkerRole::Leader && w.state == WorkerState::Idle)
    })
    .await;
    // The row kept its old failure, but the view does not show it while the leader runs.
    let leader = running
        .workers
        .iter()
        .find(|w| w.role == WorkerRole::Leader)
        .unwrap();
    assert!(
        leader.failure.is_none() && leader.ended_at.is_none(),
        "{leader:?}"
    );
    assert_eq!(leader.attempt, 2);
    assert_eq!(running.summary.needs_user.leader_action, None);
    assert_eq!(
        env.core.restart_leader(id).await.unwrap_err().code,
        ApiErrorCode::Conflict
    );

    // The repository gone: a stopped leader cannot be restarted.
    std::fs::remove_dir_all(env.repo.path().join(".git")).expect("remove .git");
    wait_detail(&env.core, id, "the leader to stop", |d| {
        d.workers
            .iter()
            .any(|w| w.role == WorkerRole::Leader && w.state == WorkerState::Failed)
    })
    .await;
    assert_eq!(
        env.core.restart_leader(id).await.unwrap_err().code,
        ApiErrorCode::RepoNotFound
    );
    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn creation_errors_have_their_own_codes() {
    let env = Env::new().await;
    let scenario = leader_scenario(vec![end_turn()]);

    let mut unknown = env.leader_input(&scenario);
    unknown.leader.provider = "codex".to_owned();
    assert_eq!(
        env.core
            .create_leader_orchestration(unknown)
            .await
            .unwrap_err()
            .code,
        ApiErrorCode::LeaderUnavailable
    );

    let mut blank = env.leader_input(&scenario);
    blank.leader.provider = " ".to_owned();
    let error = env
        .core
        .create_leader_orchestration(blank)
        .await
        .unwrap_err();
    assert_eq!(error.code, ApiErrorCode::InvalidInput);
    assert_eq!(error.fields[0].field, "leader.provider");

    let mut model = env.leader_input(&scenario);
    model.leader.model = Some("  ".to_owned());
    let error = env
        .core
        .create_leader_orchestration(model)
        .await
        .unwrap_err();
    assert_eq!(error.fields[0].field, "leader.model");

    let mut goal = env.leader_input(&scenario);
    goal.goal = " ".to_owned();
    goal.concurrency = Some(0);
    let error = env
        .core
        .create_leader_orchestration(goal)
        .await
        .unwrap_err();
    assert_eq!(error.code, ApiErrorCode::InvalidInput);
    assert!(error.fields.iter().any(|f| f.field == "goal"));
    assert!(error.fields.iter().any(|f| f.field == "concurrency"));

    let mut missing = env.leader_input(&scenario);
    missing.repo_path = env.data.path().join("nowhere").display().to_string();
    assert_eq!(
        env.core
            .create_leader_orchestration(missing)
            .await
            .unwrap_err()
            .code,
        ApiErrorCode::RepoNotFound
    );

    std::fs::write(env.repo.path().join("dirty.txt"), "x").unwrap();
    let error = env
        .core
        .create_leader_orchestration(env.leader_input(&scenario))
        .await
        .unwrap_err();
    assert_eq!(error.code, ApiErrorCode::DirtyTreeUnconfirmed);
    let mut confirmed = env.leader_input(&scenario);
    confirmed.confirm_dirty = true;
    let detail = env
        .core
        .create_leader_orchestration(confirmed)
        .await
        .unwrap();
    assert!(detail.summary.dirty_at_start);
    env.shutdown().await;

    // A program that is not there cannot lead.
    let env = Env::with(|config| config.claude_program = "/nonexistent/agent".to_owned()).await;
    assert_eq!(
        env.core
            .create_leader_orchestration(env.leader_input(&scenario))
            .await
            .unwrap_err()
            .code,
        ApiErrorCode::LeaderUnavailable
    );
    let info = env.core.app_info().await.unwrap();
    assert_eq!(info.leaders.len(), 1);
    assert_eq!(info.leaders[0].provider, "claude_code");
    assert!(!info.leaders[0].installed && info.leaders[0].supports_tools);
    assert_eq!(info.last_leader, None);
    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn app_info_lists_the_leaders_and_remembers_the_last_one() {
    let env = Env::new().await;
    let info = env.core.app_info().await.unwrap();
    assert_eq!(info.limits.message_max, 20_000);
    assert_eq!(
        (
            info.limits.feedback_max,
            info.limits.answer_max,
            info.limits.key_max
        ),
        (20_000, 20_000, 40)
    );
    assert_eq!(
        (info.limits.model_max, info.limits.rationale_max),
        (200, 10_000)
    );
    assert!(info.leaders[0].installed && info.leaders[0].supports_tools);
    assert_eq!(info.leaders[0].label, "Claude Code");
    assert_eq!(info.last_leader, None);

    let mut input = env.leader_input(&leader_scenario(vec![end_turn()]));
    input.leader.model = Some("haiku".to_owned());
    env.core.create_leader_orchestration(input).await.unwrap();
    // A manual orchestration does not change it.
    env.create(
        vec![api_support::scenario_task("a", &json!({"hang": true}))],
        1,
    )
    .await;
    let info = env.core.app_info().await.unwrap();
    let last = info.last_leader.unwrap();
    assert_eq!(
        (last.provider.as_str(), last.model.as_deref()),
        ("claude_code", Some("haiku"))
    );
    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn manual_orchestrations_look_as_before_and_refuse_the_leader_methods() {
    let env = Env::new().await;
    let detail = env
        .create(
            vec![api_support::scenario_task("a", &json!({"hang": true}))],
            1,
        )
        .await;
    let id = detail.summary.id;
    assert_eq!(detail.summary.mode, OrchestrationMode::Manual);
    assert_eq!(
        (
            detail.summary.stage,
            detail.summary.leader.clone(),
            detail.summary.orchestration_branch.clone()
        ),
        (None, None, None)
    );
    assert_eq!(detail.summary.needs_user, Default::default());
    assert_eq!(detail.tasks.len(), 1);
    assert!(detail.subtasks.is_empty() && detail.plans.is_empty());
    assert_eq!(detail.workers[0].role, WorkerRole::Worker);
    assert_eq!(detail.workers[0].position, Some(0));
    assert_eq!(detail.summary.worker_counts.queued, 1);

    for error in [
        env.core.cancel_orchestration(id).await.unwrap_err(),
        env.core.approve_plan(id, 1, None).await.unwrap_err(),
        env.core.restart_leader(id).await.unwrap_err(),
        env.core
            .send_leader_message(id, "hi".into())
            .await
            .unwrap_err(),
    ] {
        assert_eq!(error.code, ApiErrorCode::Conflict, "{error:?}");
    }
    assert_eq!(
        env.core.get_merge_status(id).await.unwrap_err().code,
        ApiErrorCode::Conflict
    );
    // Unknown ids are not found.
    let unknown = "00000000-0000-4000-8000-000000000001".parse().unwrap();
    assert_eq!(
        env.core
            .cancel_orchestration(unknown)
            .await
            .unwrap_err()
            .code,
        ApiErrorCode::NotFound
    );
    assert_eq!(
        env.core.get_merge_status(unknown).await.unwrap_err().code,
        ApiErrorCode::NotFound
    );
    assert_eq!(
        env.core
            .get_plan_version(unknown, 1)
            .await
            .unwrap_err()
            .code,
        ApiErrorCode::NotFound
    );
    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_leader_cut_off_by_a_restart_shows_interrupted_and_can_be_resumed() {
    use briareu_core::api::Briareu;
    use tokio::runtime::Handle;

    let env = Env::with(|config| config.claude_program = state_wrapper(&config.data_dir)).await;
    let state = env.data.path().join("fake-state");
    // The leader proposes a plan and then hangs mid-turn: the plan is pending when the app
    // closes, and "interrupted" still wins over "awaiting approval" (spec 7).
    let scenario = resumable_scenario(
        &state,
        vec![
            call(
                "propose_plan",
                json!({"rationale": "r", "subtasks": one_subtask()}),
            ),
            json!("hang"),
        ],
        vec![wait_for("restarted"), end_turn()],
    );
    let id = env.create_leader(&scenario).await.summary.id;
    wait_detail(&env.core, id, "the plan", |d| {
        d.summary.needs_user.plan_version.is_some()
    })
    .await;
    let api_support::Env { data, repo, core } = env;
    core.shutdown().await;

    let reopened = Briareu::open(
        {
            let mut config = api_support::core_config(data.path());
            config.claude_program = state_wrapper(data.path());
            config
        },
        Handle::current(),
    )
    .await
    .unwrap();
    let detail = reopened.get_orchestration(id).await.unwrap();
    assert_eq!(detail.summary.stage, Some(OrchestrationStage::Interrupted));
    assert_eq!(
        detail.summary.needs_user.leader_action,
        Some(LeaderAction::Resume)
    );
    assert_eq!(detail.summary.needs_user.plan_version, Some(1));
    let resumed = reopened.restart_leader(id).await.unwrap();
    assert_eq!(resumed.workers[0].attempt, 2);
    reopened.shutdown().await;
    drop(repo);
}
