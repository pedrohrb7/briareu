//! Conductor tests for step 11: checks, review, approval, clean-up and, after the approval, apply
//! and undo on the user's folder. The leader and the workers are scripted fake agents; the check commands are
//! small scripts committed to the temporary repository.

use serde_json::{Value, json};

use super::workers::{approve_pending, orch_row, planning, replan, sub, task_of};
use super::*;
use crate::apply::ConflictKind;
use crate::id::{ApplyId, NoticeId, WorkerId};
use crate::log::{FileOutcome, RollbackReason};
use crate::orchestrator::apply::{ApplyPreviewData, ApplyResult, Blocker, MarkersConfirmation};
use crate::orchestrator::leader::review as rv;
use crate::store::rows::{
    ApplyMode, ApplyPatch, ApplyRow, ApplySource, ApplyState, CheckRow, CheckState, NoticeKind,
    SummaryRow, SummaryState,
};
use crate::store::writer::apply::RowChange;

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

// ---- apply to the user's folder ---------------------------------------------------------------

/// The blocker an apply call was refused with.
fn blocker_of<T>(result: &Result<T, OrchestratorError>) -> Option<&Blocker> {
    match result {
        Err(OrchestratorError::ApplyBlocked(blocker)) => Some(blocker),
        _ => None,
    }
}

async fn preview_of(h: &Harness, id: OrchestrationId) -> ApplyPreviewData {
    h.orch().preview_apply(id, None).await.expect("preview")
}

/// Previews and applies in clean mode; the apply must go through.
async fn apply_clean(h: &Harness, id: OrchestrationId) -> ApplyRow {
    let token = preview_of(h, id).await.preview.token;
    match h
        .orch()
        .apply_with_confirmation(id, None, &token, None)
        .await
        .expect("apply")
    {
        ApplyResult::Applied(row) => row,
        other => panic!("expected an applied result, got {other:?}"),
    }
}

fn applies_of(conn: &Connection, id: OrchestrationId) -> Vec<ApplyRow> {
    read::applies(conn, id).expect("applies")
}

fn folder_file(h: &Harness, name: &str) -> Option<String> {
    std::fs::read_to_string(h.repo.path().join(name)).ok()
}

#[tokio::test(flavor = "multi_thread")]
async fn approving_never_merges_and_leaves_the_folder_alone() {
    let mut h = Harness::new().await;
    let head = h.repo.git(&["rev-parse", "HEAD"]);
    let id = completed(&mut h, "model.txt", "m").await;

    assert_eq!(h.repo.git(&["rev-parse", "HEAD"]), head);
    assert_eq!(h.repo.git(&["status", "--porcelain"]), "");
    assert_eq!(folder_file(&h, "model.txt"), None);
    let row = h.orchestration(id);
    assert_eq!((row.merged_at, row.merge_commit), (None, None));
    assert!(applies_of(&h.conn, id).is_empty());
    assert!(
        !h.records(id)
            .iter()
            .any(|r| matches!(r, OrchestratorRecord::MergeIntoBase { .. })),
        "nothing writes the merge record any more"
    );

    // The accepted work waits to be applied, on a completed orchestration too (rule 17, 21).
    let preview = preview_of(&h, id).await;
    assert_eq!(preview.source, ApplySource::Orchestration);
    assert_eq!(preview.start_branch.as_deref(), Some("main"));
    assert!(!preview.branch_differs);
    assert_eq!(preview.subtasks.len(), 1);
    assert_eq!(preview.subtasks[0].reference.as_deref(), Some("s1"));
    assert_eq!(preview.preview.files.len(), 1);
    assert_eq!(preview.preview.files[0].path, "model.txt");
    assert!(preview.preview.conflicts.is_empty());
    assert_eq!(
        h.repo.git(&["status", "--porcelain"]),
        "",
        "a preview writes nothing"
    );
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn apply_undo_and_apply_again_after_completion() {
    let mut h = Harness::new().await;
    let head = h.repo.git(&["rev-parse", "HEAD"]);
    let id = completed(&mut h, "model.txt", "m").await;
    let orchestration = h.orchestration(id);

    let first = apply_clean(&h, id).await;
    assert_eq!((first.seq, first.state), (1, ApplyState::Applied));
    assert_eq!(first.source, ApplySource::Orchestration);
    assert_eq!(first.worker_id, None);
    assert_eq!(first.from_commit, orchestration.base_commit);
    assert_eq!(first.to_commit, orchestration.orchestration_tip);
    assert_eq!(first.folder_branch.as_deref(), Some("main"));
    assert_eq!(first.folder_head.as_deref(), Some(head.trim()));
    assert_eq!(first.subtasks[0].reference.as_deref(), Some("s1"));
    assert_eq!(first.files[0].path, "model.txt");
    assert_eq!(first.files[0].outcome, FileOutcome::Written);
    assert!(first.applied_at.is_some() && !first.snapshot_pruned);
    assert_eq!(folder_file(&h, "model.txt").as_deref(), Some("m"));
    assert_eq!(h.repo.git(&["rev-parse", "HEAD"]), head, "no commit");
    assert_eq!(h.repo.git(&["status", "--porcelain"]), "?? model.txt\n");
    let records = h.records(id);
    assert!(records.iter().any(|r| matches!(
        r,
        OrchestratorRecord::ApplyPrepared { seq: 1, files, .. } if files.len() == 1
    )));
    assert!(records.iter().any(|r| matches!(
        r,
        OrchestratorRecord::Applied { seq: 1, changed: 1, with_markers: 0, subtask_refs, .. }
            if subtask_refs == &["s1"]
    )));

    // Nothing is pending any more (rule 3).
    let again = h.orch().preview_apply(id, None).await;
    assert_eq!(blocker_of(&again), Some(&Blocker::NothingToApply));

    // Undo (rules 12, 14): the folder is as it was and the work is pending again.
    let undone = h.orch().undo_apply(id, first.id).await.expect("undone");
    assert_eq!(undone.state, ApplyState::Undone);
    let report = undone.undo_report.clone().expect("report");
    assert_eq!(report.restored, ["model.txt"]);
    assert!(report.left.is_empty());
    assert_eq!(folder_file(&h, "model.txt"), None);
    assert!(undone.snapshot_pruned && undone.undone_at.is_some());
    let snapshot = std::path::Path::new(&undone.snapshot_dir);
    assert!(!snapshot.join("before").exists() && snapshot.join("manifest.json").exists());
    assert!(h.records(id).iter().any(|r| matches!(
        r,
        OrchestratorRecord::UndoStarted { apply_id } if *apply_id == first.id
    )));
    assert!(h.records(id).iter().any(|r| matches!(
        r,
        OrchestratorRecord::Undone { apply_id, restored, .. }
            if *apply_id == first.id && restored == &["model.txt"]
    )));
    let twice = h.orch().undo_apply(id, first.id).await;
    assert_eq!(blocker_of(&twice), Some(&Blocker::AlreadyUndone));
    let unknown = h.orch().undo_apply(id, ApplyId::new()).await;
    assert!(matches!(unknown, Err(OrchestratorError::ApplyNotFound(_))));

    // Apply, undo, apply (rule 14): the base of the second apply is the base commit again.
    let second = apply_clean(&h, id).await;
    assert_eq!(
        (second.seq, second.from_commit),
        (2, orchestration.base_commit)
    );
    assert_eq!(folder_file(&h, "model.txt").as_deref(), Some("m"));
    let late = h.orch().undo_apply(id, first.id).await;
    assert_eq!(blocker_of(&late), Some(&Blocker::AlreadyUndone));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stale_token_and_conflicts_write_nothing_and_markers_leave_a_notice() {
    let mut h = Harness::new().await;
    let id = completed(&mut h, "README.md", "agent\n").await;
    let token = preview_of(&h, id).await.preview.token;

    // The user edits the same lines meanwhile: the token is stale and the new preview shows it.
    std::fs::write(h.repo.path().join("README.md"), "user\n").expect("edit");
    let ApplyResult::Changed(changed) = h
        .orch()
        .apply_with_confirmation(id, None, &token, None)
        .await
        .expect("answered")
    else {
        panic!("expected a changed preview");
    };
    assert_eq!(changed.preview.conflicts.len(), 1);
    assert_eq!(changed.preview.conflicts[0].kind, ConflictKind::SameLines);
    assert!(applies_of(&h.conn, id).is_empty());

    // Confirmed, but clean mode refuses conflicts and writes nothing.
    let token = changed.preview.token.clone();
    let result = h
        .orch()
        .apply_with_confirmation(id, None, &token, None)
        .await
        .expect("answered");
    assert!(matches!(result, ApplyResult::Conflicts(_)), "{result:?}");
    assert!(applies_of(&h.conn, id).is_empty());
    assert_eq!(folder_file(&h, "README.md").as_deref(), Some("user\n"));

    // With conflict markers the file holds both sides and a notice asks the user to look.
    let ApplyResult::Applied(row) = h
        .orch()
        .apply_with_confirmation(
            id,
            None,
            &token,
            Some(MarkersConfirmation {
                with_markers: 1,
                keep_yours: 0,
            }),
        )
        .await
        .expect("applied")
    else {
        panic!("expected an applied result");
    };
    assert_eq!(row.mode, ApplyMode::ConflictMarkers);
    assert_eq!(row.files[0].outcome, FileOutcome::ConflictMarkers);
    let text = folder_file(&h, "README.md").expect("file");
    assert!(text.contains("<<<<<<<") && text.contains("user") && text.contains("agent"));
    let notices = read::open_notices(&h.conn, id).expect("notices");
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].kind, NoticeKind::ConflictMarkers);
    assert_eq!(notices[0].apply_id, Some(row.id));
    assert_eq!(notices[0].body.files, ["README.md"]);
    assert_eq!(notices[0].worker_id, h.leader(id).id);

    // Dismissing keeps the record, removes it from Needs you, and is idempotent.
    let notice_id = notices[0].id;
    let dismissed = h
        .orch()
        .dismiss_notice(id, notice_id)
        .await
        .expect("dismissed");
    assert!(dismissed.dismissed_at.is_some());
    assert!(read::open_notices(&h.conn, id).expect("notices").is_empty());
    assert_eq!(read::notices(&h.conn, id).expect("notices").len(), 1);
    let again = h.orch().dismiss_notice(id, notice_id).await.expect("again");
    assert_eq!(again.dismissed_at, dismissed.dismissed_at);
    assert_eq!(
        h.records(id)
            .iter()
            .filter(|r| matches!(r, OrchestratorRecord::NoticeDismissed { .. }))
            .count(),
        1
    );
    let unknown = h.orch().dismiss_notice(id, NoticeId::new()).await;
    assert!(matches!(unknown, Err(OrchestratorError::NoticeNotFound(_))));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn blockers_name_the_reason_and_change_nothing() {
    let mut h = Harness::new().await;
    let id = completed(&mut h, "model.txt", "m").await;
    let head = h.repo.git(&["rev-parse", "HEAD"]);

    // A leader orchestration has no worker to choose.
    let refused = h.orch().preview_apply(id, Some(WorkerId::new())).await;
    assert!(matches!(refused, Err(OrchestratorError::InvalidInput(_))));

    // A merge the user has not finished (rule: operation in progress).
    std::fs::write(
        h.repo.path().join(".git/MERGE_HEAD"),
        format!("{}\n", head.trim()),
    )
    .expect("merge head");
    let preview = h.orch().preview_apply(id, None).await;
    assert_eq!(
        blocker_of(&preview),
        Some(&Blocker::OperationInProgress {
            operation: "merge".into()
        })
    );
    let applied = h
        .orch()
        .apply_with_confirmation(id, None, "any", None)
        .await;
    assert!(matches!(
        blocker_of(&applied),
        Some(Blocker::OperationInProgress { .. })
    ));
    std::fs::remove_file(h.repo.path().join(".git/MERGE_HEAD")).expect("remove");
    assert!(applies_of(&h.conn, id).is_empty());

    // The repository went away.
    let applied = apply_clean(&h, id).await;
    std::fs::rename(h.repo.path().join(".git"), h.repo.path().join(".git-away")).expect("move");
    let preview = h.orch().preview_apply(id, None).await;
    assert_eq!(blocker_of(&preview), Some(&Blocker::RepoMissing));
    let undo = h.orch().undo_apply(id, applied.id).await;
    assert_eq!(blocker_of(&undo), Some(&Blocker::RepoMissing));
    std::fs::rename(h.repo.path().join(".git-away"), h.repo.path().join(".git")).expect("back");
    assert_eq!(folder_file(&h, "model.txt").as_deref(), Some("m"));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn startup_rolls_back_an_interrupted_apply_and_finishes_an_interrupted_undo() {
    let mut h = Harness::new().await;
    let id = completed(&mut h, "model.txt", "m").await;
    let leader = h.leader(id).id;

    // A crash in the middle of an apply: the row says `applying`, the file is in the folder.
    let row = apply_clean(&h, id).await;
    set_state(&h, id, leader, row.id, ApplyState::Applying).await;
    assert_eq!(folder_file(&h, "model.txt").as_deref(), Some("m"));
    let blocked = h.orch().preview_apply(id, None).await;
    assert_eq!(blocker_of(&blocked), Some(&Blocker::ApplyInProgress));
    h.reopen().await;

    let recovered = read::apply(&h.conn, row.id).expect("query").expect("row");
    assert_eq!(recovered.state, ApplyState::RolledBack);
    let report = recovered.rollback.expect("report");
    assert_eq!(report.reason, RollbackReason::Interrupted);
    assert!(report.left.is_empty());
    assert_eq!(folder_file(&h, "model.txt"), None, "nothing was applied");
    assert!(!std::path::Path::new(&recovered.snapshot_dir).exists());
    assert_eq!(h.orch().recovery().rolled_back_applies, [row.id]);
    assert!(h.records(id).iter().any(|r| matches!(
        r,
        OrchestratorRecord::ApplyRolledBack { apply_id, reason: RollbackReason::Interrupted, .. }
            if *apply_id == row.id
    )), "the record is in the leader's log");

    // A crash in the middle of an undo: it is done again.
    let second = apply_clean(&h, id).await;
    assert_eq!(second.seq, 2);
    set_state(&h, id, leader, second.id, ApplyState::Undoing).await;
    h.reopen().await;
    let recovered = read::apply(&h.conn, second.id)
        .expect("query")
        .expect("row");
    assert_eq!(recovered.state, ApplyState::Undone);
    assert_eq!(
        recovered.undo_report.expect("report").restored,
        ["model.txt"]
    );
    assert_eq!(folder_file(&h, "model.txt"), None);
    assert!(recovered.snapshot_pruned);
    assert_eq!(h.orch().recovery().finished_undos, [second.id]);
    assert!(h.records(id).iter().any(|r| matches!(
        r,
        OrchestratorRecord::Undone { apply_id, .. } if *apply_id == second.id
    )));
    // The work can be applied again.
    assert_eq!(apply_clean(&h, id).await.seq, 3);
    h.finish().await;
}

/// Puts an apply row back in `state`, like the row a crash leaves.
async fn set_state(
    h: &Harness,
    id: OrchestrationId,
    leader: WorkerId,
    apply: ApplyId,
    state: ApplyState,
) {
    h.orch()
        .inner
        .write_changes(
            id,
            vec![crate::orchestrator::leader::entry(
                leader,
                OrchestratorRecord::UndoStarted { apply_id: apply },
            )],
            vec![RowChange::PatchApply(
                apply,
                ApplyPatch {
                    state: Some(state),
                    ..ApplyPatch::default()
                },
            )],
        )
        .await
        .expect("the row is patched");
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
