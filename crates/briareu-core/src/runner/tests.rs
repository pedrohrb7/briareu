//! Runner tests: the real adapter drives the fake agent in a real temporary git repository,
//! and the real store records everything. Nothing here calls a real agent CLI.

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::io::BufReader;
use tokio::sync::{broadcast, oneshot};

use super::*;
use crate::adapter::claude_code::ClaudeCodeAdapter;
use crate::adapter::{AgentAdapter, GuardAttachment, McpAttachment, SandboxSpec};
use crate::event::AgentEvent;
use crate::log::{
    ChangedFile, ChangedFileStatus, EntryBody, LogEntry, OrchestratorRecord, WorkerHint,
};
use crate::orchestrator::sandbox::{self, TempSettings};
use crate::state::InterruptReason;
use crate::store::rows::{
    LeaderSetup, OrchestrationInsert, PermissionMode, RawLine, TaskRow, WorkerInsert, WorkerRow,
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

/// A local HTTP server that answers every request with an empty 200, the way the guard answers a
/// call it has no objection to. Its thread lives until the test process ends.
fn allow_all_hook_server() -> String {
    use std::io::{Read, Write};

    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("bind");
    let port = listener.local_addr().expect("addr").port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            std::thread::spawn(move || {
                let mut received = Vec::new();
                let mut chunk = [0u8; 4096];
                loop {
                    let Ok(read) = stream.read(&mut chunk) else {
                        return;
                    };
                    if read == 0 {
                        return;
                    }
                    received.extend_from_slice(&chunk[..read]);
                    let Some(end) = received.windows(4).position(|w| w == b"\r\n\r\n") else {
                        continue;
                    };
                    let head = String::from_utf8_lossy(&received[..end]).to_lowercase();
                    let length = head
                        .lines()
                        .find_map(|line| line.strip_prefix("content-length:"))
                        .and_then(|value| value.trim().parse::<usize>().ok())
                        .unwrap_or(0);
                    if received.len() >= end + 4 + length {
                        break;
                    }
                }
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
            });
        }
    });
    format!("http://127.0.0.1:{port}/hooks")
}

struct Fixture {
    /// Where the guard's hooks go (see [`allow_all_hook_server`]).
    hook_url: String,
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
        let branch = format!("briareu/{short_id}/the-task");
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
            allow_git_remotes: false,
            workers_config: crate::adapter::ConfigSource::Isolated,
            leader_config: None,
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
            hook_url: allow_all_hook_server(),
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

    /// The guard every worker launch needs. Its hook server lets every call through (the fake
    /// agent plays the hooks around the `Bash` calls of a replayed stream too).
    fn guard(&self) -> GuardAttachment {
        GuardAttachment {
            hook_url: self.hook_url.clone(),
            bearer_token: "tok-secret".into(),
            settings_path: self
                .data
                .path()
                .join("run")
                .join(format!("{}-1.settings.json", self.worker)),
            allow_remotes: false,
        }
    }

    /// Private temporary folders under the fixture's own data directory, never the home.
    fn temp_settings(&self) -> TempSettings {
        TempSettings {
            root: self.data.path().join("tmp-root"),
            owner: self.data.path().display().to_string(),
            xdg_runtime_dir: None,
            tmp_parent: self.data.path().join("no-tmp"),
        }
    }

    /// The private folder this fixture's worker gets.
    fn tmpdir(&self) -> PathBuf {
        self.temp_settings()
            .root
            .join(self.orchestration.short())
            .join(&self.worker.to_string()[..8])
    }

    fn context_with(
        &self,
        program: &str,
        mut request: LaunchRequest,
        timing: Timing,
    ) -> WorkerContext {
        if request.role == AgentRole::Worker && request.guard.is_none() {
            request.guard = Some(self.guard());
        }
        WorkerContext {
            temp: self.temp_settings(),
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
            leader: None,
            leftover_commit: false,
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
    // The fake agent also echoes the answers of the hooks it played around the `Bash` call.
    let own: Vec<String> = fx
        .stderr_lines()
        .into_iter()
        .filter(|line| !line.starts_with("fake-agent-hook"))
        .collect();
    assert_eq!(own, ["warning: one", "warning: two", "caf\u{e9}"]);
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
            old_path: None,
        },
        ChangedFile {
            path: "sub dir/caf\u{e9}.txt".into(),
            status: ChangedFileStatus::Added,
            old_path: None,
        },
    ];
    assert_eq!(fx.row().changed_files, Some(expected.clone()));
    assert!(fx.records().contains(&RunnerRecord::ChangedFiles {
        files: expected,
        result_commit: Some(fx.base.clone()),
        uncommitted: true,
    }));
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
            old_path: None,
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

// ---- leader sessions -------------------------------------------------------------------------

impl Fixture {
    /// A leader orchestration: its row is `starting` and its worktree exists, like the
    /// conductor leaves them before it starts the leader's runner.
    async fn new_leader() -> Self {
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
        let worker = WorkerId::new();
        let branch = format!("briareu/{short_id}");
        let worktree = data
            .path()
            .join("worktrees")
            .join(&short_id)
            .join("_orchestration");
        repo.git(&[
            "worktree",
            "add",
            "--quiet",
            "-b",
            &branch,
            &worktree.display().to_string(),
            &base,
        ]);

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
            concurrency: 2,
            permission_mode: PermissionMode::AcceptEdits,
            allowed_commands: Vec::new(),
            allow_git_remotes: false,
            workers_config: crate::adapter::ConfigSource::Isolated,
            leader_config: None,
            created_at: 1,
            leader: Some(LeaderSetup {
                leader_provider: "claude_code".into(),
                leader_model: None,
                orchestration_branch: branch.clone(),
                orchestration_worktree: worktree.display().to_string(),
                orchestration_tip: base.clone(),
            }),
        };
        let leader = WorkerInsert {
            id: worker,
            orchestration_id: orchestration,
            task_id: None,
            role: crate::state::WorkerRole::Leader,
            provider: "claude_code".into(),
            model: None,
            branch: branch.clone(),
            worktree_path: worktree.display().to_string(),
            created_at: 1,
            attempt: 1,
            base_commit: Some(base.clone()),
        };
        let (ack, answer) = oneshot::channel();
        store
            .sender()
            .send(WriteMsg::Apply(ChangeSet {
                orchestration_id: orchestration,
                entries: vec![NewEntry {
                    worker_id: worker,
                    body: EntryBody::Orchestrator {
                        record: OrchestratorRecord::StageChanged {
                            phase: "planning".into(),
                        },
                    },
                }],
                changes: vec![
                    RowChange::InsertOrchestration(insert),
                    RowChange::InsertWorker(leader),
                ],
                ack: Some(ack),
            }))
            .await
            .expect("writer is running");
        answer.await.expect("answer").expect("leader created");

        Self {
            hook_url: allow_all_hook_server(),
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

    fn mcp_path(&self) -> PathBuf {
        self.data.path().join("run").join("leader-1.mcp.json")
    }

    fn mcp(&self) -> McpAttachment {
        McpAttachment {
            server_name: "briareu".into(),
            url: "http://127.0.0.1:9/mcp".into(),
            bearer_token: "secret-token".into(),
            config_path: self.mcp_path(),
        }
    }

    /// The request of a leader run: the scenario rides in the brief like Briareu's prompts
    /// carry it.
    fn leader_request(&self, scenario: &Value) -> LaunchRequest {
        let brief = format!("Goal: do the thing.\n\n```fake-agent-scenario\n{scenario}\n```\n");
        let mut request = LaunchRequest::new(brief, &self.worktree);
        request.role = AgentRole::Leader;
        request.multi_turn = true;
        request.mcp = Some(self.mcp());
        request
    }

    /// Starts the leader's runner with the fake agent; returns the conductor's side.
    fn start_leader(&self, scenario: &Value, prior: Option<SessionTotals>) -> LeaderRun {
        self.start_leader_with(self.leader_request(scenario), prior)
    }

    fn start_leader_with(&self, request: LaunchRequest, prior: Option<SessionTotals>) -> LeaderRun {
        let (input, rx) = mpsc::channel(16);
        let (signals_tx, signals) = mpsc::unbounded_channel();
        let mut context = self.context_with(&fake_agent().to_string_lossy(), request, fast());
        context.leader = Some(LeaderLink {
            input: rx,
            signals: signals_tx,
            prior,
        });
        let stop = StopSignal::new();
        let handle = tokio::spawn(run_worker(context, stop.clone()));
        LeaderRun {
            input: Some(input),
            signals,
            seen: Vec::new(),
            stop,
            handle,
        }
    }

    /// Moves a stopped leader row back to `starting`, as the conductor does to relaunch it.
    async fn restart_row(&self) {
        let (ack, answer) = oneshot::channel();
        self.store
            .sender()
            .send(WriteMsg::Transition {
                worker_id: self.worker,
                to: WorkerState::Starting,
                reason: None,
                message: None,
                patch: WorkerPatch::default(),
                ack: Some(ack),
            })
            .await
            .expect("writer is running");
        answer.await.expect("answer").expect("restart allowed");
    }
}

/// The conductor's side of a running leader.
struct LeaderRun {
    input: Option<mpsc::Sender<String>>,
    signals: mpsc::UnboundedReceiver<LeaderSignal>,
    /// Every signal received so far, in order.
    seen: Vec<LeaderSignal>,
    stop: StopSignal,
    handle: tokio::task::JoinHandle<WorkerOutcome>,
}

impl LeaderRun {
    /// Reads signals until `wanted` arrives.
    async fn wait_for(&mut self, wanted: LeaderSignal) {
        let wait = async {
            loop {
                let signal = self.signals.recv().await.unwrap_or_else(|| {
                    panic!("the signals ended before {wanted:?}: {:?}", self.seen)
                });
                self.seen.push(signal);
                if signal == wanted {
                    return;
                }
            }
        };
        tokio::time::timeout(WAIT, wait)
            .await
            .unwrap_or_else(|_| panic!("no {wanted:?} signal"));
    }

    async fn send(&self, text: &str) {
        self.input
            .as_ref()
            .expect("the input is open")
            .send(text.to_owned())
            .await
            .expect("the runner reads the input");
    }

    /// Drops the sender: stdin closes.
    fn close_input(&mut self) {
        self.input = None;
    }

    async fn finish(self) -> WorkerOutcome {
        let outcome = finish(self.handle).await;
        drop(self.input);
        outcome
    }
}

const TURN_ENDED: LeaderSignal = LeaderSignal::TurnEnded { is_error: false };

/// Two turns: the second begins when a message with "ping" arrives. Costs add up (0.04).
fn two_turns() -> Value {
    json!({
        "echo_input": true,
        "steps": [
            { "say": { "text": "hello" } },
            { "end_turn": { "cost_usd": 0.01 } },
            { "wait": { "contains": "ping" } },
            { "say": { "text": "pong" } },
            { "end_turn": { "cost_usd": 0.03 } },
        ],
    })
}

fn near(got: Option<f64>, want: f64) {
    let got = got.expect("a cost");
    assert!((got - want).abs() < 1e-9, "{got} is not {want}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_leader_keeps_stdin_open_forwards_lines_and_follows_its_turns() {
    let fx = Fixture::new_leader().await;
    let mut leader = fx.start_leader(&two_turns(), None);

    leader.wait_for(TURN_ENDED).await;
    // Between turns: the first result made the row idle.
    assert_eq!(fx.row().state, WorkerState::Idle);
    leader.send("ping").await;
    leader.wait_for(LeaderSignal::InputWritten).await;
    leader.wait_for(TURN_ENDED).await;
    leader.close_input();
    let seen = leader.seen.clone();
    let outcome = leader.finish().await;

    assert_eq!(
        outcome,
        WorkerOutcome {
            state: WorkerState::Succeeded,
            reason: None,
            message: None
        }
    );
    assert_eq!(
        seen,
        [
            LeaderSignal::Running,
            TURN_ENDED,
            LeaderSignal::InputWritten,
            TURN_ENDED
        ]
    );
    // The leader row begins at `starting` (the conductor's insert, one entry): the runner adds
    // no `queued -> starting` of its own.
    assert_eq!(
        fx.states(),
        [
            WorkerState::Starting,
            WorkerState::Running,
            WorkerState::Idle,
            WorkerState::Running,
            WorkerState::Idle,
            WorkerState::Succeeded
        ]
    );
    let echoed = fx.stderr_lines();
    assert!(
        echoed
            .iter()
            .any(|line| line.starts_with("fake-agent-input ") && line.contains("\"ping\"")),
        "{echoed:?}"
    );
    let row = fx.row();
    assert_eq!(row.state, WorkerState::Succeeded);
    assert_eq!(row.exit_code, Some(0));
    // Session totals of the last result: cost cumulative, tokens from `modelUsage`.
    near(row.cost_usd, 0.04);
    assert!(row.cost_final && row.usage_final);
    assert_eq!(
        row.usage,
        crate::event::TokenUsage {
            input: 20,
            output: 40,
            cache_read: 200,
            cache_write: 10
        }
    );
    // A leader has no changes of its own to list.
    assert_eq!(row.changed_files, None);
    assert!(
        !fx.records()
            .iter()
            .any(|r| matches!(r, RunnerRecord::ChangedFiles { .. }))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_line_written_mid_turn_is_folded_into_the_turn() {
    let fx = Fixture::new_leader().await;
    let scenario = json!({
        "steps": [
            { "say": { "text": "working" } },
            { "wait": { "contains": "ping" } },
            { "end_turn": { "cost_usd": 0.01 } },
        ],
    });
    let mut leader = fx.start_leader(&scenario, None);

    leader.wait_for(LeaderSignal::Running).await;
    leader.send("ping").await;
    leader.wait_for(TURN_ENDED).await;
    leader.close_input();
    let outcome = leader.finish().await;

    assert_eq!(outcome.state, WorkerState::Succeeded);
    // One turn, one `idle`: the write changed nothing because the row was already running.
    assert_eq!(
        fx.states(),
        [
            WorkerState::Starting,
            WorkerState::Running,
            WorkerState::Idle,
            WorkerState::Succeeded
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_exit_without_closing_stdin_is_session_ended() {
    let fx = Fixture::new_leader().await;
    let scenario = json!({
        "steps": [
            { "say": { "text": "hello" } },
            { "end_turn": { "cost_usd": 0.01 } },
            { "exit": { "code": 0 } },
        ],
    });
    let leader = fx.start_leader(&scenario, None);

    // The sender stays open until the run is over.
    let outcome = tokio::time::timeout(WAIT, leader.handle)
        .await
        .expect("the run ends")
        .expect("no panic");
    drop(leader.input);

    assert_eq!(outcome.state, WorkerState::Failed);
    assert_eq!(outcome.reason, failure(WorkerFailureReason::SessionEnded));
    let row = fx.row();
    assert_eq!(
        row.failure.map(|failure| failure.reason),
        Some(WorkerFailureReason::SessionEnded)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_nonzero_exit_of_the_leader_keeps_the_phase_1_reason() {
    let fx = Fixture::new_leader().await;
    let scenario = json!({ "steps": [{ "say": { "text": "bye" } }, { "exit": { "code": 3 } }] });
    let leader = fx.start_leader(&scenario, None);

    let outcome = tokio::time::timeout(WAIT, leader.handle)
        .await
        .expect("the run ends")
        .expect("no panic");
    drop(leader.input);

    assert_eq!(outcome.state, WorkerState::Failed);
    assert_eq!(outcome.reason, failure(WorkerFailureReason::ExitNonzero));
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn an_error_result_stops_the_leader_as_result_error() {
    let fx = Fixture::new_leader().await;
    let scenario = json!({
        "steps": [
            { "say": { "text": "the API said no" } },
            { "end_turn": { "cost_usd": 0.01, "is_error": true } },
            "hang",
        ],
    });
    let mut leader = fx.start_leader(&scenario, None);

    leader
        .wait_for(LeaderSignal::TurnEnded { is_error: true })
        .await;
    // No stop from outside: the runner stops the process by itself.
    let outcome = leader.finish().await;

    assert_eq!(outcome.state, WorkerState::Failed);
    assert_eq!(outcome.reason, failure(WorkerFailureReason::ResultError));
    assert_eq!(outcome.message.as_deref(), Some("the API said no"));
    // No `idle` on the way: the failed turn goes straight to `failed`.
    assert_eq!(
        fx.states(),
        [
            WorkerState::Starting,
            WorkerState::Running,
            WorkerState::Failed
        ]
    );
    // Nobody asked for a cancel, so none is recorded.
    assert!(!fx.records().contains(&RunnerRecord::CancelRequested));
    let row = fx.row();
    assert_eq!(row.state, WorkerState::Failed);
    assert_eq!(row.cancel_requested_at, None);
    assert_eq!(
        row.failure.map(|failure| failure.message),
        Some(Some("the API said no".to_owned()))
    );
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_suspend_ends_an_idle_leader_dormant() {
    let fx = Fixture::new_leader().await;
    let scenario = json!({
        "steps": [
            { "say": { "text": "hello" } },
            { "end_turn": { "cost_usd": 0.01 } },
            { "wait": { "contains": "never" } },
        ],
    });
    let mut leader = fx.start_leader(&scenario, None);

    leader.wait_for(TURN_ENDED).await;
    assert!(leader.stop.stop(StopReason::Suspend));
    let outcome = leader.finish().await;

    assert_eq!(outcome.state, WorkerState::Dormant);
    assert_eq!(outcome.reason, None);
    assert_eq!(fx.row().state, WorkerState::Dormant);
    assert_eq!(
        fx.states(),
        [
            WorkerState::Starting,
            WorkerState::Running,
            WorkerState::Idle,
            WorkerState::Dormant
        ]
    );
    assert!(fx.records().contains(&RunnerRecord::CancelRequested));
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_suspend_ends_a_leader_in_the_middle_of_a_turn_interrupted() {
    let fx = Fixture::new_leader().await;
    let scenario = json!({ "steps": [{ "say": { "text": "working" } }, "hang"] });
    let mut rx = fx.store.subscribe();
    let mut leader = fx.start_leader(&scenario, None);

    leader.wait_for(LeaderSignal::Running).await;
    wait_for_entry(&mut rx, is_agent_event).await;
    assert!(leader.stop.stop(StopReason::Suspend));
    let outcome = leader.finish().await;

    assert_eq!(outcome.state, WorkerState::Interrupted);
    assert_eq!(
        outcome.reason,
        Some(StateReason::Interrupt(InterruptReason::AppClosed))
    );
    assert_eq!(fx.row().state, WorkerState::Interrupted);
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_shutdown_interrupts_even_an_idle_leader() {
    let fx = Fixture::new_leader().await;
    let scenario = json!({
        "steps": [
            { "say": { "text": "hello" } },
            { "end_turn": { "cost_usd": 0.01 } },
            { "wait": { "contains": "never" } },
        ],
    });
    let mut leader = fx.start_leader(&scenario, None);

    leader.wait_for(TURN_ENDED).await;
    leader.stop.stop(StopReason::Shutdown);
    let outcome = leader.finish().await;

    assert_eq!(outcome.state, WorkerState::Interrupted);
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_cancelled_leader_is_cancelled_and_a_missing_repository_fails_it() {
    let fx = Fixture::new_leader().await;
    let scenario = json!({ "steps": [{ "say": { "text": "working" } }, "hang"] });
    let mut leader = fx.start_leader(&scenario, None);
    leader.wait_for(LeaderSignal::Running).await;

    leader.stop.stop(StopReason::Cancel);
    let outcome = leader.finish().await;

    assert_eq!(outcome.state, WorkerState::Cancelled);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_leader_run_without_its_input_channel_fails_before_spawning() {
    let fx = Fixture::new_leader().await;
    let context = fx.context_with(
        &fake_agent().to_string_lossy(),
        fx.leader_request(&json!({})),
        fast(),
    );

    let outcome = finish(tokio::spawn(run_worker(context, StopSignal::new()))).await;

    assert_eq!(outcome.state, WorkerState::Failed);
    assert_eq!(outcome.reason, failure(WorkerFailureReason::SpawnFailed));
    assert!(
        fx.records()
            .iter()
            .all(|r| !matches!(r, RunnerRecord::Spawned { .. }))
    );
    assert_eq!(fx.row().state, WorkerState::Failed);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_started_signal_fires_at_once_for_a_leader() {
    let fx = Fixture::new_leader().await;
    let (started, started_rx) = oneshot::channel();
    let scenario = json!({ "steps": [{ "say": { "text": "hi" } }, "hang"] });
    let (input, rx) = mpsc::channel(1);
    let (signals, _signals_rx) = mpsc::unbounded_channel();
    let mut context = fx.context_with(
        &fake_agent().to_string_lossy(),
        fx.leader_request(&scenario),
        fast(),
    );
    context.leader = Some(LeaderLink {
        input: rx,
        signals,
        prior: None,
    });
    context.started = Some(started);
    let stop = StopSignal::new();
    let handle = tokio::spawn(run_worker(context, stop.clone()));

    tokio::time::timeout(WAIT, started_rx)
        .await
        .expect("fires")
        .expect("sent");
    stop.stop(StopReason::Cancel);
    finish(handle).await;
    drop(input);
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_resumed_leader_shows_the_providers_totals_and_never_adds_runs_up() {
    let fx = Fixture::new_leader().await;
    let state = tempfile::tempdir().expect("state dir");
    let first = json!({
        "session_id": "sess-1",
        "state_dir": state.path(),
        "steps": [
            { "say": { "text": "one" } },
            { "end_turn": { "cost_usd": 0.20 } },
            { "wait": { "contains": "never" } },
        ],
        "resume_steps": [
            { "say": { "text": "two" } },
            { "end_turn": { "cost_usd": 0.10 } },
            { "wait": { "contains": "never" } },
        ],
    });
    let mut run = fx.start_leader(&first, None);
    run.wait_for(TURN_ENDED).await;
    run.stop.stop(StopReason::Suspend);
    assert_eq!(run.finish().await.state, WorkerState::Dormant);
    near(fx.row().cost_usd, 0.20);

    // Relaunch with --resume: the provider's total (0.30) already includes the first run.
    fx.restart_row().await;
    let mut request = fx.leader_request(&json!({ "state_dir": state.path() }));
    request.resume_session_id = Some("sess-1".into());
    let row = fx.row();
    let prior = SessionTotals {
        usage: row.usage,
        cost_usd: row.cost_usd,
    };
    let mut run = fx.start_leader_with(request, Some(prior));
    run.wait_for(TURN_ENDED).await;
    run.stop.stop(StopReason::Suspend);
    assert_eq!(run.finish().await.state, WorkerState::Dormant);

    let row = fx.row();
    near(row.cost_usd, 0.30);
    assert!(row.cost_final);
    assert_eq!(row.usage.input, 20, "two turns of the session, not four");
}

// ---- MCP configuration files -----------------------------------------------------------------

#[cfg(unix)]
fn mode_of(path: &std::path::Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .expect("metadata")
        .permissions()
        .mode()
        & 0o777
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn the_mcp_config_is_private_present_while_the_leader_runs_and_gone_afterwards() {
    use std::os::unix::fs::PermissionsExt;
    let fx = Fixture::new_leader().await;
    let path = fx.mcp_path();
    let dir = path.parent().expect("a directory").to_owned();
    // A directory and a file from an earlier life, both too open and out of date.
    std::fs::create_dir_all(&dir).expect("dir");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    std::fs::write(&path, "stale").expect("stale file");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("chmod");
    let scenario = json!({ "steps": [{ "say": { "text": "working" } }, "hang"] });
    let mut rx = fx.store.subscribe();
    let mut leader = fx.start_leader(&scenario, None);

    leader.wait_for(LeaderSignal::Running).await;
    // The fake agent opened the file at start-up (it exits otherwise), so it was complete
    // before the spawn.
    wait_for_entry(&mut rx, is_agent_event).await;
    let wanted = ClaudeCodeAdapter::new()
        .mcp_config_file(&fx.mcp())
        .expect("a config");
    assert_eq!(std::fs::read_to_string(&path).expect("file"), wanted);
    assert_eq!(mode_of(&path), 0o600);
    assert_eq!(mode_of(&dir), 0o700);
    let spawned = fx
        .records()
        .into_iter()
        .find_map(|record| match record {
            RunnerRecord::Spawned { args, .. } => Some(args),
            _ => None,
        })
        .expect("spawned");
    assert!(
        spawned.contains(&format!("--mcp-config={}", path.display())),
        "{spawned:?}"
    );

    leader.stop.stop(StopReason::Cancel);
    leader.finish().await;

    assert!(!path.exists(), "the file is deleted when the run ends");
    assert!(dir.is_dir());
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn the_mcp_config_is_gone_after_a_failed_spawn() {
    let fx = Fixture::new_leader().await;
    let (_input, rx) = mpsc::channel(1);
    let (signals, _signals_rx) = mpsc::unbounded_channel();
    let mut context = fx.context_with(
        "/nonexistent/briareu-agent",
        fx.leader_request(&json!({})),
        fast(),
    );
    context.leader = Some(LeaderLink {
        input: rx,
        signals,
        prior: None,
    });

    let outcome = finish(tokio::spawn(run_worker(context, StopSignal::new()))).await;

    assert_eq!(outcome.reason, failure(WorkerFailureReason::CliNotFound));
    assert!(!fx.mcp_path().exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_mcp_config_that_cannot_be_written_fails_the_run_before_spawning() {
    let fx = Fixture::new_leader().await;
    // The "directory" is a file.
    let blocker = fx.data.path().join("run");
    std::fs::write(&blocker, "not a directory").expect("file");
    let scenario = json!({ "steps": ["hang"] });
    let leader = fx.start_leader(&scenario, None);

    let outcome = tokio::time::timeout(WAIT, leader.handle)
        .await
        .expect("the run ends")
        .expect("no panic");
    drop(leader.input);

    assert_eq!(outcome.reason, failure(WorkerFailureReason::SpawnFailed));
    assert!(
        outcome
            .message
            .as_deref()
            .is_some_and(|message| message.contains("MCP configuration")),
        "{outcome:?}"
    );
    assert!(
        fx.records()
            .iter()
            .all(|r| !matches!(r, RunnerRecord::Spawned { .. }))
    );
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_worker_with_an_mcp_attachment_gets_the_same_private_file() {
    let fx = Fixture::new().await;
    let path = fx.data.path().join("run").join("worker-1.mcp.json");
    let mcp = McpAttachment {
        config_path: path.clone(),
        ..Fixture::new_leader().await.mcp()
    };
    let mut request = LaunchRequest::new(json!({}).to_string(), &fx.worktree);
    request.mcp = Some(mcp);
    let mut scenario = fixture_scenario("bash_tool.jsonl");
    scenario["hang"] = json!(true);
    request.brief = scenario.to_string();
    let mut rx = fx.store.subscribe();
    let stop = StopSignal::new();
    let context = fx.context_with(&fake_agent().to_string_lossy(), request, fast());
    let handle = tokio::spawn(run_worker(context, stop.clone()));

    wait_for_entry(&mut rx, is_agent_event).await;
    assert_eq!(mode_of(&path), 0o600);
    assert_eq!(mode_of(path.parent().expect("dir")), 0o700);
    stop.stop(StopReason::Cancel);
    let outcome = finish(handle).await;

    assert_eq!(outcome.state, WorkerState::Cancelled);
    assert!(!path.exists());
}

#[tokio::test]
async fn the_startup_sweep_deletes_leftover_mcp_configs_and_nothing_else() {
    let dir = tempfile::tempdir().expect("dir");
    std::fs::write(dir.path().join("a-1.mcp.json"), "{}").expect("file");
    std::fs::write(dir.path().join("b-2.mcp.json"), "{}").expect("file");
    std::fs::write(dir.path().join("notes.txt"), "keep").expect("file");

    let removed = sweep_mcp_configs(dir.path()).await.expect("sweeps");

    assert_eq!(removed, 2);
    let left: Vec<String> = std::fs::read_dir(dir.path())
        .expect("dir")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert_eq!(left, ["notes.txt"]);
    // A directory that does not exist yet is fine.
    assert_eq!(
        sweep_mcp_configs(&dir.path().join("missing"))
            .await
            .expect("ok"),
        0
    );
}

// ---- rule 17: leftovers of a worker in a leader orchestration --------------------------------

impl Fixture {
    fn leftover_context(&self, scenario: &Value) -> WorkerContext {
        let mut context = self.fake_context(scenario, fast());
        context.leftover_commit = true;
        context
    }

    async fn run_leftover(&self, scenario: &Value) -> WorkerOutcome {
        let context = self.leftover_context(scenario);
        finish(tokio::spawn(run_worker(context, StopSignal::new()))).await
    }

    fn head(&self) -> String {
        git_head(&self.worktree)
    }
}

fn git_head(dir: &std::path::Path) -> String {
    let output = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(dir)
        .output()
        .expect("git");
    String::from_utf8(output.stdout)
        .expect("utf8")
        .trim()
        .to_owned()
}

fn files_scenario() -> Value {
    let mut scenario = fixture_scenario("bash_tool.jsonl");
    scenario["write_files"] = json!([
        { "path": "out.txt", "content": "x" },
        { "path": "README.md", "content": "changed\n" }
    ]);
    scenario
}

#[tokio::test(flavor = "multi_thread")]
async fn leftover_files_are_committed_before_the_changed_files_are_computed() {
    let fx = Fixture::new().await;

    let outcome = fx.run_leftover(&files_scenario()).await;

    assert_eq!(outcome.state, WorkerState::Succeeded);
    let commit = fx.head();
    assert_ne!(commit, fx.base);
    let row = fx.row();
    assert_eq!(row.leftover_commit.as_deref(), Some(commit.as_str()));
    assert_eq!(
        row.changed_files,
        Some(vec![
            ChangedFile {
                path: "README.md".into(),
                status: ChangedFileStatus::Modified,
                old_path: None,
            },
            ChangedFile {
                path: "out.txt".into(),
                status: ChangedFileStatus::Added,
                old_path: None,
            },
        ])
    );
    // The worktree is clean and the commit is the only one ahead of the base.
    let status = Command::new("git")
        .args(["status", "--porcelain"])
        .current_dir(&fx.worktree)
        .output()
        .expect("git");
    assert!(status.stdout.is_empty());
    let kinds: Vec<String> = fx
        .entries()
        .iter()
        .map(|entry| format!("{}/{}", entry.body.source(), entry.body.kind()))
        .collect();
    assert!(
        log_index(&kinds, "runner/exited") < log_index(&kinds, "orchestrator/leftover_committed")
    );
    assert!(
        log_index(&kinds, "orchestrator/leftover_committed")
            < log_index(&kinds, "runner/changed_files")
    );
    assert!(fx.entries().iter().any(|entry| matches!(
        &entry.body,
        EntryBody::Orchestrator { record: OrchestratorRecord::LeftoverCommitted { commit: c } } if *c == commit
    )));
    assert_eq!(fx.states().last(), Some(&WorkerState::Succeeded));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_manual_worker_that_left_files_records_its_head_and_the_uncommitted_flag() {
    let fx = Fixture::new().await;

    let outcome = fx.run(files_scenario()).await;

    assert_eq!(outcome.state, WorkerState::Succeeded);
    let row = fx.row();
    assert_eq!(row.result_commit.as_deref(), Some(fx.head().as_str()));
    assert_eq!(row.result_commit.as_deref(), Some(fx.base.as_str()));
    assert!(row.result_uncommitted);
    assert!(fx.records().iter().any(|record| matches!(
        record,
        RunnerRecord::ChangedFiles { result_commit: Some(commit), uncommitted: true, .. }
            if *commit == fx.base
    )));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_leader_worker_with_leftovers_records_the_leftover_commit_and_no_uncommitted() {
    let fx = Fixture::new().await;

    let outcome = fx.run_leftover(&files_scenario()).await;

    assert_eq!(outcome.state, WorkerState::Succeeded);
    let commit = fx.head();
    let row = fx.row();
    assert_eq!(row.leftover_commit.as_deref(), Some(commit.as_str()));
    assert_eq!(row.result_commit.as_deref(), Some(commit.as_str()));
    assert!(!row.result_uncommitted);
    assert!(fx.records().iter().any(|record| matches!(
        record,
        RunnerRecord::ChangedFiles { result_commit: Some(c), uncommitted: false, .. }
            if *c == commit
    )));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worker_that_committed_everything_records_its_commit_and_no_uncommitted() {
    let fx = Fixture::new().await;
    let mut scenario = files_scenario();
    scenario["commit"] = json!(true);

    let outcome = fx.run_leftover(&scenario).await;

    assert_eq!(outcome.state, WorkerState::Succeeded);
    let row = fx.row();
    assert_ne!(fx.head(), fx.base);
    assert_eq!(row.result_commit.as_deref(), Some(fx.head().as_str()));
    assert!(!row.result_uncommitted);
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_committed_without_the_flag_or_when_the_worktree_is_clean() {
    // Phase 1 behavior: the flag is off, the files stay where they are.
    let manual = Fixture::new().await;
    manual.run(files_scenario()).await;
    assert_eq!(manual.head(), manual.base);
    assert_eq!(manual.row().leftover_commit, None);

    // Everything was already committed by the agent.
    let clean = Fixture::new().await;
    let mut scenario = files_scenario();
    scenario["commit"] = json!(true);
    let outcome = clean.run_leftover(&scenario).await;
    assert_eq!(outcome.state, WorkerState::Succeeded);
    assert_eq!(clean.row().leftover_commit, None);
    assert!(
        !clean
            .entries()
            .iter()
            .any(|entry| matches!(&entry.body, EntryBody::Orchestrator { .. }))
    );
    assert_eq!(clean.row().changed_files.map(|files| files.len()), Some(2));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worker_that_did_not_succeed_keeps_its_leftovers_uncommitted() {
    let fx = Fixture::new().await;
    let mut scenario = files_scenario();
    scenario["exit_code"] = json!(1);

    let outcome = fx.run_leftover(&scenario).await;

    assert_eq!(outcome.state, WorkerState::Failed);
    assert_eq!(fx.head(), fx.base);
    assert_eq!(fx.row().leftover_commit, None);
    assert_eq!(fx.row().changed_files.map(|files| files.len()), Some(2));
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_refused_leftover_commit_fails_the_worker_with_gits_message() {
    use std::os::unix::fs::PermissionsExt;
    let fx = Fixture::new().await;
    // A git that refuses to commit and otherwise is the real one.
    let bin = tempfile::tempdir().expect("bin dir");
    let wrapper = bin.path().join("git-refusing-commits");
    std::fs::write(
        &wrapper,
        "#!/bin/sh\nfor arg in \"$@\"; do\n  if [ \"$arg\" = commit ]; then\n    echo 'fatal: simulated commit failure' >&2\n    exit 1\n  fi\ndone\nexec git \"$@\"\n",
    )
    .expect("script");
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    let mut context = fx.leftover_context(&files_scenario());
    context.git = Git::new(&wrapper);

    let outcome = finish(tokio::spawn(run_worker(context, StopSignal::new()))).await;

    assert_eq!(outcome.state, WorkerState::Failed);
    assert_eq!(outcome.reason, failure(WorkerFailureReason::CommitFailed));
    assert!(
        outcome
            .message
            .as_deref()
            .is_some_and(|message| message.contains("simulated commit failure")),
        "{outcome:?}"
    );
    let row = fx.row();
    assert_eq!(row.state, WorkerState::Failed);
    assert_eq!(row.leftover_commit, None);
    assert_eq!(
        row.failure.map(|failure| failure.reason),
        Some(WorkerFailureReason::CommitFailed)
    );
    // The files are still listed, so the user can see what was lost.
    assert_eq!(row.changed_files.map(|files| files.len()), Some(2));
}

#[tokio::test(flavor = "multi_thread")]
async fn changed_files_are_computed_against_the_workers_own_base_commit() {
    let fx = Fixture::new().await;
    // The orchestration tip moved on after the orchestration's base commit.
    std::fs::write(fx.repo.path().join("earlier.txt"), "from another subtask\n").expect("file");
    fx.user_git(&["add", "earlier.txt"]);
    fx.user_git(&[
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@localhost",
        "commit",
        "--quiet",
        "--no-verify",
        "-m",
        "tip",
    ]);
    let tip = fx.user_git(&["rev-parse", "HEAD"]).trim().to_owned();
    assert_ne!(tip, fx.base);
    let mut scenario = fixture_scenario("bash_tool.jsonl");
    scenario["write_files"] = json!([{ "path": "mine.txt", "content": "x" }]);
    let mut context = fx.leftover_context(&scenario);
    context.base_commit.clone_from(&tip);

    let outcome = finish(tokio::spawn(run_worker(context, StopSignal::new()))).await;

    assert_eq!(outcome.state, WorkerState::Succeeded);
    // The worktree starts at the worker's base, and only the worker's own file is listed.
    assert_eq!(
        fx.row().changed_files,
        Some(vec![ChangedFile {
            path: "mine.txt".into(),
            status: ChangedFileStatus::Added,
            old_path: None,
        }])
    );
    assert!(fx.worktree.join("earlier.txt").exists());
    assert_eq!(
        fx.user_git(&["rev-list", "--count", &format!("{tip}..{}", fx.branch)])
            .trim(),
        "1"
    );
}

// ---- guard settings, TMPDIR, sandbox, version floor (spec 7.3, 8) ----------------------------

/// A worker request for `scenario` with the fixture's guard, bypass permissions and a sandbox.
fn sandboxed_request(fx: &Fixture, scenario: &Value) -> LaunchRequest {
    let mut request = LaunchRequest::new(scenario.to_string(), &fx.worktree);
    request.guard = Some(fx.guard());
    request.permission_mode = crate::adapter::PermissionMode::BypassPermissions;
    request.sandbox = Some(SandboxSpec::default());
    request
}

fn end_turn() -> Value {
    json!({ "end_turn": {} })
}

fn bash_step(command: &str) -> Value {
    json!({ "bash": { "command": command, "skip_hooks": true } })
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worker_without_a_guard_cannot_launch() {
    let fx = Fixture::new().await;
    let request = LaunchRequest::new(
        fixture_scenario("bash_tool.jsonl").to_string(),
        &fx.worktree,
    );
    let mut context = fx.context_with(&fake_agent().to_string_lossy(), request, fast());
    context.request.guard = None;

    let outcome = tokio::time::timeout(WAIT, run_worker(context, StopSignal::new()))
        .await
        .expect("the run ends");

    assert_eq!(outcome.reason, failure(WorkerFailureReason::SpawnFailed));
    assert!(
        outcome
            .message
            .as_deref()
            .is_some_and(|m| m.contains("guard")),
        "{outcome:?}"
    );
    assert!(!fx.worktree.exists(), "nothing was created");
    assert!(!fx.tmpdir().exists());
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn the_settings_file_is_private_while_the_worker_runs_and_gone_after() {
    let fx = Fixture::new().await;
    let guard = fx.guard();
    let mut scenario = fixture_scenario("bash_tool.jsonl");
    scenario["hang"] = json!(true);
    let request = LaunchRequest::new(scenario.to_string(), &fx.worktree);
    let mut rx = fx.store.subscribe();
    let stop = StopSignal::new();
    let context = fx.context_with(&fake_agent().to_string_lossy(), request, fast());
    let handle = tokio::spawn(run_worker(context, stop.clone()));

    wait_for_entry(&mut rx, is_agent_event).await;
    assert_eq!(mode_of(&guard.settings_path), 0o600);
    assert_eq!(mode_of(guard.settings_path.parent().expect("dir")), 0o700);
    let settings: Value =
        serde_json::from_str(&std::fs::read_to_string(&guard.settings_path).expect("settings"))
            .expect("JSON");
    assert_eq!(settings["disableAllHooks"], false);
    assert_eq!(
        settings["hooks"]["PreToolUse"][0]["hooks"][0]["url"],
        format!("{}/pre-tool-use", guard.hook_url)
    );
    assert!(
        settings.get("sandbox").is_none(),
        "acceptEdits is not sandboxed"
    );
    // The spawned arguments name the file.
    let spawned = fx.records().into_iter().find_map(|record| match record {
        RunnerRecord::Spawned { args, .. } => Some(args),
        _ => None,
    });
    assert!(
        spawned
            .expect("a spawned record")
            .contains(&format!("--settings={}", guard.settings_path.display()))
    );
    stop.stop(StopReason::Cancel);
    let outcome = finish(handle).await;

    assert_eq!(outcome.state, WorkerState::Cancelled);
    assert!(!guard.settings_path.exists());
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn the_worker_gets_a_private_tmpdir_that_is_removed_after_it_ends() {
    let fx = Fixture::new().await;
    let tmpdir = fx.tmpdir();
    let scenario = json!({
        "steps": [bash_step("echo \"$TMPDIR|$TMP|$TEMP\" && touch \"$TMPDIR/scratch.log\" && ls -d \"$TMPDIR\""), end_turn()],
    });

    let outcome = fx.run(scenario).await;

    assert_eq!(outcome.state, WorkerState::Succeeded);
    let shown = tmpdir.display().to_string();
    let output = fx
        .agent_events()
        .into_iter()
        .find_map(|event| match event {
            AgentEvent::ToolResult { output, .. } => Some(output),
            _ => None,
        })
        .expect("a tool result");
    assert!(
        output.starts_with(&format!("{shown}|{shown}|{shown}\n")),
        "{output}"
    );
    assert!(!tmpdir.exists(), "removed at the final state");
    assert!(
        tmpdir.parent().expect("orchestration folder").is_dir(),
        "the orchestration folder stays for its siblings"
    );
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn the_tmpdir_has_its_owner_file_and_mode_while_the_worker_runs() {
    let fx = Fixture::new().await;
    let tmpdir = fx.tmpdir();
    let mut scenario = fixture_scenario("bash_tool.jsonl");
    scenario["hang"] = json!(true);
    let mut rx = fx.store.subscribe();
    let stop = StopSignal::new();
    let context = fx.fake_context(&scenario, fast());
    let handle = tokio::spawn(run_worker(context, stop.clone()));

    wait_for_entry(&mut rx, is_agent_event).await;
    let orchestration_dir = tmpdir.parent().expect("orchestration folder");
    assert_eq!(mode_of(&tmpdir), 0o700);
    assert_eq!(mode_of(orchestration_dir), 0o700);
    assert_eq!(
        std::fs::read_to_string(orchestration_dir.join(".owner")).expect("owner"),
        fx.data.path().display().to_string()
    );
    stop.stop(StopReason::Cancel);
    assert_eq!(finish(handle).await.state, WorkerState::Cancelled);
    assert!(!tmpdir.exists(), "removed after a cancel too");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_tmpdir_is_removed_after_a_failure_too() {
    let fx = Fixture::new().await;
    let tmpdir = fx.tmpdir();

    let outcome = fx
        .run(json!({ "fixture": claude_fixture("bash_tool.jsonl"), "exit_code": 3 }))
        .await;

    assert_eq!(outcome.state, WorkerState::Failed);
    assert!(!tmpdir.exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_long_root_is_kept_for_a_worker_without_the_sandbox() {
    let fx = Fixture::new().await;
    let long = fx.data.path().join("l".repeat(120));
    let mut context = fx.fake_context(&fixture_scenario("bash_tool.jsonl"), fast());
    context.temp.root = long.clone();

    let outcome = tokio::time::timeout(WAIT, run_worker(context, StopSignal::new()))
        .await
        .expect("the run ends");

    assert_eq!(outcome.state, WorkerState::Succeeded);
    assert!(long.is_dir(), "the long root was used");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sandboxed_worker_with_no_root_that_fits_fails_with_sandbox_unavailable() {
    let fx = Fixture::new().await;
    let long = fx.data.path().join("l".repeat(120));
    let request = sandboxed_request(&fx, &fixture_scenario("bash_tool.jsonl"));
    let mut context = fx.context_with(&fake_agent().to_string_lossy(), request, fast());
    context.temp.root = long.clone();
    context.temp.xdg_runtime_dir = None;

    let outcome = tokio::time::timeout(WAIT, run_worker(context, StopSignal::new()))
        .await
        .expect("the run ends");

    assert_eq!(
        outcome.reason,
        failure(WorkerFailureReason::SandboxUnavailable)
    );
    let message = outcome.message.expect("a message");
    assert!(
        message.contains("too long for Claude Code's sandbox"),
        "{message}"
    );
    assert!(
        message.contains(&format!("limit {} bytes", sandbox::tmpdir_limit())),
        "{message}"
    );
    assert!(
        fx.records()
            .iter()
            .all(|r| !matches!(r, RunnerRecord::Spawned { .. }))
    );
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_sandboxed_worker_with_a_long_home_uses_xdg_runtime_dir() {
    let fx = Fixture::new().await;
    let xdg = tempfile::Builder::new()
        .prefix("x")
        .tempdir_in("/tmp")
        .expect("xdg");
    let request = sandboxed_request(
        &fx,
        &json!({ "steps": [bash_step("echo \"$TMPDIR\""), end_turn()] }),
    );
    let mut context = fx.context_with(&fake_agent().to_string_lossy(), request, fast());
    context.temp.root = fx.data.path().join("l".repeat(120));
    context.temp.xdg_runtime_dir = Some(xdg.path().to_owned());

    let outcome = tokio::time::timeout(WAIT, run_worker(context, StopSignal::new()))
        .await
        .expect("the run ends");

    assert_eq!(outcome.state, WorkerState::Succeeded);
    let output = fx
        .agent_events()
        .into_iter()
        .find_map(|event| match event {
            AgentEvent::ToolResult { output, .. } => Some(output),
            _ => None,
        })
        .expect("a tool result");
    assert!(
        output.starts_with(&xdg.path().join("briareu").display().to_string()),
        "{output}"
    );
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_sandboxed_launch_writes_the_sandbox_with_the_deny_list_of_the_repository() {
    let fx = Fixture::new().await;
    let guard = fx.guard();
    let mut scenario = fixture_scenario("bash_tool.jsonl");
    scenario["hang"] = json!(true);
    let mut request = sandboxed_request(&fx, &scenario);
    request.sandbox = Some(SandboxSpec {
        allow_write: vec![PathBuf::from("/cache/npm")],
        ..SandboxSpec::default()
    });
    let mut rx = fx.store.subscribe();
    let stop = StopSignal::new();
    let context = fx.context_with(&fake_agent().to_string_lossy(), request, fast());
    let handle = tokio::spawn(run_worker(context, stop.clone()));

    wait_for_entry(&mut rx, is_agent_event).await;
    let settings: Value =
        serde_json::from_str(&std::fs::read_to_string(&guard.settings_path).expect("settings"))
            .expect("JSON");
    let deny: Vec<String> = settings["sandbox"]["filesystem"]["denyWrite"]
        .as_array()
        .expect("denyWrite")
        .iter()
        .map(|v| v.as_str().expect("path").to_owned())
        .collect();
    let common = fx.repo.path().join(".git");
    let common = common.display().to_string();
    assert!(deny.contains(&format!("{common}/HEAD")), "{deny:?}");
    assert!(deny.contains(&format!("{common}/packed-refs")), "{deny:?}");
    assert!(
        !deny
            .iter()
            .any(|path| path.contains(&format!("briareu/{}", fx.orchestration.short()))),
        "the worker's own namespace stays writable: {deny:?}"
    );
    assert_eq!(
        settings["sandbox"]["filesystem"]["allowWrite"][0],
        "/cache/npm"
    );
    assert_eq!(settings["sandbox"]["failIfUnavailable"], true);
    stop.stop(StopReason::Cancel);
    finish(handle).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cli_older_than_the_floor_ends_the_worker_as_cli_too_old() {
    let fx = Fixture::new().await;
    let original = std::fs::read_to_string(claude_fixture("bash_tool.jsonl")).expect("fixture");
    assert!(original.contains("\"claude_code_version\":\"2.1.319\""));
    let old = fx.data.path().join("old-cli.jsonl");
    std::fs::write(
        &old,
        original.replace(
            "\"claude_code_version\":\"2.1.319\"",
            "\"claude_code_version\":\"2.1.300\"",
        ),
    )
    .expect("old fixture");
    // The agent would go on to hang: only the runner's own stop ends it.
    let outcome = fx.run(json!({ "fixture": old, "hang": true })).await;

    assert_eq!(outcome.state, WorkerState::Failed);
    assert_eq!(outcome.reason, failure(WorkerFailureReason::CliTooOld));
    let message = outcome.message.expect("a message");
    assert!(
        message.contains("2.1.300") && message.contains("2.1.314"),
        "{message}"
    );
    assert_eq!(fx.row().state, WorkerState::Failed);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_version_at_the_floor_or_above_runs() {
    let fx = Fixture::new().await;

    let outcome = fx.run(fixture_scenario("bash_tool.jsonl")).await;

    assert_eq!(outcome.state, WorkerState::Succeeded);
}

const BRIDGE_FAILURE: &str = "Sandbox is required but failed to initialize: Failed to create bridge sockets after 5 attempts";

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_sandboxed_worker_whose_bash_result_reports_bridge_sockets_ends_at_once() {
    let fx = Fixture::new().await;
    let scenario = json!({
        "steps": [bash_step(&format!("echo '{BRIDGE_FAILURE}' >&2; exit 1")), "hang"],
    });
    let request = sandboxed_request(&fx, &scenario);
    let context = fx.context_with(&fake_agent().to_string_lossy(), request, fast());

    let outcome = tokio::time::timeout(WAIT, run_worker(context, StopSignal::new()))
        .await
        .expect("the run ends although the agent would hang");

    assert_eq!(outcome.state, WorkerState::Failed);
    assert_eq!(
        outcome.reason,
        failure(WorkerFailureReason::SandboxUnavailable)
    );
    let message = outcome.message.expect("a message");
    assert!(message.contains("bridge sockets under"), "{message}");
    assert!(
        message.contains(&fx.tmpdir().display().to_string()),
        "{message}"
    );
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn the_same_text_without_the_sandbox_or_in_a_success_does_not_stop_the_worker() {
    // Not sandboxed: a failing command with that text is just a failed command.
    let fx = Fixture::new().await;
    let outcome = fx
        .run(json!({ "steps": [bash_step(&format!("echo '{BRIDGE_FAILURE}' >&2; exit 1")), end_turn()] }))
        .await;
    assert_eq!(outcome.state, WorkerState::Succeeded, "{outcome:?}");

    // Sandboxed but the command succeeded: the text is only output.
    let fx = Fixture::new().await;
    let request = sandboxed_request(
        &fx,
        &json!({ "steps": [bash_step(&format!("echo '{BRIDGE_FAILURE}'")), end_turn()] }),
    );
    let context = fx.context_with(&fake_agent().to_string_lossy(), request, fast());
    let outcome = tokio::time::timeout(WAIT, run_worker(context, StopSignal::new()))
        .await
        .expect("the run ends");
    assert_eq!(outcome.state, WorkerState::Succeeded, "{outcome:?}");
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_sandbox_that_cannot_start_ends_the_worker_as_sandbox_unavailable() {
    let fx = Fixture::new().await;
    let scenario = json!({
        "stderr": ["Error: sandbox required but unavailable: bubblewrap (bwrap) not found"],
        "exit_code": 1,
    });
    let request = sandboxed_request(&fx, &scenario);
    let context = fx.context_with(&fake_agent().to_string_lossy(), request, fast());

    let outcome = tokio::time::timeout(WAIT, run_worker(context, StopSignal::new()))
        .await
        .expect("the run ends");

    assert_eq!(
        outcome.reason,
        failure(WorkerFailureReason::SandboxUnavailable)
    );
    assert!(
        outcome
            .message
            .as_deref()
            .is_some_and(|m| m.contains("sandbox required but unavailable")),
        "{outcome:?}"
    );

    // Without the sandbox the same output is an ordinary failed exit.
    let fx = Fixture::new().await;
    let outcome = fx.run(scenario).await;
    assert_ne!(
        outcome.reason,
        failure(WorkerFailureReason::SandboxUnavailable)
    );
}

// ---- the repository snapshot and the observation layer (apply feature, task 11) ---------------

impl Fixture {
    fn snapshot_path(&self) -> PathBuf {
        self.data
            .path()
            .join("run")
            .join(format!("{}-1.refs.json", self.worker))
    }

    async fn run_guarded(&self, scenario: Value, extras: RunExtras) -> GuardedOutcome {
        let context = self.fake_context(&scenario, fast());
        tokio::time::timeout(WAIT, run_worker_with(context, StopSignal::new(), extras))
            .await
            .expect("the run ends")
    }

    /// The `GuardBypassed` records in the worker's log, as `(tool_use_id, tool)`.
    fn guard_bypassed_records(&self) -> Vec<(String, String)> {
        self.entries()
            .into_iter()
            .filter_map(|entry| match entry.body {
                EntryBody::Orchestrator {
                    record: OrchestratorRecord::GuardBypassed { tool_use_id, tool },
                } => Some((tool_use_id, tool)),
                _ => None,
            })
            .collect()
    }

    /// Runs a `Bash` step the hook never saw and returns the outcome plus the bypass records.
    async fn run_unseen_bash(&self, command: &str) -> (GuardedOutcome, Vec<(String, String)>) {
        let scenario = json!({ "steps": [
            { "bash": { "command": command, "description": "x", "skip_hooks": true } },
            { "end_turn": {} },
        ]});
        let run = self.run_guarded(scenario, guarded(Seen::Unseen)).await;
        let records = self.guard_bypassed_records();
        (run, records)
    }
}

/// An observer that answers the same for every `Bash` result.
struct Always(Seen);

impl ToolObserver for Always {
    fn bash_result(&self, _call_id: &str) -> Seen {
        self.0
    }
}

/// An observer that keeps every `ConfigLoaded` the runner hands over.
#[derive(Default)]
struct Configs(Mutex<Vec<crate::event::LoadedConfig>>);

impl ToolObserver for Configs {
    fn bash_result(&self, _call_id: &str) -> Seen {
        Seen::Allowed
    }

    fn config_loaded(&self, config: &crate::event::LoadedConfig) {
        self.0.lock().unwrap().push(config.clone());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn each_config_loaded_of_the_stream_is_handed_to_the_observer() {
    let fx = Fixture::new().await;
    let configs = Arc::new(Configs::default());
    let extras = RunExtras {
        observer: Some(Arc::clone(&configs) as Arc<dyn ToolObserver>),
        snapshot_path: None,
    };
    let scenario = json!({ "fixture": claude_fixture("mine_worker_init.jsonl") });

    let run = fx.run_guarded(scenario, extras).await;

    assert!(run.spawned);
    let seen = configs.0.lock().unwrap();
    assert!(!seen.is_empty(), "the init line's lists reach the observer");
    assert!(
        seen.iter().any(|config| !config.agents.is_empty()),
        "{seen:?}"
    );
}

fn plain_bash() -> Value {
    json!({ "steps": [
        { "bash": { "command": "echo hi", "description": "say hi", "skip_hooks": true } },
        { "end_turn": {} },
    ]})
}

fn guarded(observer: Seen) -> RunExtras {
    RunExtras {
        observer: Some(Arc::new(Always(observer))),
        snapshot_path: None,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_snapshot_is_written_before_the_spawn_with_mode_0600_and_left_for_the_check() {
    let fx = Fixture::new().await;
    fx.repo.git(&["branch", "other"]);
    let path = fx.snapshot_path();
    let extras = RunExtras {
        observer: None,
        snapshot_path: Some(path.clone()),
    };

    let run = fx.run_guarded(json!({ "exit_code": 0 }), extras).await;

    assert!(run.spawned);
    assert_eq!(run.snapshot_error, None);
    let snapshot: crate::git::RefSnapshot =
        serde_json::from_slice(&std::fs::read(&path).expect("the snapshot stays")).expect("json");
    assert!(snapshot.refs.contains_key("refs/heads/other"));
    assert!(
        snapshot
            .head
            .as_deref()
            .is_some_and(|head| head.starts_with("refs/heads/"))
    );
    // The worker's own branch exists already (its worktree was created first); the check
    // ignores it as part of the orchestration's namespace.
    assert!(
        snapshot
            .refs
            .contains_key(&format!("refs/heads/{}", fx.branch))
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path)
            .expect("metadata")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
        let dir = std::fs::metadata(path.parent().expect("dir")).expect("metadata");
        assert_eq!(dir.permissions().mode() & 0o777, 0o700);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_snapshot_that_cannot_be_written_is_reported_and_the_worker_still_runs() {
    let fx = Fixture::new().await;
    // The parent of the snapshot is a regular file, so the file cannot be created.
    let blocker = fx.data.path().join("blocker");
    std::fs::write(&blocker, "x").expect("file");
    let extras = RunExtras {
        observer: None,
        snapshot_path: Some(blocker.join("x.refs.json")),
    };

    let run = fx
        .run_guarded(
            json!({ "fixture": claude_fixture("write_edit.jsonl") }),
            extras,
        )
        .await;

    assert!(run.spawned);
    assert!(
        run.snapshot_error
            .is_some_and(|e| e.contains("cannot write"))
    );
    assert_eq!(run.outcome.state, WorkerState::Succeeded);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_that_never_spawned_leaves_no_snapshot() {
    let fx = Fixture::new().await;
    std::fs::create_dir_all(&fx.worktree).expect("the worktree path exists already");
    let extras = RunExtras {
        observer: None,
        snapshot_path: Some(fx.snapshot_path()),
    };

    let run = fx.run_guarded(json!({ "exit_code": 0 }), extras).await;

    assert!(!run.spawned);
    assert_eq!(
        run.outcome.reason,
        failure(WorkerFailureReason::WorktreeExists)
    );
    assert!(!fx.snapshot_path().exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bash_result_the_hook_never_saw_stops_the_worker_with_guard_bypassed() {
    let fx = Fixture::new().await;

    let run = fx.run_guarded(plain_bash(), guarded(Seen::Unseen)).await;

    assert_eq!(
        run.outcome.reason,
        failure(WorkerFailureReason::GuardBypassed)
    );
    assert_eq!(run.outcome.state, WorkerState::Failed);
    assert!(
        run.outcome
            .message
            .as_deref()
            .is_some_and(|m| m.contains("git command guard was not active"))
    );
    let recorded: Vec<_> = fx
        .entries()
        .into_iter()
        .filter_map(|entry| match entry.body {
            EntryBody::Orchestrator {
                record: OrchestratorRecord::GuardBypassed { tool_use_id, tool },
            } => Some((tool_use_id, tool)),
            _ => None,
        })
        .collect();
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].1, "Bash");
    assert!(!recorded[0].0.is_empty());
}

fn assert_guard_bypassed(run: &GuardedOutcome, records: &[(String, String)]) {
    assert_eq!(
        run.outcome.reason,
        failure(WorkerFailureReason::GuardBypassed)
    );
    assert_eq!(run.outcome.state, WorkerState::Failed);
    assert_eq!(records.len(), 1, "{records:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bash_call_claude_code_blocked_before_any_hook_does_not_stop_the_worker() {
    let fx = Fixture::new().await;

    let run = fx
        .run_guarded(
            fixture_scenario("standalone_sleep_blocked.jsonl"),
            guarded(Seen::Unseen),
        )
        .await;

    assert_eq!(
        run.outcome.state,
        WorkerState::Succeeded,
        "{:?}",
        run.outcome
    );
    assert_ne!(
        run.outcome.reason,
        failure(WorkerFailureReason::GuardBypassed),
        "{:?}",
        run.outcome
    );
    assert_eq!(fx.guard_bypassed_records(), Vec::new());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_blocked_marker_in_a_successful_bash_output_still_stops_the_worker() {
    let fx = Fixture::new().await;

    let (run, records) = fx
        .run_unseen_bash("echo '<tool_use_error>Blocked: standalone sleep 30. x</tool_use_error>'")
        .await;

    assert_guard_bypassed(&run, &records);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_bash_whose_output_only_contains_a_blocked_marker_still_stops_the_worker() {
    let fx = Fixture::new().await;

    // The content is `Exit code 1`, a newline, then the marker: it does not start with it.
    let (run, records) = fx
        .run_unseen_bash("echo '<tool_use_error>Blocked: x</tool_use_error>'; exit 1")
        .await;

    assert_guard_bypassed(&run, &records);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wrapped_error_of_an_unknown_kind_still_stops_the_worker() {
    let fx = Fixture::new().await;
    // The fake agent's own failures always start with `Exit code N`, so the unknown kind is
    // made from the recorded fixture: the blocked result line gets a fully wrapped error of
    // another kind, and its `tool_use_result` is rewritten to stay consistent (`Error: ` plus
    // the new body). Only the "Blocked:" kind of the body is missing, so this proves that rule.
    let recorded =
        std::fs::read_to_string(claude_fixture("standalone_sleep_blocked.jsonl")).expect("fixture");
    let mut replaced = 0;
    let altered: Vec<String> = recorded
        .lines()
        .map(|line| {
            let mut value: Value = serde_json::from_str(line).expect("fixture line");
            let blocked = value["message"]["content"][0]["content"]
                .as_str()
                .is_some_and(|content| content.starts_with("<tool_use_error>Blocked:"));
            if blocked {
                value["message"]["content"][0]["content"] =
                    json!("<tool_use_error>Some other error</tool_use_error>");
                value["tool_use_result"] = json!("Error: Some other error");
                replaced += 1;
            }
            value.to_string()
        })
        .collect();
    assert_eq!(replaced, 1, "the recorded blocked result was replaced");
    let path = fx.data.path().join("unknown_kind.jsonl");
    std::fs::write(&path, altered.join("\n") + "\n").expect("fixture copy");

    let run = fx
        .run_guarded(json!({ "fixture": path }), guarded(Seen::Unseen))
        .await;

    assert_guard_bypassed(&run, &fx.guard_bypassed_records());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bash_result_the_hook_had_refused_stops_the_worker_too() {
    let fx = Fixture::new().await;

    let run = fx.run_guarded(plain_bash(), guarded(Seen::Refused)).await;

    assert_eq!(
        run.outcome.reason,
        failure(WorkerFailureReason::GuardBypassed)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bash_result_the_hook_allowed_does_not_stop_the_worker() {
    let fx = Fixture::new().await;

    let run = fx.run_guarded(plain_bash(), guarded(Seen::Allowed)).await;

    assert_eq!(run.outcome.state, WorkerState::Succeeded);
    assert!(
        fx.entries()
            .iter()
            .all(|entry| !matches!(entry.body, EntryBody::Orchestrator { .. }))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn without_an_observer_no_call_is_judged() {
    let fx = Fixture::new().await;

    let run = fx.run_guarded(plain_bash(), RunExtras::default()).await;

    assert_eq!(run.outcome.state, WorkerState::Succeeded);
}

// ---- agent configuration: Mine runs (task 6) --------------------------------------------------

impl Fixture {
    /// A worker request that loads the user's configuration (Mine), with the guard and, when
    /// asked, Briareu's MCP server attached.
    fn mine_request(&self, scenario: &Value, with_mcp: bool) -> LaunchRequest {
        let mut request = LaunchRequest::new(scenario.to_string(), &self.worktree);
        request.config_source = ConfigSource::Mine;
        request.guard = Some(self.guard());
        if with_mcp {
            request.mcp = Some(McpAttachment {
                config_path: self
                    .data
                    .path()
                    .join("run")
                    .join(format!("{}-1.mcp.json", self.worker)),
                server_name: "briareu".into(),
                url: "http://127.0.0.1:9/mcp".into(),
                bearer_token: "secret-token".into(),
            });
        }
        request
    }

    async fn run_request(&self, request: LaunchRequest, extras: RunExtras) -> GuardedOutcome {
        let context = self.context_with(&fake_agent().to_string_lossy(), request, fast());
        tokio::time::timeout(WAIT, run_worker_with(context, StopSignal::new(), extras))
            .await
            .expect("the run ends")
    }
}

/// A scenario that says one thing and then waits for a stop that only the runner can send.
fn says_then_hangs(init_override: Option<Value>) -> Value {
    let mut scenario = json!({ "steps": [{ "say": { "text": "hello" } }, "hang"] });
    if let Some(init) = init_override {
        scenario["init_override"] = init;
    }
    scenario
}

fn briareu_server(source: &str) -> Value {
    json!({ "name": "briareu", "status": "connected", "source": source })
}

const CONFLICT_ADVICE: &str = "rename it, or start a new orchestration with Isolated";

#[tokio::test(flavor = "multi_thread")]
async fn a_mine_run_with_briareus_server_listed_once_as_launch_runs() {
    let fx = Fixture::new().await;
    let scenario = json!({ "steps": [{ "say": { "text": "hello" } }, end_turn()] });

    let run = fx
        .run_request(fx.mine_request(&scenario, true), RunExtras::default())
        .await;

    assert_eq!(
        run.outcome.state,
        WorkerState::Succeeded,
        "{:?}",
        run.outcome
    );
    let loaded = fx
        .agent_events()
        .into_iter()
        .find_map(|event| match event {
            AgentEvent::ConfigLoaded { config } => Some(config),
            _ => None,
        })
        .expect("a config_loaded event");
    assert_eq!(
        loaded
            .mcp_servers
            .iter()
            .map(|server| (server.name.as_str(), server.origin))
            .collect::<Vec<_>>(),
        [("briareu", McpOrigin::Launch)]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_mine_run_whose_briareu_server_is_not_the_launched_one_fails_with_config_conflict() {
    let clashes = [
        // The user's server under Briareu's name.
        (
            "user origin",
            json!({ "mcp_servers": [briareu_server("user")] }),
        ),
        (
            "project origin",
            json!({ "mcp_servers": [briareu_server("project")] }),
        ),
        // Briareu's, and the user's next to it.
        (
            "twice",
            json!({ "mcp_servers": [briareu_server("dynamic"), briareu_server("user")] }),
        ),
        // Missing: fail closed too.
        ("missing", json!({ "mcp_servers": [] })),
    ];
    for (label, init) in clashes {
        let fx = Fixture::new().await;

        // The agent would hang after its first message: only the runner can end the run.
        let run = fx
            .run_request(
                fx.mine_request(&says_then_hangs(Some(init)), true),
                RunExtras::default(),
            )
            .await;

        assert_eq!(run.outcome.state, WorkerState::Failed, "{label}");
        assert_eq!(
            run.outcome.reason,
            failure(WorkerFailureReason::ConfigConflict),
            "{label}"
        );
        let message = run.outcome.message.expect("a message");
        assert!(
            message.contains("MCP server named `briareu`"),
            "{label}: {message}"
        );
        assert!(message.contains(CONFLICT_ADVICE), "{label}: {message}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn only_a_mine_run_with_briareus_server_is_checked_for_a_name_clash() {
    let scenario = || {
        let mut scenario = json!({ "steps": [{ "say": { "text": "hello" } }, end_turn()] });
        scenario["init_override"] = json!({ "mcp_servers": [briareu_server("user")] });
        scenario
    };

    // Isolated: the user's configuration never loaded, nothing to compare.
    let fx = Fixture::new().await;
    let mut request = fx.mine_request(&scenario(), true);
    request.config_source = ConfigSource::Isolated;
    let isolated = fx.run_request(request, RunExtras::default()).await;
    assert_eq!(
        isolated.outcome.state,
        WorkerState::Succeeded,
        "{:?}",
        isolated.outcome
    );

    // A manual worker has no Briareu server attached, Mine or not.
    let fx = Fixture::new().await;
    let manual = fx
        .run_request(fx.mine_request(&scenario(), false), RunExtras::default())
        .await;
    assert_eq!(
        manual.outcome.state,
        WorkerState::Succeeded,
        "{:?}",
        manual.outcome
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_config_report_is_not_checked_again() {
    // The first report is the one the stop is decided on; a later one only settles the states.
    let fx = Fixture::new().await;
    let mut scenario = json!({ "steps": [
        { "say": { "text": "one" } }, end_turn(),
        { "say": { "text": "two" } }, end_turn(),
    ]});
    scenario["init_override"] = json!({
        "mcp_servers": [briareu_server("dynamic")],
        "tools": briareu_tool_names(crate::mcp::auth::CallerRole::Worker),
    });

    let run = fx
        .run_request(fx.mine_request(&scenario, true), RunExtras::default())
        .await;

    assert_eq!(
        run.outcome.state,
        WorkerState::Succeeded,
        "{:?}",
        run.outcome
    );
    let reports = fx
        .agent_events()
        .iter()
        .filter(|event| matches!(event, AgentEvent::ConfigLoaded { .. }))
        .count();
    assert_eq!(reports, 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_mine_leader_whose_briareu_server_clashes_fails_with_config_conflict() {
    let fx = Fixture::new_leader().await;
    let mut request = fx.leader_request(&says_then_hangs(Some(
        json!({ "mcp_servers": [briareu_server("user")] }),
    )));
    request.config_source = ConfigSource::Mine;
    request.guard = Some(fx.guard());
    let leader = fx.start_leader_with(request, None);

    let outcome = leader.finish().await;

    assert_eq!(outcome.state, WorkerState::Failed, "{outcome:?}");
    assert_eq!(outcome.reason, failure(WorkerFailureReason::ConfigConflict));
    assert!(
        outcome
            .message
            .as_deref()
            .is_some_and(|message| message.contains(CONFLICT_ADVICE))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_isolated_leader_is_never_checked_for_a_name_clash() {
    let fx = Fixture::new_leader().await;
    let mut scenario = two_turns();
    scenario["init_override"] = json!({ "mcp_servers": [briareu_server("user")] });
    let mut leader = fx.start_leader(&scenario, None);

    leader.wait_for(TURN_ENDED).await;
    leader.close_input();
    let outcome = leader.finish().await;

    assert_ne!(outcome.reason, failure(WorkerFailureReason::ConfigConflict));
}

// ---- Briareu's tools hidden by a deny rule ---------------------------------------------------

/// The names the CLI lists for Briareu's tools of one role.
fn briareu_tool_names(role: crate::mcp::auth::CallerRole) -> Vec<String> {
    crate::mcp::tools::tools_for(role)
        .iter()
        .map(|tool| format!("mcp__briareu__{}", tool.name))
        .collect()
}

/// An `init_override` with Briareu's server in `status` and exactly `tools` in the tool list.
fn tools_init(status: &str, source: &str, tools: &[String]) -> Value {
    json!({
        "tools": tools,
        "mcp_servers": [{ "name": "briareu", "status": status, "source": source }],
    })
}

async fn run_leader_with_tools(source: ConfigSource, init: Value) -> WorkerOutcome {
    let fx = Fixture::new_leader().await;
    let mut request = fx.leader_request(&says_then_hangs(Some(init)));
    request.config_source = source;
    if source == ConfigSource::Mine {
        request.guard = Some(fx.guard());
    }
    fx.start_leader_with(request, None).finish().await
}

fn assert_hidden(outcome: &WorkerOutcome, hidden: &[&str], present: &[&str]) -> String {
    assert_eq!(outcome.state, WorkerState::Failed, "{outcome:?}");
    assert_eq!(
        outcome.reason,
        failure(WorkerFailureReason::BriareuToolsHidden),
        "{outcome:?}"
    );
    let message = outcome.message.clone().expect("a message");
    for name in hidden {
        assert!(message.contains(&format!("`{name}`")), "{name}: {message}");
    }
    for name in present {
        assert!(!message.contains(name), "{name}: {message}");
    }
    message
}

#[tokio::test(flavor = "multi_thread")]
async fn a_mine_leader_with_every_briareu_tool_hidden_fails_at_init() {
    let init = tools_init("connected", "dynamic", &["Read".to_owned()]);

    let outcome = run_leader_with_tools(ConfigSource::Mine, init).await;

    let all = briareu_tool_names(crate::mcp::auth::CallerRole::Leader);
    assert_eq!(all.len(), 9);
    let names: Vec<&str> = all.iter().map(String::as_str).collect();
    let message = assert_hidden(&outcome, &names, &[]);
    assert!(
        message.starts_with("Your configuration hides Briareu's tools from this agent:"),
        "{message}"
    );
    assert!(
        message.contains(
            "Allow `mcp__briareu` in your settings, or start a new orchestration with Isolated."
        ),
        "{message}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_mine_leader_missing_only_propose_plan_names_only_that_tool() {
    let tools: Vec<String> = briareu_tool_names(crate::mcp::auth::CallerRole::Leader)
        .into_iter()
        .filter(|name| name != "mcp__briareu__propose_plan")
        .collect();

    let outcome = run_leader_with_tools(
        ConfigSource::Mine,
        tools_init("connected", "dynamic", &tools),
    )
    .await;

    assert_hidden(
        &outcome,
        &["mcp__briareu__propose_plan"],
        &["mcp__briareu__get_status"],
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_isolated_leader_with_a_hidden_tool_gets_the_isolated_message() {
    let tools: Vec<String> = briareu_tool_names(crate::mcp::auth::CallerRole::Leader)
        .into_iter()
        .filter(|name| name != "mcp__briareu__propose_plan")
        .collect();

    let outcome = run_leader_with_tools(
        ConfigSource::Isolated,
        tools_init("connected", "dynamic", &tools),
    )
    .await;

    let message = assert_hidden(&outcome, &["mcp__briareu__propose_plan"], &[]);
    assert!(
        message.starts_with("The settings this agent loads hide Briareu's tools from it:")
            && message.contains(".claude/settings.json"),
        "{message}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_leader_mode_worker_without_ask_leader_fails_at_init() {
    for source in [ConfigSource::Mine, ConfigSource::Isolated] {
        let fx = Fixture::new().await;
        let mut request = fx.mine_request(
            &says_then_hangs(Some(tools_init("connected", "dynamic", &[]))),
            true,
        );
        request.config_source = source;

        let run = fx.run_request(request, RunExtras::default()).await;

        assert_hidden(&run.outcome, &["mcp__briareu__ask_leader"], &[]);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_with_every_briareu_tool_present_and_extra_tools_runs() {
    let fx = Fixture::new().await;
    let mut tools = briareu_tool_names(crate::mcp::auth::CallerRole::Worker);
    tools.extend(["Read".to_owned(), "mcp__user-srv__extra".to_owned()]);
    let mut scenario = json!({ "steps": [{ "say": { "text": "hello" } }, end_turn()] });
    scenario["init_override"] = tools_init("connected", "dynamic", &tools);

    let run = fx
        .run_request(fx.mine_request(&scenario, true), RunExtras::default())
        .await;

    assert_eq!(
        run.outcome.state,
        WorkerState::Succeeded,
        "{:?}",
        run.outcome
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_briareu_server_that_is_not_connected_is_not_judged_and_a_manual_worker_is_never_checked()
{
    // Pending: its tools are missing for another reason.
    let fx = Fixture::new().await;
    let mut scenario = json!({ "steps": [{ "say": { "text": "hello" } }, end_turn()] });
    scenario["init_override"] = tools_init("pending", "dynamic", &[]);
    let pending = fx
        .run_request(fx.mine_request(&scenario, true), RunExtras::default())
        .await;
    assert_eq!(
        pending.outcome.state,
        WorkerState::Succeeded,
        "{:?}",
        pending.outcome
    );

    // A manual worker has no attachment: no `mcp__` tool is expected.
    let fx = Fixture::new().await;
    let mut scenario = json!({ "steps": [{ "say": { "text": "hello" } }, end_turn()] });
    scenario["init_override"] = tools_init("connected", "dynamic", &[]);
    let manual = fx
        .run_request(fx.mine_request(&scenario, false), RunExtras::default())
        .await;
    assert_eq!(
        manual.outcome.state,
        WorkerState::Succeeded,
        "{:?}",
        manual.outcome
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_name_clash_is_reported_as_config_conflict_not_as_hidden_tools() {
    let fx = Fixture::new().await;

    let run = fx
        .run_request(
            fx.mine_request(
                &says_then_hangs(Some(tools_init("connected", "user", &[]))),
                true,
            ),
            RunExtras::default(),
        )
        .await;

    assert_eq!(run.outcome.state, WorkerState::Failed, "{:?}", run.outcome);
    assert_eq!(
        run.outcome.reason,
        failure(WorkerFailureReason::ConfigConflict)
    );
}

// ---- several `result` lines in one run ---------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn a_run_with_several_result_lines_is_read_to_the_exit_and_ends_with_the_last_cost() {
    let fx = Fixture::new().await;
    let scenario = json!({ "steps": [
        { "say": { "text": "first" } },
        { "end_turn": { "cost_usd": 0.05, "results": 2 } },
        { "say": { "text": "after the results" } },
        { "end_turn": { "cost_usd": 0.02 } },
    ]});

    let run = fx
        .run_request(fx.mine_request(&scenario, true), RunExtras::default())
        .await;

    assert_eq!(
        run.outcome.state,
        WorkerState::Succeeded,
        "{:?}",
        run.outcome
    );
    let events = fx.agent_events();
    let completed = events
        .iter()
        .filter(|event| matches!(event, AgentEvent::Completed(_)))
        .count();
    assert_eq!(completed, 3, "every result line was read");
    assert!(
        events.iter().any(|event| matches!(
            event,
            AgentEvent::Message { text, .. } if text == "after the results"
        )),
        "the stream was read past the first result"
    );
    let row = fx.row();
    near(row.cost_usd, 0.12);
    assert!(row.cost_final);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_mine_run_reports_the_cumulative_session_usage_and_an_isolated_one_the_results_usage() {
    let scenario = json!({ "steps": [
        { "say": { "text": "hello" } },
        { "end_turn": { "cost_usd": 0.01, "results": 3 } },
    ]});

    let fx = Fixture::new().await;
    let mine = fx
        .run_request(fx.mine_request(&scenario, true), RunExtras::default())
        .await;
    let mine_usage = fx.row().usage;
    let fx = Fixture::new().await;
    let mut request = fx.mine_request(&scenario, true);
    request.config_source = ConfigSource::Isolated;
    let isolated = fx.run_request(request, RunExtras::default()).await;
    let isolated_usage = fx.row().usage;

    assert_eq!(mine.outcome.state, WorkerState::Succeeded);
    assert_eq!(isolated.outcome.state, WorkerState::Succeeded);
    assert!(isolated_usage.output > 0);
    assert_eq!(mine_usage.output, 3 * isolated_usage.output);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_last_result_decides_how_the_run_is_classified() {
    let fx = Fixture::new().await;
    let scenario = json!({ "steps": [
        { "say": { "text": "first" } },
        { "end_turn": { "cost_usd": 0.01 } },
        { "say": { "text": "second" } },
        { "end_turn": { "cost_usd": 0.01, "is_error": true } },
    ]});

    let run = fx
        .run_request(fx.mine_request(&scenario, true), RunExtras::default())
        .await;

    assert_eq!(run.outcome.state, WorkerState::Failed, "{:?}", run.outcome);
    assert_eq!(
        run.outcome.reason,
        failure(WorkerFailureReason::ResultError)
    );
}

/// Answers `Allowed` for the first command call it is asked about and `Unseen` for the rest,
/// and keeps every `ConfigLoaded` it is handed.
struct FirstThenUnseen {
    asked: std::sync::atomic::AtomicUsize,
    configs: Mutex<Vec<LoadedConfig>>,
}

impl FirstThenUnseen {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            asked: std::sync::atomic::AtomicUsize::new(0),
            configs: Mutex::new(Vec::new()),
        })
    }
}

impl ToolObserver for FirstThenUnseen {
    fn bash_result(&self, _call_id: &str) -> Seen {
        if self.asked.fetch_add(1, Ordering::SeqCst) == 0 {
            Seen::Allowed
        } else {
            Seen::Unseen
        }
    }

    fn config_loaded(&self, config: &LoadedConfig) {
        self.configs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(config.clone());
    }
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn the_watch_goes_on_after_a_result_and_a_later_unseen_command_still_stops_the_worker() {
    let fx = Fixture::new().await;
    let scenario = json!({ "steps": [
        bash_step("echo one"),
        { "end_turn": { "cost_usd": 0.05, "results": 2 } },
        bash_step("echo two"),
        "hang",
    ]});
    let extras = RunExtras {
        observer: Some(FirstThenUnseen::new()),
        snapshot_path: None,
    };

    let run = fx
        .run_request(fx.mine_request(&scenario, true), extras)
        .await;

    assert_eq!(
        run.outcome.reason,
        failure(WorkerFailureReason::GuardBypassed),
        "{:?}",
        run.outcome
    );
    assert_eq!(fx.guard_bypassed_records().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_runner_hands_each_config_report_to_the_observer() {
    let fx = Fixture::new().await;
    let mut scenario = json!({ "steps": [
        { "say": { "text": "one" } }, end_turn(),
        { "say": { "text": "two" } }, end_turn(),
    ]});
    scenario["init_override"] = json!({
        "mcp_servers": [briareu_server("dynamic")],
        "tools": briareu_tool_names(crate::mcp::auth::CallerRole::Worker),
        "skills": ["review"],
    });
    let observer = FirstThenUnseen::new();
    let extras = RunExtras {
        observer: Some(observer.clone()),
        snapshot_path: None,
    };

    let run = fx
        .run_request(fx.mine_request(&scenario, true), extras)
        .await;

    assert_eq!(
        run.outcome.state,
        WorkerState::Succeeded,
        "{:?}",
        run.outcome
    );
    let configs = observer.configs.lock().unwrap().clone();
    assert_eq!(configs.len(), 2, "one per `init` line");
    assert!(configs.iter().all(|config| config.skills == ["review"]));
}

// ---- a subagent call the Agent hook did not answer ---------------------------------------------

fn agent_step(skip_hooks: bool) -> Value {
    json!({ "agent": { "subagent_type": "general-purpose", "description": "d", "prompt": "p",
        "skip_hooks": skip_hooks } })
}

#[tokio::test(flavor = "multi_thread")]
async fn a_mine_worker_whose_agent_hook_did_not_fire_is_stopped_as_guard_bypassed() {
    let fx = Fixture::new().await;
    let scenario = json!({ "steps": [agent_step(true), "hang"] });

    let run = fx
        .run_request(fx.mine_request(&scenario, true), guarded(Seen::Unseen))
        .await;

    assert_eq!(
        run.outcome.reason,
        failure(WorkerFailureReason::GuardBypassed),
        "{:?}",
        run.outcome
    );
    let records = fx.guard_bypassed_records();
    assert_eq!(records.len(), 1, "{records:?}");
    assert_eq!(records[0].1, "Agent");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_mine_worker_whose_agent_call_the_hook_allowed_goes_on() {
    let fx = Fixture::new().await;
    let scenario = json!({ "steps": [agent_step(true), { "end_turn": {} }] });

    let run = fx
        .run_request(fx.mine_request(&scenario, true), guarded(Seen::Allowed))
        .await;

    assert_eq!(
        run.outcome.state,
        WorkerState::Succeeded,
        "{:?}",
        run.outcome
    );
    assert!(fx.guard_bypassed_records().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_isolated_worker_is_not_judged_on_subagent_calls() {
    let fx = Fixture::new().await;
    let scenario = json!({ "steps": [agent_step(true), { "end_turn": {} }] });
    let mut request = fx.mine_request(&scenario, true);
    request.config_source = ConfigSource::Isolated;

    let run = fx.run_request(request, guarded(Seen::Unseen)).await;

    assert_eq!(
        run.outcome.state,
        WorkerState::Succeeded,
        "{:?}",
        run.outcome
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_mine_leader_whose_agent_hook_did_not_fire_is_stopped_as_guard_bypassed() {
    let fx = Fixture::new_leader().await;
    let scenario = json!({ "steps": [agent_step(true), "hang"] });
    let mut request = fx.leader_request(&scenario);
    request.config_source = ConfigSource::Mine;
    request.guard = Some(fx.guard());
    let (_input, rx) = mpsc::channel(16);
    let (signals_tx, _signals) = mpsc::unbounded_channel();
    let mut context = fx.context_with(&fake_agent().to_string_lossy(), request, fast());
    context.leader = Some(LeaderLink {
        input: rx,
        signals: signals_tx,
        prior: None,
    });

    let run = tokio::time::timeout(
        WAIT,
        run_worker_with(context, StopSignal::new(), guarded(Seen::Unseen)),
    )
    .await
    .expect("the run ends");

    assert_eq!(
        run.outcome.reason,
        failure(WorkerFailureReason::GuardBypassed),
        "{:?}",
        run.outcome
    );
}

fn agent_watch(seen: Seen) -> (StreamWatch, Arc<SelfStop>) {
    let stop = Arc::new(SelfStop::default());
    let watch = StreamWatch {
        stop: Arc::clone(&stop),
        floor: None,
        sandbox_tmpdir: None,
        shell_calls: Default::default(),
        agent_calls: Default::default(),
        agent_observer: Some(Arc::new(Always(seen))),
        observer: None,
        config_observer: None,
        briareu_server: None,
        config_checked: false,
        briareu_tools: None,
        tools_seen: Vec::new(),
        tools_judged: false,
    };
    (watch, stop)
}

fn agent_call_and_result(is_error: bool) -> Vec<AgentEvent> {
    vec![
        AgentEvent::ToolCall {
            call_id: "t1".into(),
            tool: "Agent".into(),
            input: json!({}),
            parent_call_id: None,
        },
        AgentEvent::ToolResult {
            call_id: "t1".into(),
            is_error,
            output: "InputValidationError".into(),
            parent_call_id: None,
        },
    ]
}

#[test]
fn an_error_result_of_an_agent_call_the_hook_never_saw_is_not_a_bypass() {
    let (mut watch, stop) = agent_watch(Seen::Unseen);
    watch.inspect(&agent_call_and_result(true), &[]);
    assert!(stop.failure().is_none());

    let (mut watch, stop) = agent_watch(Seen::Unseen);
    watch.inspect(&agent_call_and_result(false), &[]);
    assert!(stop.failure().is_some(), "a result that is not an error is");
}

// ---- a Mine worker and the sandbox's temporary folder ------------------------------------------

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_mine_accept_edits_worker_with_a_long_home_uses_the_short_root() {
    let fx = Fixture::new().await;
    let xdg = tempfile::Builder::new()
        .prefix("x")
        .tempdir_in("/tmp")
        .expect("xdg");
    let request = fx.mine_request(
        &json!({ "steps": [bash_step("echo \"$TMPDIR\""), end_turn()] }),
        false,
    );
    assert!(request.sandbox.is_none(), "no sandbox of Briareu's own");
    let mut context = fx.context_with(&fake_agent().to_string_lossy(), request, fast());
    context.temp.root = fx.data.path().join("l".repeat(120));
    context.temp.xdg_runtime_dir = Some(xdg.path().to_owned());

    let outcome = tokio::time::timeout(WAIT, run_worker(context, StopSignal::new()))
        .await
        .expect("the run ends");

    assert_eq!(outcome.state, WorkerState::Succeeded, "{outcome:?}");
    let output = fx
        .agent_events()
        .into_iter()
        .find_map(|event| match event {
            AgentEvent::ToolResult { output, .. } => Some(output),
            _ => None,
        })
        .expect("a tool result");
    assert!(
        output.starts_with(&xdg.path().join("briareu").display().to_string()),
        "{output}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_mine_worker_with_no_root_that_fits_fails_with_sandbox_unavailable() {
    let fx = Fixture::new().await;
    let request = fx.mine_request(&fixture_scenario("bash_tool.jsonl"), false);
    let mut context = fx.context_with(&fake_agent().to_string_lossy(), request, fast());
    context.temp.root = fx.data.path().join("l".repeat(120));
    context.temp.xdg_runtime_dir = None;

    let outcome = tokio::time::timeout(WAIT, run_worker(context, StopSignal::new()))
        .await
        .expect("the run ends");

    assert_eq!(
        outcome.reason,
        failure(WorkerFailureReason::SandboxUnavailable)
    );
    assert!(
        outcome
            .message
            .as_deref()
            .is_some_and(|message| message.contains("too long for Claude Code's sandbox"))
    );
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_mine_worker_whose_bash_result_reports_bridge_sockets_ends_at_once() {
    let fx = Fixture::new().await;
    let scenario = json!({
        "steps": [bash_step(&format!("echo '{BRIDGE_FAILURE}' >&2; exit 1")), "hang"],
    });
    let request = fx.mine_request(&scenario, false);
    let context = fx.context_with(&fake_agent().to_string_lossy(), request, fast());

    let outcome = tokio::time::timeout(WAIT, run_worker(context, StopSignal::new()))
        .await
        .expect("the run ends although the agent would hang");

    assert_eq!(outcome.state, WorkerState::Failed);
    assert_eq!(
        outcome.reason,
        failure(WorkerFailureReason::SandboxUnavailable)
    );
    let message = outcome.message.expect("a message");
    assert!(
        message.contains(&fx.tmpdir().display().to_string()),
        "{message}"
    );
}
