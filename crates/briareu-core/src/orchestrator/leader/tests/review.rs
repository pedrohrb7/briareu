//! Conductor tests for step 11: checks, review, approval, clean-up and the merge into the
//! user's branch. The leader and the workers are scripted fake agents; the check commands are
//! small scripts committed to the temporary repository.

use serde_json::{Value, json};

use super::workers::{approve_pending, orch_row, planning, replan, sub, task_of};
use super::*;
use crate::orchestrator::leader::review as rv;
use crate::store::rows::{CheckRow, CheckState, SummaryRow, SummaryState};

fn script(repo: &TempRepo, name: &str, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    let path = repo.path().join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("script");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
}

/// Scripts the checks run, committed so the orchestration worktree has them.
fn add_scripts(repo: &TempRepo) {
    script(
        repo,
        "ok.sh",
        "echo \"args: $*\"\necho \"cwd: $(basename \"$(pwd)\")\"\necho \"git dir: ${GIT_DIR:-unset}\"",
    );
    script(repo, "fail.sh", "echo broken >&2\nexit 3");
    script(repo, "slow.sh", "echo $$ > slow.pid\nexec sleep 60");
    script(repo, "big.sh", "seq 1 300000");
    repo.git(&["add", "."]);
    repo.git(&[
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@t",
        "commit",
        "--quiet",
        "--no-verify",
        "-m",
        "scripts",
    ]);
}

fn allow(input: &mut NewLeaderOrchestration) {
    input.allowed_commands = ["./ok.sh", "./fail.sh", "./slow.sh", "./big.sh"]
        .map(str::to_owned)
        .to_vec();
}

fn checks_of(conn: &Connection, id: OrchestrationId) -> Vec<CheckRow> {
    read::checks(conn, id).expect("checks")
}

fn summaries_of(conn: &Connection, id: OrchestrationId) -> Vec<SummaryRow> {
    read::summaries(conn, id).expect("summaries")
}

fn summary_args(subtasks: &[&str], checks: &[&str]) -> Value {
    json!({
        "subtasks": subtasks.iter().map(|s| json!({"subtask": s, "summary": format!("{s} done")})).collect::<Vec<_>>(),
        "checks": checks,
        "known_issues": "none",
        "verdict": "ready",
        "recommendation": "merge",
    })
}

/// Waits until `slow.sh` started in `worktree` has written its pid.
async fn wait_for_slow_script(worktree: &str) {
    let path = std::path::Path::new(worktree).join("slow.pid");
    let deadline = Instant::now() + WAIT;
    while std::fs::read_to_string(&path).map_or(true, |pid| pid.trim().is_empty()) {
        assert!(Instant::now() < deadline, "the slow script never started");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Whether the process `slow.sh` started in `worktree` is still alive (it writes its pid first).
fn slow_script_alive(worktree: &str) -> bool {
    let pid = std::fs::read_to_string(std::path::Path::new(worktree).join("slow.pid"))
        .expect("the slow script wrote its pid");
    std::path::Path::new("/proc").join(pid.trim()).exists()
}

// ---- checks -----------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn a_check_runs_in_the_orchestration_worktree_and_the_leader_gets_the_results() {
    let mut h = Harness::new().await;
    add_scripts(&h.repo);
    let id = h
        .create_with(
            leader(vec![
                call(
                    "run_checks",
                    json!({"commands": ["./ok.sh one", "./fail.sh"]}),
                ),
                end_turn(),
                wait_for("check_finished"),
                end_turn(),
            ]),
            allow,
        )
        .await;
    h.wait("the check to finish", move |conn| {
        checks_of(conn, id)
            .first()
            .is_some_and(|c| c.state == CheckState::Finished)
    })
    .await;
    h.wait_idle_and_settled(id).await;

    let check = checks_of(&h.conn, id).remove(0);
    assert_eq!(check.reference, "c1");
    let results = check.results.as_array().expect("results");
    assert_eq!(results.len(), 2);
    assert_eq!(results[0]["exit_code"], 0);
    let output = results[0]["output"].as_str().expect("output");
    assert!(output.contains("args: one"), "{output}");
    assert!(output.contains("cwd: _orchestration"), "{output}");
    assert!(output.contains("git dir: unset"), "{output}");
    assert_eq!(results[1]["exit_code"], 3);
    assert!(results[1]["output"].as_str().unwrap().contains("broken"));

    let records = h.records(id);
    assert!(
        records
            .iter()
            .any(|r| matches!(r, OrchestratorRecord::CheckRequested { .. }))
    );
    let finished: Vec<u32> = records
        .iter()
        .filter_map(|r| match r {
            OrchestratorRecord::CheckCommandFinished { index, .. } => Some(*index),
            _ => None,
        })
        .collect();
    assert_eq!(finished, vec![0, 1]);
    // The leader was told once.
    assert_eq!(checks_of(&h.conn, id).len(), 1);
    let notices: Vec<_> = h
        .inbox(id)
        .into_iter()
        .filter(|r| r.kind == "check_finished")
        .collect();
    assert_eq!(notices.len(), 1);
    assert!(notices[0].settled_at.is_some());
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn commands_outside_the_allowlist_or_with_shell_operators_refuse_everything() {
    let mut h = Harness::new().await;
    add_scripts(&h.repo);
    let id = h
        .create_with(
            leader(vec![
                call_error("run_checks", json!({"commands": ["./ok.sh", "./other.sh"]})),
                call_error("run_checks", json!({"commands": ["./ok.sh; touch pwned"]})),
                call_error(
                    "run_checks",
                    json!({"commands": ["./ok.sh $(touch pwned)"]}),
                ),
                call_error("run_checks", json!({"commands": ["./ok.sh > pwned"]})),
                call_error("run_checks", json!({"commands": ["./ok.sh 'open"]})),
                end_turn(),
            ]),
            allow,
        )
        .await;
    h.wait_idle_and_settled(id).await;

    assert!(checks_of(&h.conn, id).is_empty());
    let refusals: Vec<_> = h
        .records(id)
        .into_iter()
        .filter_map(|r| match r {
            OrchestratorRecord::CheckRefused { commands, reasons } => Some((commands, reasons)),
            _ => None,
        })
        .collect();
    assert_eq!(refusals.len(), 5);
    assert_eq!(refusals[0].1.len(), 1, "only the bad command is named");
    assert!(
        refusals[1].1[0].contains("shell syntax"),
        "{:?}",
        refusals[1]
    );
    let worktree = h
        .orchestration(id)
        .orchestration_worktree
        .expect("worktree");
    assert!(!std::path::Path::new(&worktree).join("pwned").exists());
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_check_command_that_exceeds_the_timeout_is_stopped_and_reported() {
    let mut h = Harness::new_with(|config| {
        config.timing.check_timeout = Duration::from_millis(400);
    })
    .await;
    add_scripts(&h.repo);
    let id = h
        .create_with(
            leader(vec![
                call(
                    "run_checks",
                    json!({"commands": ["./slow.sh", "./ok.sh after"]}),
                ),
                end_turn(),
                wait_for("check_finished"),
                end_turn(),
            ]),
            allow,
        )
        .await;
    h.wait("the check to finish", move |conn| {
        checks_of(conn, id)
            .first()
            .is_some_and(|c| c.state == CheckState::Finished)
    })
    .await;
    let check = checks_of(&h.conn, id).remove(0);
    let results = check.results.as_array().expect("results");
    assert_eq!(results[0]["timed_out"], true);
    assert_eq!(results[0]["exit_code"], Value::Null);
    // The next command still ran.
    assert_eq!(results[1]["exit_code"], 0);
    assert!(!slow_script_alive(
        &h.orchestration(id)
            .orchestration_worktree
            .expect("worktree")
    ));
    h.wait_idle_and_settled(id).await;
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_long_output_keeps_only_its_tail() {
    let mut h = Harness::new().await;
    add_scripts(&h.repo);
    let id = h
        .create_with(
            leader(vec![
                call("run_checks", json!({"commands": ["./big.sh"]})),
                end_turn(),
                wait_for("check_finished"),
                end_turn(),
            ]),
            allow,
        )
        .await;
    h.wait("the check to finish", move |conn| {
        checks_of(conn, id)
            .first()
            .is_some_and(|c| c.state == CheckState::Finished)
    })
    .await;
    let check = checks_of(&h.conn, id).remove(0);
    let result = &check.results[0];
    let output = result["output"].as_str().expect("output");
    assert_eq!(result["output_truncated"], true);
    assert_eq!(
        output.len(),
        crate::orchestrator::leader::checks::OUTPUT_TAIL_BYTES
    );
    assert!(output.ends_with("300000\n"));
    h.wait_idle_and_settled(id).await;
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn accepting_is_refused_while_a_check_runs_and_cancelling_stops_the_check() {
    let mut h = Harness::new().await;
    add_scripts(&h.repo);
    let id = h
        .create_with(
            planning(
                json!([sub("a", "Add model", &writes("model.txt", "m"), &[])]),
                vec![
                    wait_for("worker_succeeded"),
                    call("run_checks", json!({"commands": ["./slow.sh"]})),
                    call_error("run_checks", json!({"commands": ["./ok.sh"]})),
                    call_error("accept_result", json!({"subtask": "s1"})),
                    end_turn(),
                ],
            ),
            allow,
        )
        .await;
    approve_pending(&mut h, id).await;
    h.wait("the check to run", move |conn| {
        checks_of(conn, id)
            .first()
            .is_some_and(|c| c.state == CheckState::Running)
    })
    .await;
    h.wait_idle_and_settled(id).await;
    assert!(task_of(&h.conn, id, "s1").accepted_at.is_none());
    assert!(h.records(id).iter().any(|r| matches!(
        r,
        OrchestratorRecord::ToolRefused { tool, message }
            if tool == "accept_result" && message.contains("check")
    )));

    wait_for_slow_script(
        &h.orchestration(id)
            .orchestration_worktree
            .expect("worktree"),
    )
    .await;
    h.orch().cancel_orchestration(id).await.expect("cancelled");
    h.wait("the check to be cancelled", move |conn| {
        checks_of(conn, id)
            .first()
            .is_some_and(|c| c.state == CheckState::Cancelled)
    })
    .await;
    assert!(
        h.records(id)
            .iter()
            .any(|r| matches!(r, OrchestratorRecord::CheckCancelled { .. }))
    );
    assert!(!slow_script_alive(
        &h.orchestration(id)
            .orchestration_worktree
            .expect("worktree")
    ));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn closing_the_app_interrupts_a_running_check() {
    let mut h = Harness::new().await;
    add_scripts(&h.repo);
    let id = h
        .create_with(
            leader(vec![
                call("run_checks", json!({"commands": ["./slow.sh"]})),
                end_turn(),
            ]),
            allow,
        )
        .await;
    h.wait("the check to run", move |conn| {
        checks_of(conn, id)
            .first()
            .is_some_and(|c| c.state == CheckState::Running)
    })
    .await;
    let worktree = h
        .orchestration(id)
        .orchestration_worktree
        .expect("worktree");
    wait_for_slow_script(&worktree).await;
    h.reopen().await;
    let check = checks_of(&h.conn, id).remove(0);
    assert_eq!(check.state, CheckState::Interrupted);
    assert!(
        h.records(id)
            .iter()
            .any(|r| matches!(r, OrchestratorRecord::CheckInterrupted { .. }))
    );
    assert!(!slow_script_alive(
        &h.orchestration(id)
            .orchestration_worktree
            .expect("worktree")
    ));
    h.finish().await;
}

// ---- review, approval, clean-up ---------------------------------------------------------------

/// A leader that gets one subtask accepted and submits a summary.
fn one_subtask_leader(file: &str, content: &str) -> Value {
    planning(
        json!([sub("a", "Add model", &writes(file, content), &[])]),
        vec![
            wait_for("worker_succeeded"),
            call("accept_result", json!({"subtask": "s1"})),
            end_turn(),
            wait_for("all_accepted"),
            call("submit_summary", summary_args(&["s1"], &[])),
            end_turn(),
        ],
    )
}

async fn wait_phase(h: &mut Harness, id: OrchestrationId, phase: OrchestrationPhase) {
    h.wait(&format!("phase {phase:?}"), move |conn| {
        orch_row(conn, id).phase == Some(phase)
    })
    .await;
}

/// Creates, runs and approves a one-subtask orchestration; returns when the clean-up is done.
async fn completed(h: &mut Harness, file: &str, content: &str) -> OrchestrationId {
    let id = h.create(one_subtask_leader(file, content)).await;
    approve_pending(h, id).await;
    wait_phase(h, id, OrchestrationPhase::AwaitingReview).await;
    let summary = summaries_of(&h.conn, id).remove(0).id;
    h.orch()
        .approve_result(id, summary)
        .await
        .expect("approved");
    h.wait("the clean-up report", move |conn| {
        orch_row(conn, id).cleanup.is_some()
    })
    .await;
    id
}

#[tokio::test(flavor = "multi_thread")]
async fn review_rounds_approval_and_cleanup() {
    let mut h = Harness::new().await;
    add_scripts(&h.repo);
    let replan_after = replan(json!([
        sub("s1", "Add model", &writes("model.txt", "m"), &[]),
        sub("docs", "Add docs", &writes("docs.txt", "d"), &[]),
    ]));
    let id = h
        .create_with(
            planning(
                json!([sub("a", "Add model", &writes("model.txt", "m"), &[])]),
                vec![
                    wait_for("worker_succeeded"),
                    // Not reviewing yet.
                    call_error("submit_summary", summary_args(&["s1"], &[])),
                    call("accept_result", json!({"subtask": "s1"})),
                    end_turn(),
                    wait_for("all_accepted"),
                    // A subtask missing, an unknown check, a subtask that is not in the plan.
                    call_error("submit_summary", json!({"subtasks": [{"subtask": "s9", "summary": "x"}], "checks": ["c9"], "known_issues": "-", "verdict": "ready", "recommendation": "r"})),
                    call("run_checks", json!({"commands": ["./ok.sh pass"]})),
                    end_turn(),
                    wait_for("check_finished"),
                    call("submit_summary", summary_args(&["s1"], &["c1"])),
                    end_turn(),
                    wait_for("changes_requested"),
                    replan_after,
                    end_turn(),
                    wait_for("plan_approved"),
                    end_turn(),
                    wait_for("worker_succeeded"),
                    call("accept_result", json!({"subtask": "s2"})),
                    end_turn(),
                    wait_for("all_accepted"),
                    call("submit_summary", summary_args(&["s1", "s2"], &["c1"])),
                    end_turn(),
                ],
            ),
            allow,
        )
        .await;
    approve_pending(&mut h, id).await;
    wait_phase(&mut h, id, OrchestrationPhase::AwaitingReview).await;

    // Round 1: the summary has what was accepted, the check and the changed files.
    let first = summaries_of(&h.conn, id).remove(0);
    assert_eq!((first.round, first.state), (1, SummaryState::Pending));
    assert_eq!(first.body["checks"], json!(["c1"]));
    assert_eq!(first.body["subtasks"][0]["ref"], "s1");
    assert_eq!(first.body["subtasks"][0]["title"], "Add model");
    assert_eq!(first.body["verdict"], "ready");
    assert_eq!(first.changed_files.len(), 1);
    assert_eq!(first.changed_files[0].path, "model.txt");
    // Line counts come from numstat between the base and the branch: one new line.
    assert_eq!(
        (first.changed_files[0].added, first.changed_files[0].removed),
        (Some(1), Some(0))
    );
    assert_eq!(
        Some(first.branch_commit.as_str()),
        h.orchestration(id).orchestration_tip.as_deref()
    );
    let refused = h
        .records(id)
        .into_iter()
        .filter(|r| matches!(r, OrchestratorRecord::ToolRefused { tool, .. } if tool == "submit_summary"))
        .count();
    assert_eq!(refused, 2);

    // Request changes: back to planning, the leader is told, an empty feedback is refused.
    assert!(matches!(
        h.orch().request_changes(id, first.id, "  ".into()).await,
        Err(OrchestratorError::Leader(LeaderError::InvalidInput(_)))
    ));
    h.orch()
        .request_changes(id, first.id, "Also add docs".into())
        .await
        .expect("changes requested");
    assert_eq!(
        h.orchestration(id).phase,
        Some(OrchestrationPhase::Planning)
    );
    assert!(matches!(
        h.orch().approve_result(id, first.id).await,
        Err(OrchestratorError::Leader(LeaderError::NotAwaitingReview(_)))
    ));
    approve_pending(&mut h, id).await;
    wait_phase(&mut h, id, OrchestrationPhase::AwaitingReview).await;

    // Round 2 on top of the same branch.
    let rows = summaries_of(&h.conn, id);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].state, SummaryState::ChangesRequested);
    assert_eq!(rows[0].feedback.as_deref(), Some("Also add docs"));
    assert_eq!(rows[1].round, 2);
    assert_eq!(rows[1].changed_files.len(), 2);
    let kinds: Vec<String> = h.inbox(id).into_iter().map(|r| r.kind).collect();
    assert!(kinds.contains(&"changes_requested".to_owned()), "{kinds:?}");

    // Approve: stale summaries are refused, the leader ends `succeeded`, the clean-up runs.
    let workers: Vec<_> = read::workers_of(&h.conn, id)
        .expect("workers")
        .into_iter()
        .filter(|w| w.role == WorkerRole::Worker)
        .collect();
    assert_eq!(workers.len(), 2);
    assert!(matches!(
        h.orch().approve_result(id, first.id).await,
        Err(OrchestratorError::Leader(LeaderError::SummaryNotPending(_)))
    ));
    h.orch()
        .approve_result(id, rows[1].id)
        .await
        .expect("approved");
    h.wait("the clean-up report", move |conn| {
        orch_row(conn, id).cleanup.is_some()
    })
    .await;
    h.wait_leader(id, WorkerState::Succeeded).await;

    let row = h.orchestration(id);
    assert_eq!(row.phase, Some(OrchestrationPhase::Completed));
    assert!(row.finished_at.is_some());
    assert_eq!(summaries_of(&h.conn, id)[1].state, SummaryState::Approved);
    let report: rv::CleanupReport =
        serde_json::from_value(row.cleanup.clone().expect("report")).expect("report");
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(report.deleted_branches.len(), 2);
    assert_eq!(report.removed_worktrees.len(), 3);
    for worker in &workers {
        assert!(!std::path::Path::new(&worker.worktree_path).exists());
        assert!(!h.git_branches().contains(&worker.branch));
    }
    let branch = row.orchestration_branch.clone().expect("branch");
    assert!(h.git_branches().contains(&branch));
    assert!(!std::path::Path::new(&row.orchestration_worktree.expect("worktree")).exists());
    assert!(
        h.records(id)
            .iter()
            .any(|r| matches!(r, OrchestratorRecord::CleanupFinished { .. }))
    );
    // The conductor ended and left nothing behind.
    let deadline = Instant::now() + WAIT;
    while h.orch().inner.registry().sizes() != (0, 0, 0) {
        assert!(Instant::now() < deadline, "the conductor did not end");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    h.finish().await;
}

// ---- merge into the user's branch -------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn the_merge_waits_for_the_branch_and_a_clean_tree_then_merges_once() {
    let mut h = Harness::new().await;
    let id = h.create(one_subtask_leader("model.txt", "m")).await;
    // Not completed yet.
    assert_eq!(
        h.orch().merge_status(id).await.expect("status").blocker,
        Some(rv::MergeBlocker::NotCompleted)
    );
    approve_pending(&mut h, id).await;
    wait_phase(&mut h, id, OrchestrationPhase::AwaitingReview).await;
    let summary = summaries_of(&h.conn, id).remove(0).id;
    h.orch()
        .approve_result(id, summary)
        .await
        .expect("approved");
    h.wait("the clean-up report", move |conn| {
        orch_row(conn, id).cleanup.is_some()
    })
    .await;
    let before = h.repo.git(&["rev-parse", "HEAD"]);

    // A different branch is checked out.
    h.repo.git(&["checkout", "--quiet", "-b", "elsewhere"]);
    let status = h.orch().merge_status(id).await.expect("status");
    assert_eq!(status.base_ref.as_deref(), Some("main"));
    assert_eq!(
        status.blocker,
        Some(rv::MergeBlocker::BranchNotCheckedOut {
            current: Some("elsewhere".into())
        })
    );
    assert!(matches!(
        h.orch().merge_into_base(id).await,
        Err(OrchestratorError::Leader(LeaderError::MergeBlocked(
            rv::MergeBlocker::BranchNotCheckedOut { .. }
        )))
    ));
    h.repo.git(&["checkout", "--quiet", "main"]);

    // An untracked file makes the tree dirty.
    std::fs::write(h.repo.path().join("scratch.txt"), "x").expect("file");
    let status = h.orch().merge_status(id).await.expect("status");
    assert!(matches!(
        status.blocker,
        Some(rv::MergeBlocker::DirtyTree { count: 1, ref paths }) if paths == &["scratch.txt"]
    ));
    assert!(h.orch().merge_into_base(id).await.is_err());
    assert_eq!(
        h.repo.git(&["rev-parse", "HEAD"]),
        before,
        "nothing changed"
    );
    std::fs::remove_file(h.repo.path().join("scratch.txt")).expect("remove");

    // The user's branch moved on meanwhile: the merge still works.
    h.repo.git(&[
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@t",
        "commit",
        "--quiet",
        "--allow-empty",
        "-m",
        "moved",
    ]);
    assert_eq!(
        h.orch().merge_status(id).await.expect("status").blocker,
        None
    );
    let merged = h.orch().merge_into_base(id).await.expect("merged");
    let rv::MergeResult::Merged { commit } = merged else {
        panic!("expected a merge, got {merged:?}");
    };
    assert_eq!(h.repo.git(&["rev-parse", "HEAD"]).trim(), commit);
    assert_eq!(
        std::fs::read_to_string(h.repo.path().join("model.txt")).expect("file"),
        "m"
    );
    let row = h.orchestration(id);
    assert_eq!(row.merge_commit.as_deref(), Some(commit.as_str()));
    assert!(row.merged_at.is_some());
    assert!(h.records(id).iter().any(|r| matches!(
        r,
        OrchestratorRecord::MergeIntoBase { outcome, .. } if outcome == "merged"
    )));
    assert_eq!(
        h.orch().merge_status(id).await.expect("status").blocker,
        Some(rv::MergeBlocker::AlreadyMerged)
    );
    assert!(matches!(
        h.orch().merge_into_base(id).await,
        Err(OrchestratorError::Leader(LeaderError::MergeBlocked(
            rv::MergeBlocker::AlreadyMerged
        )))
    ));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_merge_conflict_aborts_and_leaves_the_users_branch_unchanged() {
    let mut h = Harness::new().await;
    let id = completed(&mut h, "shared.txt", "from the orchestration\n").await;
    std::fs::write(h.repo.path().join("shared.txt"), "from the user\n").expect("file");
    h.repo.git(&["add", "shared.txt"]);
    h.repo.git(&[
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@t",
        "commit",
        "--quiet",
        "-m",
        "user change",
    ]);
    let before = h.repo.git(&["rev-parse", "HEAD"]);

    let result = h.orch().merge_into_base(id).await.expect("answered");
    assert_eq!(
        result,
        rv::MergeResult::Conflicts {
            files: vec!["shared.txt".into()]
        }
    );
    assert_eq!(h.repo.git(&["rev-parse", "HEAD"]), before);
    assert_eq!(h.repo.git(&["status", "--porcelain"]), "");
    assert_eq!(
        std::fs::read_to_string(h.repo.path().join("shared.txt")).expect("file"),
        "from the user\n"
    );
    let row = h.orchestration(id);
    assert_eq!((row.merged_at, row.merge_commit), (None, None));
    // The orchestration branch is still there for a manual merge.
    assert!(
        h.git_branches()
            .contains(&row.orchestration_branch.expect("branch"))
    );
    assert!(h.records(id).iter().any(|r| matches!(
        r,
        OrchestratorRecord::MergeIntoBase { outcome, .. } if outcome == "conflicts"
    )));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_orchestration_started_from_a_detached_head_has_no_merge_action() {
    let mut h = Harness::new().await;
    h.repo.git(&["checkout", "--quiet", "--detach"]);
    let id = completed(&mut h, "model.txt", "m").await;
    let status = h.orch().merge_status(id).await.expect("status");
    assert_eq!(status.base_ref, None);
    assert_eq!(status.blocker, Some(rv::MergeBlocker::DetachedStart));
    assert!(h.orch().merge_into_base(id).await.is_err());
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_changed_orchestration_branch_blocks_the_merge() {
    let mut h = Harness::new().await;
    let id = completed(&mut h, "model.txt", "m").await;
    let branch = h.orchestration(id).orchestration_branch.expect("branch");
    h.repo.git(&["branch", "-f", &branch, "main"]);
    assert_eq!(
        h.orch().merge_status(id).await.expect("status").blocker,
        Some(rv::MergeBlocker::OrchestrationBranchChanged)
    );
    h.repo.git(&["branch", "-D", &branch]);
    assert_eq!(
        h.orch().merge_status(id).await.expect("status").blocker,
        Some(rv::MergeBlocker::OrchestrationBranchMissing)
    );
    h.finish().await;
}

// ---- the approval never blocks the clean-up ----------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn a_leader_that_ignores_the_closed_stdin_is_stopped_after_the_grace_period() {
    let mut h = Harness::new_with(|config| {
        config.timing.kill_grace = Duration::from_millis(500);
    })
    .await;
    // After its summary the fake leader sleeps for ever: it never notices that stdin closed.
    let mut scenario = one_subtask_leader("model.txt", "m");
    scenario["steps"]
        .as_array_mut()
        .expect("steps")
        .push(json!("hang"));
    let id = h.create(scenario).await;
    approve_pending(&mut h, id).await;
    wait_phase(&mut h, id, OrchestrationPhase::AwaitingReview).await;
    let summary = summaries_of(&h.conn, id).remove(0).id;
    let started = Instant::now();
    h.orch()
        .approve_result(id, summary)
        .await
        .expect("approved");
    h.wait("the clean-up report", move |conn| {
        orch_row(conn, id).cleanup.is_some()
    })
    .await;
    assert!(started.elapsed() >= Duration::from_millis(500));
    let leader = h.leader(id);
    assert!(
        !leader.state.is_active(),
        "the leader was stopped: {:?}",
        leader.state
    );
    let row = h.orchestration(id);
    assert_eq!(row.phase, Some(OrchestrationPhase::Completed));
    let report: rv::CleanupReport =
        serde_json::from_value(row.cleanup.expect("report")).expect("report");
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    h.finish().await;
}

// ---- a crash during the clean-up ---------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn startup_resumes_a_cleanup_a_crash_interrupted() {
    let mut h = Harness::new().await;
    let id = completed(&mut h, "model.txt", "m").await;
    h.wait_leader(id, WorkerState::Succeeded).await;
    let row = h.orchestration(id);
    let branch = row.orchestration_branch.clone().expect("branch");
    let worktree = row.orchestration_worktree.clone().expect("worktree");
    let workers: Vec<_> = read::workers_of(&h.conn, id)
        .expect("workers")
        .into_iter()
        .filter(|w| w.role == WorkerRole::Worker)
        .collect();
    assert!(!std::path::Path::new(&worktree).exists());

    // Simulate the crash: the report was never written, and the orchestration worktree and a
    // worker branch are still there.
    let data = h.data.path().to_path_buf();
    if let Some(orch) = h.orch.take() {
        orch.shutdown().await;
    }
    {
        let db = rusqlite::Connection::open(data.join("briareu.sqlite3")).expect("database");
        db.execute(
            "UPDATE orchestrations SET cleanup = NULL WHERE id = ?1",
            [id],
        )
        .expect("clear the report");
    }
    h.repo
        .git(&["worktree", "add", "--quiet", &worktree, &branch]);
    let worker_branch = workers[0].branch.clone();
    h.repo.git(&["branch", &worker_branch, &branch]);

    h.reopen().await;
    h.wait("the clean-up report", move |conn| {
        orch_row(conn, id).cleanup.is_some()
    })
    .await;
    let row = h.orchestration(id);
    let report: rv::CleanupReport =
        serde_json::from_value(row.cleanup.expect("report")).expect("report");
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(report.removed_worktrees, vec![worktree.clone()]);
    assert_eq!(report.deleted_branches, vec![worker_branch.clone()]);
    assert!(!std::path::Path::new(&worktree).exists());
    let branches = h.git_branches();
    assert!(!branches.contains(&worker_branch));
    assert!(branches.contains(&branch));
    assert!(
        h.records(id)
            .iter()
            .filter(|r| matches!(r, OrchestratorRecord::CleanupFinished { .. }))
            .count()
            >= 2
    );
    // The conductor ended by itself.
    let deadline = Instant::now() + WAIT;
    while h.orch().inner.registry().sizes() != (0, 0, 0) {
        assert!(Instant::now() < deadline, "the conductor did not end");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    h.finish().await;
}
