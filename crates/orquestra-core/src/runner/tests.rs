//! Runner tests: the real adapter drives the fake agent in a real temporary git repository,
//! and the real store records everything. Nothing here calls a real agent CLI.

use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::io::BufReader;
use tokio::sync::{broadcast, oneshot};

use super::*;
use crate::adapter::AgentAdapter;
use crate::adapter::claude_code::ClaudeCodeAdapter;
use crate::event::AgentEvent;
use crate::log::{ChangedFile, ChangedFileStatus, EntryBody, LogEntry, WorkerHint};
use crate::state::InterruptReason;
use crate::store::rows::{
    OrchestrationInsert, PermissionMode, RawLine, TaskRow, WorkerInsert, WorkerRow,
};
use crate::store::{CommittedBatch, Store, StoreConfig, read};
use crate::support::fake_agent::{claude_fixture, fake_agent};
use crate::support::repo::{TempRepo, temp_repo};

const WAIT: Duration = Duration::from_secs(60);

fn fast() -> Timing {
    Timing {
        kill_grace: Duration::from_secs(10),
        pipe_drain: Duration::from_secs(2),
        ..Timing::default()
    }
}

struct Fixture {
    data: TempDir,
    store: Store,
    repo: TempRepo,
    orchestration: OrchestrationId,
    worker: WorkerId,
    worktree: PathBuf,
    branch: String,
    base: String,
}

impl Fixture {
    /// A store, a repository and a queued worker whose row exists, like the orchestrator
    /// leaves them before it starts the runner.
    async fn new() -> Self {
        let data = tempfile::tempdir().expect("data dir");
        let store = Store::open(
            data.path(),
            StoreConfig {
                batch_window: Duration::from_millis(2),
                ..StoreConfig::default()
            },
        )
        .expect("store opens");
        let repo = temp_repo();
        let base = repo.git(&["rev-parse", "HEAD"]).trim().to_owned();
        let orchestration = OrchestrationId::new();
        let short_id = orchestration.short();
        let task_id = crate::id::TaskId::new();
        let worker = WorkerId::new();
        let branch = format!("orquestra/{short_id}/the-task");
        let worktree = data
            .path()
            .join("worktrees")
            .join(&short_id)
            .join("the-task");

        let insert = OrchestrationInsert {
            id: orchestration,
            short_id,
            goal: "goal".into(),
            repo_path: repo.path().display().to_string(),
            base_commit: base.clone(),
            base_ref: Some("main".into()),
            dirty_at_start: false,
            provider: "claude_code".into(),
            model: None,
            concurrency: 1,
            permission_mode: PermissionMode::AcceptEdits,
            allowed_commands: Vec::new(),
            created_at: 1,
            leader: None,
        };
        let task = TaskRow::manual(
            task_id,
            &insert,
            0,
            "The task".into(),
            "the-task".into(),
            "do it".into(),
        );
        let (ack, answer) = oneshot::channel();
        store
            .sender()
            .send(WriteMsg::CreateOrchestration {
                orchestration: insert,
                tasks: vec![task],
                workers: vec![WorkerInsert {
                    id: worker,
                    orchestration_id: orchestration,
                    task_id: Some(task_id),
                    role: crate::state::WorkerRole::Worker,
                    provider: "claude_code".into(),
                    model: None,
                    branch: branch.clone(),
                    worktree_path: worktree.display().to_string(),
                    created_at: 1,
                    attempt: 1,
                    base_commit: Some(base.clone()),
                }],
                ack,
            })
            .await
            .expect("writer is running");
        answer
            .await
            .expect("answer")
            .expect("orchestration created");

        Self {
            data,
            store,
            repo,
            orchestration,
            worker,
            worktree,
            branch,
            base,
        }
    }

    fn context(&self, program: &str, scenario: &Value, timing: Timing) -> WorkerContext {
        let request = LaunchRequest::new(scenario.to_string(), &self.worktree);
        self.context_with(program, request, timing)
    }

    fn context_with(&self, program: &str, request: LaunchRequest, timing: Timing) -> WorkerContext {
        WorkerContext {
            adapter: Arc::new(ClaudeCodeAdapter::with_program(program)),
            request,
            worker_id: self.worker,
            orchestration_id: self.orchestration,
            repo_root: self.repo.path().to_owned(),
            base_commit: self.base.clone(),
            branch: self.branch.clone(),
            worktree: self.worktree.clone(),
            git: Git::default(),
            store: self.store.sender(),
            repo_lock: Arc::new(tokio::sync::Mutex::new(())),
            timing,
            started: None,
        }
    }

    fn fake_context(&self, scenario: &Value, timing: Timing) -> WorkerContext {
        self.context(&fake_agent().to_string_lossy(), scenario, timing)
    }

    /// Runs the fake agent with `scenario` to the end.
    async fn run(&self, scenario: Value) -> WorkerOutcome {
        self.run_with(scenario, fast(), StopSignal::new()).await
    }

    async fn run_with(&self, scenario: Value, timing: Timing, stop: StopSignal) -> WorkerOutcome {
        let context = self.fake_context(&scenario, timing);
        tokio::time::timeout(WAIT, run_worker(context, stop))
            .await
            .expect("the run ends")
    }

    fn row(&self) -> WorkerRow {
        let conn = self.store.reader().expect("reader");
        read::worker(&conn, self.worker)
            .expect("query")
            .expect("worker row")
    }

    fn entries(&self) -> Vec<LogEntry> {
        let conn = self.store.reader().expect("reader");
        read::worker_log_page(&conn, self.worker, 0, 1_000_000).expect("log")
    }

    fn raw_lines(&self) -> Vec<RawLine> {
        let conn = self.store.reader().expect("reader");
        read::raw_lines_page(&conn, self.worker, 0, 1_000_000).expect("raw lines")
    }

    fn records(&self) -> Vec<RunnerRecord> {
        self.entries()
            .into_iter()
            .filter_map(|entry| match entry.body {
                EntryBody::Runner { record } => Some(record),
                EntryBody::Agent { .. } | EntryBody::Orchestrator { .. } => None,
            })
            .collect()
    }

    fn agent_events(&self) -> Vec<AgentEvent> {
        self.entries()
            .into_iter()
            .filter_map(|entry| match entry.body {
                EntryBody::Agent { event } => Some(event),
                EntryBody::Runner { .. } | EntryBody::Orchestrator { .. } => None,
            })
            .collect()
    }

    fn states(&self) -> Vec<WorkerState> {
        self.records()
            .into_iter()
            .filter_map(|record| match record {
                RunnerRecord::StateChanged { state, .. } => Some(state),
                _ => None,
            })
            .collect()
    }

    fn stderr_lines(&self) -> Vec<String> {
        self.records()
            .into_iter()
            .filter_map(|record| match record {
                RunnerRecord::Stderr { text } => Some(text),
                _ => None,
            })
            .collect()
    }

    fn exited(&self) -> (Option<i32>, Option<i32>) {
        self.records()
            .into_iter()
            .find_map(|record| match record {
                RunnerRecord::Exited { code, signal } => Some((code, signal)),
                _ => None,
            })
            .expect("an exited record")
    }

    fn parse_errors(&self) -> Vec<(Option<u64>, String)> {
        self.entries()
            .into_iter()
            .filter_map(|entry| match entry.body {
                EntryBody::Runner {
                    record: RunnerRecord::ParseError { message },
                } => Some((entry.raw_line_seq, message)),
                _ => None,
            })
            .collect()
    }

    fn user_git(&self, args: &[&str]) -> String {
        self.repo.git(args)
    }
}

fn fixture_scenario(name: &str) -> Value {
    json!({ "fixture": claude_fixture(name) })
}

fn failure(reason: WorkerFailureReason) -> Option<StateReason> {
    Some(StateReason::Failure(reason))
}

/// Waits (with a generous timeout, no polling sleeps) for a committed log entry.
async fn wait_for_entry(
    rx: &mut broadcast::Receiver<Arc<CommittedBatch>>,
    wanted: impl Fn(&LogEntry) -> bool,
) -> LogEntry {
    let wait = async {
        loop {
            match rx.recv().await {
                Ok(batch) => {
                    if let Some(entry) = batch.entries.iter().find(|entry| wanted(entry)) {
                        return entry.clone();
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => panic!("the store closed"),
            }
        }
    };
    tokio::time::timeout(WAIT, wait)
        .await
        .expect("the entry was committed")
}

/// Waits until every predicate matched some committed entry, in any order and across batches.
async fn wait_for_all(
    rx: &mut broadcast::Receiver<Arc<CommittedBatch>>,
    wanted: &[&dyn Fn(&LogEntry) -> bool],
) {
    let mut seen = vec![false; wanted.len()];
    let wait = async {
        while !seen.iter().all(|done| *done) {
            match rx.recv().await {
                Ok(batch) => {
                    for entry in &batch.entries {
                        for (index, predicate) in wanted.iter().enumerate() {
                            seen[index] |= predicate(entry);
                        }
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => panic!("the store closed"),
            }
        }
    };
    tokio::time::timeout(WAIT, wait)
        .await
        .expect("the entries were committed");
}

fn is_background_child_line(entry: &LogEntry) -> bool {
    matches!(
        &entry.body,
        EntryBody::Runner { record: RunnerRecord::Stderr { text } }
            if text.starts_with("fake-agent-background-child ")
    )
}

fn is_agent_event(entry: &LogEntry) -> bool {
    matches!(entry.body, EntryBody::Agent { .. })
}

fn is_spawned(entry: &LogEntry) -> bool {
    matches!(
        entry.body,
        EntryBody::Runner {
            record: RunnerRecord::Spawned { .. }
        }
    )
}

fn fixture_lines(name: &str) -> Vec<Vec<u8>> {
    std::fs::read(claude_fixture(name))
        .expect("fixture")
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty())
        .map(<[u8]>::to_vec)
        .collect()
}

fn fixture_events(name: &str) -> Vec<AgentEvent> {
    let mut parser = ClaudeCodeAdapter::new().parser();
    fixture_lines(name)
        .iter()
        .flat_map(|line| {
            parser
                .parse_line(std::str::from_utf8(line).expect("UTF-8 fixture"))
                .expect("fixture line parses")
        })
        .collect()
}

fn fixture_result(name: &str) -> crate::event::RunResult {
    fixture_events(name)
        .into_iter()
        .find_map(|event| match event {
            AgentEvent::Completed(result) => Some(result),
            _ => None,
        })
        .expect("the fixture has a result")
}

#[cfg(unix)]
fn shell(command: &str) -> bool {
    Command::new("sh")
        .args(["-c", command])
        .status()
        .expect("sh runs")
        .success()
}

/// Whether a process still exists. A zombie (dead, not yet reaped by its parent) counts as gone.
#[cfg(unix)]
fn process_exists(pid: u32) -> bool {
    if let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat"))
        && let Some((_, rest)) = stat.rsplit_once(')')
        && rest.trim_start().starts_with('Z')
    {
        return false;
    }
    shell(&format!("kill -0 {pid} 2>/dev/null"))
}

#[cfg(unix)]
async fn wait_until_gone(pid: u32) -> bool {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if !process_exists(pid) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    false
}

fn log_index(kinds: &[String], kind: &str) -> usize {
    kinds
        .iter()
        .position(|candidate| candidate == kind)
        .unwrap_or_else(|| panic!("no {kind} in {kinds:?}"))
}

// ---- success and the log ------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn a_recorded_run_succeeds_and_the_log_tells_the_whole_story() {
    let fx = Fixture::new().await;

    let outcome = fx.run(fixture_scenario("bash_tool.jsonl")).await;

    assert_eq!(
        outcome,
        WorkerOutcome {
            state: WorkerState::Succeeded,
            reason: None,
            message: None
        }
    );
    assert_eq!(
        fx.states(),
        [
            WorkerState::Queued,
            WorkerState::Starting,
            WorkerState::Running,
            WorkerState::Succeeded
        ]
    );
    let kinds: Vec<String> = fx
        .entries()
        .iter()
        .map(|entry| format!("{}/{}", entry.body.source(), entry.body.kind()))
        .collect();
    assert_eq!(
        kinds[..4],
        [
            "runner/state_changed",
            "runner/state_changed",
            "runner/spawned",
            "runner/state_changed"
        ]
    );
    assert_eq!(
        kinds[kinds.len() - 3..],
        [
            "runner/exited",
            "runner/changed_files",
            "runner/state_changed"
        ]
    );
    assert!(log_index(&kinds, "agent/session_started") > log_index(&kinds, "runner/spawned"));
    assert!(log_index(&kinds, "agent/completed") < log_index(&kinds, "runner/exited"));
}

#[tokio::test(flavor = "multi_thread")]
async fn raw_lines_are_stored_byte_exact_and_events_match_the_fixture() {
    let fx = Fixture::new().await;

    fx.run(fixture_scenario("bash_tool.jsonl")).await;

    let stored: Vec<Vec<u8>> = fx.raw_lines().into_iter().map(|line| line.bytes).collect();
    assert_eq!(stored, fixture_lines("bash_tool.jsonl"));
    assert_eq!(fx.agent_events(), fixture_events("bash_tool.jsonl"));
    let agent_entries_without_line = fx
        .entries()
        .iter()
        .filter(|entry| is_agent_event(entry) && entry.raw_line_seq.is_none())
        .count();
    assert_eq!(agent_entries_without_line, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_final_totals_replace_the_estimates() {
    let fx = Fixture::new().await;
    let expected = fixture_result("bash_tool.jsonl");

    fx.run(fixture_scenario("bash_tool.jsonl")).await;

    let row = fx.row();
    assert_eq!(row.state, WorkerState::Succeeded);
    assert!(row.usage_final);
    assert!(row.cost_final);
    assert_eq!(row.usage, expected.usage);
    assert_eq!(row.cost_usd, expected.cost_usd);
    assert_eq!(row.cost_usd, Some(0.0018191000000000001));
    assert_eq!(row.session_id, expected.session_id);
    assert_eq!(row.exit_code, Some(0));
    assert_eq!(row.exit_signal, None);
    assert!(row.pid.is_some());
    assert!(row.started_at.is_some() && row.ended_at.is_some());
    assert!(row.failure.is_none() && row.hints.is_empty());
    assert!(row.last_step.is_some());
    assert_eq!(row.changed_files, Some(Vec::new()));
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_result_the_estimates_stay_marked_as_estimates() {
    let fx = Fixture::new().await;
    // Only the first lines of the stream: a session and a message, no result.
    let partial = fx.data.path().join("partial.jsonl");
    let lines = fixture_lines("bash_tool.jsonl");
    std::fs::write(
        &partial,
        lines[..3]
            .iter()
            .map(|l| [l.as_slice(), b"\n"].concat())
            .collect::<Vec<_>>()
            .concat(),
    )
    .unwrap();

    let outcome = fx.run(json!({ "fixture": partial })).await;

    assert_eq!(outcome.reason, failure(WorkerFailureReason::NoResult));
    let row = fx.row();
    assert!(!row.usage_final);
    assert!(
        !row.cost_final,
        "no provider total, so the cost stays an estimate"
    );
    // The live usage of the one model call seen (input 2, output 16, cache read 11,382, cache
    // write 6,826) priced with the built-in claude-haiku-5-5 row.
    let estimate = row.cost_usd.expect("a live estimate from the price table");
    assert!((estimate - 0.001_487_22).abs() < 1e-12, "{estimate}");
    assert!(row.session_id.is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_brief_arrives_on_stdin_and_the_invocation_is_isolated() {
    let fx = Fixture::new().await;
    let scenario = json!({
        "fixture": claude_fixture("bash_tool.jsonl"),
        "echo_invocation": true
    });
    let mut request = LaunchRequest::new(scenario.to_string(), &fx.worktree);
    request.allowed_commands = vec!["npm test".into(), "node -e".into()];
    request.model = Some("haiku".into());
    let brief_len = request.brief.len();
    let context = fx.context_with(&fake_agent().to_string_lossy(), request, fast());

    let outcome = tokio::time::timeout(WAIT, run_worker(context, StopSignal::new()))
        .await
        .expect("the run ends");

    assert_eq!(outcome.state, WorkerState::Succeeded);
    let echo = fx
        .stderr_lines()
        .into_iter()
        .find_map(|line| {
            line.strip_prefix("fake-agent-invocation ")
                .map(str::to_owned)
        })
        .expect("the invocation echo");
    let echo: Value = serde_json::from_str(&echo).unwrap();
    assert_eq!(echo["stdin_bytes"], brief_len);
    let args: Vec<&str> = echo["args"]
        .as_array()
        .unwrap()
        .iter()
        .map(|arg| arg.as_str().unwrap())
        .collect();
    for flag in [
        "--setting-sources=project",
        "--strict-mcp-config",
        "--permission-mode=acceptEdits",
        "--allowedTools=Bash(npm test *)",
        "--allowedTools=Bash(node -e *)",
        "--model=haiku",
    ] {
        assert!(args.contains(&flag), "{flag} missing from {args:?}");
    }
    assert!(args.iter().any(|arg| arg.starts_with("--tools=")));
    // The spawned record shows the same invocation.
    let spawned = fx.records().into_iter().find_map(|record| match record {
        RunnerRecord::Spawned { program, args, .. } => Some((program, args)),
        _ => None,
    });
    let (program, spawned_args) = spawned.expect("a spawned record");
    assert_eq!(program, fake_agent().to_string_lossy());
    assert_eq!(spawned_args, args);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_large_brief_does_not_deadlock_against_the_output() {
    let fx = Fixture::new().await;
    // The agent reads all of stdin first, then writes: a brief far above the pipe buffer must
    // still get through while the runner keeps reading.
    let scenario = json!({
        "fixture": claude_fixture("bash_tool.jsonl"),
        "stderr": vec!["x".repeat(1000); 200],
        "stdout_before": ["pad"],
        "echo_invocation": true,
    });
    let mut text = scenario.to_string();
    text.truncate(text.len() - 1);
    let padding = " ".repeat(4 * 1024 * 1024);
    let brief = format!("{text}{padding}}}");
    let request = LaunchRequest::new(brief.clone(), &fx.worktree);
    let context = fx.context_with(&fake_agent().to_string_lossy(), request, fast());

    let outcome = tokio::time::timeout(WAIT, run_worker(context, StopSignal::new()))
        .await
        .expect("the run ends");

    assert_eq!(outcome.state, WorkerState::Succeeded);
    let echo = fx
        .stderr_lines()
        .into_iter()
        .find_map(|line| {
            line.strip_prefix("fake-agent-invocation ")
                .map(str::to_owned)
        })
        .expect("echo");
    let echo: Value = serde_json::from_str(&echo).unwrap();
    assert_eq!(echo["stdin_bytes"], brief.len());
}

// ---- failures ------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn a_nonzero_exit_fails_the_worker() {
    let fx = Fixture::new().await;

    let outcome = fx
        .run(json!({ "fixture": claude_fixture("bash_tool.jsonl"), "exit_code": 3 }))
        .await;

    assert_eq!(outcome.state, WorkerState::Failed);
    assert_eq!(outcome.reason, failure(WorkerFailureReason::ExitNonzero));
    let row = fx.row();
    assert_eq!(row.state, WorkerState::Failed);
    assert_eq!(row.exit_code, Some(3));
    let failure = row.failure.expect("failure stored");
    assert_eq!(failure.reason, WorkerFailureReason::ExitNonzero);
    assert!(failure.message.unwrap().contains('3'));
    // A session had started: logging in would not help.
    assert!(row.hints.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_error_result_fails_with_the_providers_message() {
    let fx = Fixture::new().await;
    let expected = fixture_result("model_error.jsonl")
        .text
        .expect("error text");

    let outcome = fx.run(fixture_scenario("model_error.jsonl")).await;

    assert_eq!(outcome.reason, failure(WorkerFailureReason::ResultError));
    assert_eq!(outcome.message.as_deref(), Some(expected.as_str()));
    let row = fx.row();
    let stored = row.failure.expect("failure stored");
    assert_eq!(stored.message.as_deref(), Some(expected.as_str()));
    assert!(row.usage_final);
    assert!(row.hints.is_empty(), "a session started in this fixture");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stream_without_a_result_is_no_result_and_suggests_logging_in() {
    let fx = Fixture::new().await;

    let outcome = fx.run(json!({ "stderr": ["not logged in"] })).await;

    assert_eq!(outcome.reason, failure(WorkerFailureReason::NoResult));
    let row = fx.row();
    assert_eq!(row.hints, [WorkerHint::LogIn]);
    assert_eq!(fx.stderr_lines(), ["not logged in"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_nonzero_exit_before_any_session_suggests_logging_in() {
    let fx = Fixture::new().await;

    let outcome = fx.run(json!({ "exit_code": 1 })).await;

    assert_eq!(outcome.reason, failure(WorkerFailureReason::ExitNonzero));
    assert_eq!(fx.row().hints, [WorkerHint::LogIn]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cli_that_is_not_logged_in_fails_with_the_log_in_hint() {
    // The real behavior (not_logged_in.jsonl): a session starts, then the CLI reports
    // `authentication_failed` and exits 1. The session started, but it was never usable.
    let fx = Fixture::new().await;
    let mut scenario = fixture_scenario("not_logged_in.jsonl");
    scenario["exit_code"] = json!(1);

    let outcome = fx.run(scenario).await;

    assert_eq!(outcome.reason, failure(WorkerFailureReason::ExitNonzero));
    let row = fx.row();
    assert!(row.session_id.is_some(), "the session did start");
    assert_eq!(row.hints, [WorkerHint::LogIn]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_missing_program_is_cli_not_found_with_the_install_hint() {
    let fx = Fixture::new().await;
    let missing = fx.data.path().join("definitely-not-installed");
    let context = fx.context(&missing.to_string_lossy(), &json!({}), fast());

    let outcome = tokio::time::timeout(WAIT, run_worker(context, StopSignal::new()))
        .await
        .expect("the run ends");

    assert_eq!(outcome.state, WorkerState::Failed);
    assert_eq!(outcome.reason, failure(WorkerFailureReason::CliNotFound));
    assert!(
        outcome
            .message
            .unwrap()
            .contains("definitely-not-installed")
    );
    let row = fx.row();
    assert_eq!(row.state, WorkerState::Failed);
    assert_eq!(row.hints, [WorkerHint::InstallCli]);
    assert_eq!(row.pid, None);
    assert_eq!(
        fx.states(),
        [
            WorkerState::Queued,
            WorkerState::Starting,
            WorkerState::Failed
        ]
    );
    assert!(fx.entries().iter().all(|entry| !is_spawned(entry)));
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_cannot_be_executed_is_spawn_failed() {
    let fx = Fixture::new().await;
    let not_executable = fx.data.path().join("not-executable");
    std::fs::write(&not_executable, "#!/bin/sh\n").unwrap();
    let context = fx.context(&not_executable.to_string_lossy(), &json!({}), fast());

    let outcome = tokio::time::timeout(WAIT, run_worker(context, StopSignal::new()))
        .await
        .expect("the run ends");

    assert_eq!(outcome.reason, failure(WorkerFailureReason::SpawnFailed));
    assert!(fx.row().hints.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_invalid_request_is_spawn_failed_and_leaves_no_worktree() {
    let fx = Fixture::new().await;
    let mut request = LaunchRequest::new("   ", &fx.worktree);
    request.model = None;
    let context = fx.context_with(&fake_agent().to_string_lossy(), request, fast());

    let outcome = tokio::time::timeout(WAIT, run_worker(context, StopSignal::new()))
        .await
        .expect("the run ends");

    assert_eq!(outcome.reason, failure(WorkerFailureReason::SpawnFailed));
    assert!(!fx.worktree.exists());
}

// ---- stdout and stderr -----------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn lines_that_are_not_json_or_not_utf8_become_parse_errors_and_the_run_succeeds() {
    let fx = Fixture::new().await;
    let mut scenario = fixture_scenario("bash_tool.jsonl");
    scenario["stdout_before"] = json!(["not json at all", "<bytes:ff fe fd>", ""]);

    let outcome = fx.run(scenario).await;

    assert_eq!(outcome.state, WorkerState::Succeeded);
    let raw = fx.raw_lines();
    assert_eq!(raw[0].bytes, b"not json at all");
    assert_eq!(raw[1].bytes, [0xff, 0xfe, 0xfd]);
    assert_eq!(raw[2].bytes, b"");
    let errors = fx.parse_errors();
    // The empty line is a line the adapter ignores, not an error.
    assert_eq!(errors.len(), 2, "{errors:?}");
    assert_eq!(errors[0].0, Some(raw[0].line_seq));
    assert!(errors[0].1.contains("not valid JSON"), "{}", errors[0].1);
    assert_eq!(
        errors[1],
        (Some(raw[1].line_seq), "line is not valid UTF-8".to_owned())
    );
    // The fixture's events still arrived.
    assert_eq!(fx.agent_events(), fixture_events("bash_tool.jsonl"));
}

#[tokio::test(flavor = "multi_thread")]
async fn crlf_line_endings_are_stripped() {
    let fx = Fixture::new().await;
    let crlf = fx.data.path().join("crlf.jsonl");
    std::fs::write(&crlf, b"{\"type\":\"fake\"}\r\n{\"type\":\"fake\"}\r\n").unwrap();

    fx.run(json!({ "fixture": crlf })).await;

    // The fake agent keeps the \r of its fixture line and adds \n, so the runner sees CRLF.
    let raw = fx.raw_lines();
    assert_eq!(raw.len(), 2);
    assert!(raw.iter().all(|line| line.bytes == b"{\"type\":\"fake\"}"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_ten_mebibyte_line_is_stored_in_full() {
    let fx = Fixture::new().await;
    let size = 10 * 1024 * 1024;
    let mut scenario = fixture_scenario("bash_tool.jsonl");
    scenario["huge_line_bytes"] = json!(size);

    let outcome = fx.run(scenario).await;

    assert_eq!(outcome.state, WorkerState::Succeeded);
    let conn = fx.store.reader().unwrap();
    let first = read::raw_lines_page(&conn, fx.worker, 0, 1)
        .unwrap()
        .remove(0);
    assert_eq!(first.bytes.len(), size);
    assert!(!first.truncated);
    assert!(fx.parse_errors().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_line_above_the_cap_is_stored_truncated_with_a_parse_error() {
    let fx = Fixture::new().await;
    let after = fx.data.path().join("after.jsonl");
    std::fs::write(&after, "{\"type\":\"fake\"}\n").unwrap();
    let timing = Timing {
        max_line_bytes: 1000,
        ..fast()
    };

    fx.run_with(
        json!({ "stdout_before": ["short"], "huge_line_bytes": 5000, "fixture": after }),
        timing,
        StopSignal::new(),
    )
    .await;

    let raw = fx.raw_lines();
    assert_eq!(raw.len(), 3);
    assert_eq!(raw[0].bytes, b"short");
    assert!(!raw[0].truncated);
    assert_eq!(raw[1].bytes.len(), 1000);
    assert!(raw[1].truncated);
    assert_eq!(
        raw[2].bytes, b"{\"type\":\"fake\"}",
        "the line after is intact"
    );
    let notes: Vec<_> = fx
        .parse_errors()
        .into_iter()
        .filter(|(seq, _)| *seq == Some(raw[1].line_seq))
        .collect();
    assert_eq!(notes.len(), 1);
    assert!(notes[0].1.contains("1000"), "{}", notes[0].1);
}

#[tokio::test(flavor = "multi_thread")]
async fn stderr_lines_are_recorded_in_order() {
    let fx = Fixture::new().await;

    let outcome = fx
        .run(json!({
            "fixture": claude_fixture("bash_tool.jsonl"),
            "stderr": ["warning: one", "warning: two", "caf\u{e9}"]
        }))
        .await;

    assert_eq!(outcome.state, WorkerState::Succeeded);
    assert_eq!(
        fx.stderr_lines(),
        ["warning: one", "warning: two", "caf\u{e9}"]
    );
}

// ---- stopping --------------------------------------------------------------------------------

/// Starts a hanging run and waits until the agent printed its first stream line (so its signal
/// setup is done), then returns the stop signal and the join handle.
async fn start_hanging(
    fx: &Fixture,
    extra: Value,
    timing: Timing,
) -> (StopSignal, tokio::task::JoinHandle<WorkerOutcome>) {
    let mut scenario = fixture_scenario("bash_tool.jsonl");
    scenario["hang"] = json!(true);
    for (key, value) in extra.as_object().unwrap() {
        scenario[key] = value.clone();
    }
    let mut rx = fx.store.subscribe();
    let stop = StopSignal::new();
    let context = fx.fake_context(&scenario, timing);
    let handle = tokio::spawn(run_worker(context, stop.clone()));
    // The stream line proves the agent is past its signal setup; the stderr line (when a
    // background child was asked for) travels on its own pipe and may commit later.
    if scenario["spawn_background_child"] == json!(true) {
        wait_for_all(&mut rx, &[&is_agent_event, &is_background_child_line]).await;
    } else {
        wait_for_entry(&mut rx, is_agent_event).await;
    }
    (stop, handle)
}

async fn finish(handle: tokio::task::JoinHandle<WorkerOutcome>) -> WorkerOutcome {
    tokio::time::timeout(WAIT, handle)
        .await
        .expect("the run ends")
        .expect("the runner does not panic")
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn cancel_with_sigterm_honored_ends_cancelled_within_the_grace() {
    let fx = Fixture::new().await;
    let timing = Timing {
        kill_grace: Duration::from_secs(30),
        ..fast()
    };
    let (stop, handle) = start_hanging(&fx, json!({}), timing).await;

    let started = Instant::now();
    assert!(stop.stop(StopReason::Cancel));
    let outcome = finish(handle).await;

    assert!(
        started.elapsed() < Duration::from_secs(20),
        "waited the grace"
    );
    assert_eq!(outcome.state, WorkerState::Cancelled);
    assert_eq!(outcome.reason, None);
    assert_eq!(fx.exited(), (None, Some(15)));
    let row = fx.row();
    assert_eq!(row.state, WorkerState::Cancelled);
    assert!(row.cancel_requested_at.is_some());
    assert!(row.failure.is_none());
    assert_eq!(row.exit_signal, Some(15));
    assert!(row.changed_files.is_some());
    assert!(fx.records().contains(&RunnerRecord::CancelRequested));
    assert_eq!(
        fx.states(),
        [
            WorkerState::Queued,
            WorkerState::Starting,
            WorkerState::Running,
            WorkerState::Cancelled
        ]
    );
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn an_agent_that_ignores_sigterm_is_killed_after_the_grace_and_still_cancelled() {
    let fx = Fixture::new().await;
    let grace = Duration::from_millis(400);
    let timing = Timing {
        kill_grace: grace,
        ..fast()
    };
    let (stop, handle) = start_hanging(&fx, json!({ "ignore_term": true }), timing).await;

    let started = Instant::now();
    stop.stop(StopReason::Cancel);
    let outcome = finish(handle).await;

    assert!(
        started.elapsed() >= grace,
        "killed before the grace ran out"
    );
    assert_eq!(outcome.state, WorkerState::Cancelled);
    assert_eq!(fx.exited(), (None, Some(9)));
    assert_eq!(fx.row().state, WorkerState::Cancelled);
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_stop_for_a_missing_repository_fails_the_worker_with_repo_missing() {
    let fx = Fixture::new().await;
    let (stop, handle) = start_hanging(&fx, json!({}), fast()).await;

    stop.stop(StopReason::RepoMissing);
    let outcome = finish(handle).await;

    assert_eq!(outcome.state, WorkerState::Failed);
    assert_eq!(outcome.reason, failure(WorkerFailureReason::RepoMissing));
    let row = fx.row();
    assert_eq!(
        row.failure.expect("failure").reason,
        WorkerFailureReason::RepoMissing
    );
    assert!(row.hints.is_empty());
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_stop_for_shutdown_interrupts_the_worker() {
    let fx = Fixture::new().await;
    let (stop, handle) = start_hanging(&fx, json!({}), fast()).await;

    stop.stop(StopReason::Shutdown);
    let outcome = finish(handle).await;

    assert_eq!(outcome.state, WorkerState::Interrupted);
    assert_eq!(
        outcome.reason,
        Some(StateReason::Interrupt(InterruptReason::AppClosed))
    );
    let row = fx.row();
    assert_eq!(row.state, WorkerState::Interrupted);
    assert!(row.failure.is_none());
    assert!(row.ended_at.is_some());
    assert!(
        fx.entries().iter().any(|entry| matches!(
            &entry.body,
            EntryBody::Runner {
                record: RunnerRecord::StateChanged {
                    state: WorkerState::Interrupted,
                    reason: Some(StateReason::Interrupt(InterruptReason::AppClosed)),
                    ..
                }
            }
        )),
        "the state change names the reason"
    );
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn the_first_stop_reason_wins() {
    let fx = Fixture::new().await;
    let (stop, handle) = start_hanging(&fx, json!({}), fast()).await;

    assert!(stop.stop(StopReason::Shutdown));
    assert!(!stop.stop(StopReason::Cancel));
    let outcome = finish(handle).await;

    assert_eq!(outcome.state, WorkerState::Interrupted);
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_signal_nobody_sent_is_killed_by_signal() {
    let fx = Fixture::new().await;
    let (_stop, handle) = start_hanging(&fx, json!({}), fast()).await;
    let pid = fx.row().pid.expect("running worker has a pid");

    assert!(shell(&format!("kill -9 {pid}")));
    let outcome = finish(handle).await;

    assert_eq!(outcome.state, WorkerState::Failed);
    assert_eq!(outcome.reason, failure(WorkerFailureReason::KilledBySignal));
    assert_eq!(fx.exited(), (None, Some(9)));
    let row = fx.row();
    assert_eq!(row.exit_signal, Some(9));
    assert!(row.hints.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_before_the_process_exists_spawns_nothing() {
    let fx = Fixture::new().await;
    let stop = StopSignal::new();
    stop.stop(StopReason::Cancel);

    let outcome = fx
        .run_with(fixture_scenario("bash_tool.jsonl"), fast(), stop)
        .await;

    assert_eq!(outcome.state, WorkerState::Cancelled);
    assert_eq!(
        fx.states(),
        [
            WorkerState::Queued,
            WorkerState::Starting,
            WorkerState::Cancelled
        ]
    );
    assert!(fx.entries().iter().all(|entry| !is_spawned(entry)));
    assert!(!fx.worktree.exists());
    assert!(fx.row().cancel_requested_at.is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_started_signal_fires_once_the_starting_transition_is_committed() {
    let fx = Fixture::new().await;
    let mut context = fx.fake_context(&fixture_scenario("bash_tool.jsonl"), fast());
    let (started, wait) = oneshot::channel();
    context.started = Some(started);
    let run = tokio::spawn(run_worker(context, StopSignal::new()));

    tokio::time::timeout(WAIT, wait)
        .await
        .expect("the signal fires")
        .expect("it is sent, not dropped");

    assert_ne!(
        fx.row().state,
        WorkerState::Queued,
        "committed before the signal"
    );
    let outcome = tokio::time::timeout(WAIT, run)
        .await
        .expect("ends")
        .expect("no panic");
    assert_eq!(outcome.state, WorkerState::Succeeded);
}

/// The writer decides between `queued -> starting` and a competing change of the same row.
/// When the other change won, the runner must back off without creating or spawning anything,
/// and without reporting an internal failure.
#[tokio::test(flavor = "multi_thread")]
async fn a_refused_starting_transition_backs_off_without_spawning_anything() {
    let fx = Fixture::new().await;
    fx.store
        .sender()
        .send(WriteMsg::Transition {
            worker_id: fx.worker,
            to: WorkerState::Cancelled,
            reason: None,
            message: None,
            patch: WorkerPatch::default(),
            ack: None,
        })
        .await
        .expect("writer is running");
    let (ack, answer) = oneshot::channel();
    fx.store
        .sender()
        .send(WriteMsg::Flush { ack })
        .await
        .expect("writer is running");
    answer.await.expect("answer").expect("flushed");

    let outcome = fx.run(fixture_scenario("bash_tool.jsonl")).await;

    assert_eq!(outcome.state, WorkerState::Cancelled, "the row's own state");
    assert_eq!(outcome.reason, None, "not reported as an internal failure");
    assert_eq!(fx.states(), [WorkerState::Queued, WorkerState::Cancelled]);
    assert!(fx.entries().iter().all(|entry| !is_spawned(entry)));
    assert!(!fx.worktree.exists());
    assert_eq!(fx.row().state, WorkerState::Cancelled);
}

#[test]
fn the_stop_signal_keeps_the_first_reason_and_wakes_waiters() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    runtime.block_on(async {
        let signal = StopSignal::new();
        let clone = signal.clone();
        assert_eq!(signal.reason(), None);

        let waiter = tokio::spawn(async move {
            clone.stopped().await;
            clone.reason()
        });
        signal.stop(StopReason::RepoMissing);
        signal.stop(StopReason::Cancel);

        assert_eq!(waiter.await.unwrap(), Some(StopReason::RepoMissing));
        assert_eq!(signal.reason(), Some(StopReason::RepoMissing));
    });
}

// ---- background processes and process groups ----------------------------------------------

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_background_child_cannot_hold_the_run_open_and_is_killed() {
    let fx = Fixture::new().await;
    let drain = Duration::from_millis(500);
    let timing = Timing {
        pipe_drain: drain,
        ..fast()
    };
    let mut scenario = fixture_scenario("bash_tool.jsonl");
    scenario["spawn_background_child"] = json!(true);

    let started = Instant::now();
    let outcome = fx.run_with(scenario, timing, StopSignal::new()).await;
    let took = started.elapsed();

    assert_eq!(outcome.state, WorkerState::Succeeded);
    assert!(took < drain + Duration::from_secs(10), "took {took:?}");
    let pid: u32 = fx
        .stderr_lines()
        .iter()
        .find_map(|line| line.strip_prefix("fake-agent-background-child "))
        .expect("the child's pid on stderr")
        .trim()
        .parse()
        .unwrap();
    assert!(
        wait_until_gone(pid).await,
        "background child {pid} is still running"
    );
    assert_eq!(fx.states().last(), Some(&WorkerState::Succeeded));
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_cancel_kills_the_background_child_too() {
    let fx = Fixture::new().await;
    let (stop, handle) =
        start_hanging(&fx, json!({ "spawn_background_child": true }), fast()).await;
    let pid_line = fx
        .stderr_lines()
        .into_iter()
        .find_map(|line| {
            line.strip_prefix("fake-agent-background-child ")
                .map(str::to_owned)
        })
        .expect("the child's pid on stderr");
    let pid: u32 = pid_line.trim().parse().unwrap();
    assert!(process_exists(pid));

    stop.stop(StopReason::Cancel);
    let outcome = finish(handle).await;

    assert_eq!(outcome.state, WorkerState::Cancelled);
    assert!(
        wait_until_gone(pid).await,
        "background child {pid} is still running"
    );
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn dropping_the_run_kills_the_whole_process_group() {
    let fx = Fixture::new().await;
    let (_stop, handle) =
        start_hanging(&fx, json!({ "spawn_background_child": true }), fast()).await;
    let agent = fx.row().pid.expect("pid");
    let child: u32 = fx
        .stderr_lines()
        .iter()
        .find_map(|line| line.strip_prefix("fake-agent-background-child "))
        .expect("the child's pid on stderr")
        .trim()
        .parse()
        .unwrap();

    handle.abort();
    assert!(handle.await.unwrap_err().is_cancelled());

    assert!(
        wait_until_gone(agent).await,
        "agent {agent} is still running"
    );
    assert!(
        wait_until_gone(child).await,
        "child {child} is still running"
    );
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_store_that_goes_away_ends_the_run_without_panicking_and_kills_the_agent() {
    let fx = Fixture::new().await;
    let (stop, handle) = start_hanging(&fx, json!({}), fast()).await;
    let pid = fx.row().pid.expect("pid");
    let Fixture { store, data, .. } = fx;
    tokio::task::spawn_blocking(move || store.shutdown())
        .await
        .unwrap();

    stop.stop(StopReason::Cancel);
    let outcome = finish(handle).await;

    assert_eq!(outcome.state, WorkerState::Failed);
    assert_eq!(outcome.reason, failure(WorkerFailureReason::Internal));
    assert!(wait_until_gone(pid).await, "agent {pid} is still running");
    drop(data);
}

// ---- repository and worktree ---------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn the_worktree_is_created_at_the_base_commit_and_the_users_checkout_is_untouched() {
    let fx = Fixture::new().await;
    let head_before = fx.user_git(&["rev-parse", "HEAD"]);
    let branches_before = fx.user_git(&["branch", "--format=%(refname:short)"]);

    // A new commit in the user's repository after the base was fixed must not move the base.
    std::fs::write(fx.repo.path().join("later.txt"), "later\n").unwrap();
    fx.user_git(&["add", "later.txt"]);
    fx.user_git(&[
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@localhost",
        "commit",
        "--quiet",
        "-m",
        "later",
    ]);
    let head_after_commit = fx.user_git(&["rev-parse", "HEAD"]);
    assert_ne!(head_before, head_after_commit);
    std::fs::write(fx.repo.path().join("scratch.txt"), "dirty\n").unwrap();
    let status_before = fx.user_git(&["status", "--porcelain"]);

    let outcome = fx.run(fixture_scenario("bash_tool.jsonl")).await;

    assert_eq!(outcome.state, WorkerState::Succeeded);
    assert!(fx.worktree.starts_with(fx.data.path()));
    let worktree_head = Command::new("git")
        .args(["-C"])
        .arg(&fx.worktree)
        .args(["rev-parse", "HEAD"])
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&worktree_head.stdout).trim(),
        fx.base
    );
    let worktree_branch = Command::new("git")
        .args(["-C"])
        .arg(&fx.worktree)
        .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&worktree_branch.stdout).trim(),
        fx.branch
    );
    // The user's side: same commit, same checked-out branch, same status; only the new branch.
    assert_eq!(fx.user_git(&["rev-parse", "HEAD"]), head_after_commit);
    assert_eq!(fx.user_git(&["branch", "--show-current"]).trim(), "main");
    assert_eq!(fx.user_git(&["status", "--porcelain"]), status_before);
    let branches_after = fx.user_git(&["branch", "--format=%(refname:short)"]);
    assert_eq!(
        branches_after.lines().collect::<Vec<_>>(),
        branches_before
            .lines()
            .chain(std::iter::once(fx.branch.as_str()))
            .collect::<Vec<_>>()
            .into_iter()
            .fold(Vec::new(), |mut all, name| {
                all.push(name);
                all.sort_unstable();
                all
            })
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_existing_worktree_path_is_refused_before_git_runs() {
    let fx = Fixture::new().await;
    std::fs::create_dir_all(&fx.worktree).unwrap();
    let precious = fx.worktree.join("precious.txt");
    std::fs::write(&precious, "keep me").unwrap();

    let outcome = fx.run(fixture_scenario("bash_tool.jsonl")).await;

    assert_eq!(outcome.state, WorkerState::Failed);
    assert_eq!(outcome.reason, failure(WorkerFailureReason::WorktreeExists));
    assert!(
        outcome
            .message
            .unwrap()
            .contains(&fx.worktree.display().to_string())
    );
    assert_eq!(std::fs::read_to_string(&precious).unwrap(), "keep me");
    // git was never called, so it left no branch behind.
    assert_eq!(fx.user_git(&["branch", "--list", &fx.branch]).trim(), "");
    let row = fx.row();
    assert_eq!(row.state, WorkerState::Failed);
    assert_eq!(
        row.failure.unwrap().reason,
        WorkerFailureReason::WorktreeExists
    );
    assert!(fx.entries().iter().all(|entry| !is_spawned(entry)));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_existing_empty_directory_is_refused_too() {
    let fx = Fixture::new().await;
    std::fs::create_dir_all(&fx.worktree).unwrap();

    let outcome = fx.run(fixture_scenario("bash_tool.jsonl")).await;

    assert_eq!(outcome.reason, failure(WorkerFailureReason::WorktreeExists));
    assert_eq!(fx.user_git(&["branch", "--list", &fx.branch]).trim(), "");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_existing_branch_is_refused_and_left_alone() {
    let fx = Fixture::new().await;
    fx.user_git(&["branch", &fx.branch]);
    let tip = fx.user_git(&["rev-parse", &fx.branch]);

    let outcome = fx.run(fixture_scenario("bash_tool.jsonl")).await;

    assert_eq!(outcome.state, WorkerState::Failed);
    assert_eq!(outcome.reason, failure(WorkerFailureReason::BranchExists));
    assert!(outcome.message.unwrap().contains(&fx.branch));
    assert!(!fx.worktree.exists());
    assert_eq!(fx.user_git(&["rev-parse", &fx.branch]), tip);
    assert_eq!(
        fx.row().failure.unwrap().reason,
        WorkerFailureReason::BranchExists
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_git_failure_is_worktree_failed_with_gits_message() {
    let fx = Fixture::new().await;
    let mut context = fx.fake_context(&fixture_scenario("bash_tool.jsonl"), fast());
    context.base_commit = "0".repeat(40);

    let outcome = tokio::time::timeout(WAIT, run_worker(context, StopSignal::new()))
        .await
        .expect("the run ends");

    assert_eq!(outcome.reason, failure(WorkerFailureReason::WorktreeFailed));
    let message = outcome.message.unwrap();
    assert!(message.contains("worktree add"), "{message}");
    assert!(!fx.worktree.exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repository_that_vanished_fails_the_worker_before_anything_is_created() {
    let fx = Fixture::new().await;
    let mut context = fx.fake_context(&fixture_scenario("bash_tool.jsonl"), fast());
    context.repo_root = fx.data.path().join("gone");

    let outcome = tokio::time::timeout(WAIT, run_worker(context, StopSignal::new()))
        .await
        .expect("the run ends");

    assert_eq!(outcome.reason, failure(WorkerFailureReason::RepoMissing));
    assert!(!fx.worktree.exists());
    assert_eq!(
        fx.states(),
        [
            WorkerState::Queued,
            WorkerState::Starting,
            WorkerState::Failed
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn files_written_without_any_event_show_up_in_changed_files() {
    let fx = Fixture::new().await;
    let mut scenario = fixture_scenario("bash_tool.jsonl");
    scenario["write_files"] = json!([
        { "path": "out.txt", "content": "x" },
        { "path": "sub dir/caf\u{e9}.txt", "content": "y" }
    ]);

    let outcome = fx.run(scenario).await;

    assert_eq!(outcome.state, WorkerState::Succeeded);
    let expected = vec![
        ChangedFile {
            path: "out.txt".into(),
            status: ChangedFileStatus::Added,
        },
        ChangedFile {
            path: "sub dir/caf\u{e9}.txt".into(),
            status: ChangedFileStatus::Added,
        },
    ];
    assert_eq!(fx.row().changed_files, Some(expected.clone()));
    assert!(
        fx.records()
            .contains(&RunnerRecord::ChangedFiles { files: expected })
    );
    // The stream reported no file change at all.
    assert!(
        fx.agent_events().iter().all(
            |event| !matches!(event, AgentEvent::FileChanged { path, .. } if path == "out.txt")
        )
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn files_the_agent_committed_are_changed_files_too() {
    let fx = Fixture::new().await;
    let mut scenario = fixture_scenario("bash_tool.jsonl");
    scenario["write_files"] = json!([{ "path": "README.md", "content": "changed\n" }]);
    scenario["commit"] = json!(true);

    fx.run(scenario).await;

    assert_eq!(
        fx.row().changed_files,
        Some(vec![ChangedFile {
            path: "README.md".into(),
            status: ChangedFileStatus::Modified,
        }])
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_worktree_waits_for_the_repository_mutex() {
    let first = Fixture::new().await;
    let lock = Arc::new(tokio::sync::Mutex::new(()));
    let mut one = first.fake_context(&fixture_scenario("bash_tool.jsonl"), fast());
    one.repo_lock = Arc::clone(&lock);

    let held = lock.lock().await;
    let run = tokio::spawn(run_worker(one, StopSignal::new()));
    // While the repository mutex is held elsewhere the worker cannot create its worktree.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!first.worktree.exists());
    assert!(!run.is_finished());
    drop(held);

    let outcome = finish(run).await;
    assert_eq!(outcome.state, WorkerState::Succeeded);
    assert!(first.worktree.exists());
}

// ---- the line reader -----------------------------------------------------------------------

async fn read_all(data: &[u8], capacity: usize, max: usize) -> Vec<(Vec<u8>, bool)> {
    let mut reader = BufReader::with_capacity(capacity, data);
    let mut buf = Vec::new();
    let mut lines = Vec::new();
    while let Some(line) = read_capped_line(&mut reader, &mut buf, max).await.unwrap() {
        lines.push((buf.clone(), line.truncated));
    }
    lines
}

#[tokio::test]
async fn lines_are_split_on_newlines_whatever_the_chunk_size() {
    for capacity in [1, 2, 3, 7, 64] {
        let got = read_all(b"one\ntwo\r\n\nthree", capacity, 100).await;

        assert_eq!(
            got,
            [
                (b"one".to_vec(), false),
                (b"two".to_vec(), false),
                (Vec::new(), false),
                (b"three".to_vec(), false)
            ],
            "capacity {capacity}"
        );
    }
}

#[tokio::test]
async fn an_empty_stream_has_no_lines_and_a_trailing_newline_no_extra_one() {
    assert!(read_all(b"", 8, 10).await.is_empty());
    assert_eq!(read_all(b"a\n", 8, 10).await, [(b"a".to_vec(), false)]);
}

#[tokio::test]
async fn a_lone_carriage_return_inside_a_line_is_kept() {
    let got = read_all(b"a\rb\n", 2, 10).await;

    assert_eq!(got, [(b"a\rb".to_vec(), false)]);
}

#[tokio::test]
async fn the_cap_keeps_the_start_flags_the_line_and_resumes_at_the_next_one() {
    for capacity in [1, 4, 64] {
        let got = read_all(b"0123456789\nab\nexact\n", capacity, 5).await;

        assert_eq!(
            got,
            [
                (b"01234".to_vec(), true),
                (b"ab".to_vec(), false),
                (b"exact".to_vec(), false)
            ],
            "capacity {capacity}"
        );
    }
}

#[tokio::test]
async fn a_cut_line_without_a_final_newline_is_flagged_too() {
    let got = read_all(b"abcdefgh", 3, 4).await;

    assert_eq!(got, [(b"abcd".to_vec(), true)]);
}
