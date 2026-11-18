//! Helpers of the `api_*` integration tests: the core opened on a temporary data directory
//! with the fake agent, scenario tasks and waiting on subscriptions with generous timeouts.
//! Include with `mod support; mod api_support;`.
#![allow(dead_code)]

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::Duration;

use briareu_core::api::{
    Briareu, CoreConfig, EntryScope, LogEntryView, NewOrchestration, NewTask, OrchestrationDetail,
    OrchestrationId, OrchestrationState, StreamMessage, SubscribeRequest, Subscription, WorkerId,
};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::runtime::Handle;

use crate::support::fake_agent::{claude_fixture, fake_agent};
use crate::support::repo::{TempRepo, temp_repo};

pub const WAIT: Duration = Duration::from_secs(60);

/// A configuration that runs the fake agent with short batches and a fast repository watcher.
pub fn core_config(data: &Path) -> CoreConfig {
    let mut config = CoreConfig::new(data);
    config.claude_program = fake_agent().to_string_lossy().into_owned();
    config.kill_grace = Duration::from_secs(10);
    config.batch_window = Duration::from_millis(2);
    config.watcher_interval = Duration::from_millis(100);
    // Workers' private temporary folders never go under the real home.
    config.temp_root = data.join("tmp-root");
    // The user's agents come from a folder of the test, never from the real home.
    config.claude_config_dir = Some(data.join("claude-config"));
    config
}

pub struct Env {
    pub data: TempDir,
    pub repo: TempRepo,
    pub core: Briareu,
}

impl Env {
    pub async fn new() -> Self {
        Self::with(|_| {}).await
    }

    pub async fn with(tweak: impl FnOnce(&mut CoreConfig)) -> Self {
        let data = tempfile::tempdir().expect("data dir");
        let mut config = core_config(data.path());
        tweak(&mut config);
        let core = Briareu::open(config, Handle::current())
            .await
            .expect("the core opens");
        Self {
            data,
            repo: temp_repo(),
            core,
        }
    }

    pub fn input(&self, tasks: Vec<NewTask>, concurrency: u8) -> NewOrchestration {
        NewOrchestration {
            goal: "a test goal".into(),
            repo_path: self.repo.path().display().to_string(),
            tasks,
            concurrency: Some(concurrency),
            model: None,
            allowed_commands: Vec::new(),
            bypass_permissions: false,
            allow_git_remotes: false,
            confirm_dirty: false,
            workers_config: briareu_core::adapter::ConfigSource::Isolated,
        }
    }

    pub async fn create(&self, tasks: Vec<NewTask>, concurrency: u8) -> OrchestrationDetail {
        self.core
            .create_orchestration(self.input(tasks, concurrency))
            .await
            .expect("the orchestration is created")
    }

    pub async fn shutdown(self) {
        self.core.shutdown().await;
    }
}

/// A task whose brief is a fake agent scenario, in the fenced block Briareu's footer leaves
/// intact (every worker's brief ends with notes, so the whole text is no longer JSON).
pub fn scenario_task(title: &str, scenario: &Value) -> NewTask {
    NewTask {
        title: title.into(),
        brief: format!("```fake-agent-scenario\n{scenario}\n```"),
    }
}

/// A task that replays a recorded fixture.
pub fn fixture_task(title: &str, fixture: &str) -> NewTask {
    scenario_task(title, &json!({ "fixture": claude_fixture(fixture) }))
}

/// The `total_cost_usd` of the `result` line of a fixture.
pub fn fixture_cost(fixture: &str) -> f64 {
    std::fs::read_to_string(claude_fixture(fixture))
        .expect("fixture")
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|line| line["type"] == "result")
        .and_then(|line| line["total_cost_usd"].as_f64())
        .expect("fixture has a result with a cost")
}

pub fn id_of(text: &str) -> WorkerId {
    text.parse().expect("a UUID")
}

/// The next message, failing the test after the generous timeout.
pub async fn next_message(subscription: &mut Subscription) -> StreamMessage {
    tokio::time::timeout(WAIT, subscription.next())
        .await
        .expect("timed out waiting for a stream message")
        .expect("the subscription ended")
}

pub async fn subscribe(core: &Briareu, from: u64, entries: EntryScope) -> Subscription {
    core.subscribe(SubscribeRequest { from, entries })
        .await
        .expect("subscribes")
}

/// Reads messages until `done` is true for one of them; returns all messages read.
pub async fn read_until(
    subscription: &mut Subscription,
    mut done: impl FnMut(&StreamMessage) -> bool,
) -> Vec<StreamMessage> {
    let mut messages = Vec::new();
    loop {
        let message = next_message(subscription).await;
        let stop = done(&message);
        messages.push(message);
        if stop {
            return messages;
        }
    }
}

fn finishes(message: &StreamMessage, id: OrchestrationId) -> bool {
    matches!(message, StreamMessage::Batch(batch)
        if batch.orchestrations.iter().any(|s| s.id == id && s.state == OrchestrationState::Finished))
}

/// Waits (on a subscription) until the orchestration is finished, then returns its detail.
pub async fn wait_finished(core: &Briareu, id: OrchestrationId) -> OrchestrationDetail {
    let mut subscription = subscribe(core, 0, EntryScope::None).await;
    read_until(&mut subscription, |m| finishes(m, id)).await;
    core.get_orchestration(id).await.expect("detail")
}

/// Every entry of a worker, read page by page.
pub async fn worker_log(core: &Briareu, worker: WorkerId) -> Vec<LogEntryView> {
    let mut entries = Vec::new();
    let mut after = 0;
    loop {
        let page = core
            .get_worker_log(worker, after, 1000)
            .await
            .expect("log page");
        after = page.last_seq;
        entries.extend(page.entries);
        if !page.more {
            return entries;
        }
    }
}

/// Every entry of an orchestration, in global order.
pub async fn stored_log(core: &Briareu, detail: &OrchestrationDetail) -> Vec<LogEntryView> {
    let mut all = Vec::new();
    for worker in &detail.workers {
        all.extend(worker_log(core, worker.id).await);
    }
    all.sort_by_key(|entry| entry.id);
    all
}

/// Checks the stream contract on the entries it delivers: ids strictly increase across
/// batches (no duplicate, no reordering) and, per worker, `seq` has no gap.
#[derive(Default)]
pub struct StreamChecker {
    /// The stream starts at cursor 0, so every worker's first entry must be `seq` 1.
    pub from_start: bool,
    pub entries: Vec<LogEntryView>,
    last_id: u64,
    seqs: HashMap<WorkerId, u64>,
    pub caught_up: Vec<u64>,
}

impl StreamChecker {
    pub fn from_zero() -> Self {
        Self {
            from_start: true,
            ..Self::default()
        }
    }

    pub fn apply(&mut self, message: &StreamMessage) {
        match message {
            StreamMessage::Batch(batch) => {
                for entry in &batch.entries {
                    assert!(
                        entry.id > self.last_id,
                        "duplicate or reordered entry {}",
                        entry.id
                    );
                    self.last_id = entry.id;
                    match self.seqs.insert(entry.worker_id, entry.seq) {
                        Some(previous) => assert_eq!(
                            entry.seq,
                            previous + 1,
                            "gap in worker {} at {}",
                            entry.worker_id,
                            entry.seq
                        ),
                        None if self.from_start => assert_eq!(entry.seq, 1),
                        None => {}
                    }
                    self.entries.push(entry.clone());
                }
            }
            StreamMessage::CaughtUp { cursor } => self.caught_up.push(*cursor),
        }
    }

    pub fn ids(&self) -> HashSet<u64> {
        self.entries.iter().map(|e| e.id).collect()
    }
}

// ---- leader orchestrations ---------------------------------------------------------------------

use std::path::PathBuf;

use briareu_core::api::{LeaderChoice, NewLeaderOrchestration};

/// A scripted step: an MCP tool call of the fake leader.
pub fn call(tool: &str, arguments: Value) -> Value {
    json!({"call": {"tool": tool, "arguments": arguments}})
}

pub fn end_turn() -> Value {
    json!({"end_turn": {"cost_usd": 0.01}})
}

pub fn wait_for(text: &str) -> Value {
    json!({"wait": {"contains": text}})
}

/// A leader that waits for its first message, then runs `steps`.
pub fn leader_scenario(steps: Vec<Value>) -> Value {
    let mut all = vec![json!({"wait": {"contains": ""}})];
    all.extend(steps);
    json!({"steps": all})
}

/// A leader with a session that can be resumed (needs [`state_wrapper`]).
pub fn resumable_scenario(state_dir: &Path, steps: Vec<Value>, resume: Vec<Value>) -> Value {
    let mut all = vec![json!({"wait": {"contains": ""}})];
    all.extend(steps);
    json!({
        "session_id": "leader-session",
        "state_dir": state_dir,
        "steps": all,
        "resume_steps": resume,
    })
}

/// A subtask of a plan whose worker plays `scenario`.
pub fn plan_subtask(key: &str, title: &str, scenario: &Value, depends_on: &[&str]) -> Value {
    json!({
        "key": key,
        "title": title,
        "brief": format!("Do {title}.\n```fake-agent-scenario\n{scenario}\n```"),
        "depends_on": depends_on,
    })
}

/// A worker that writes `file`, commits and ends.
pub fn writes(file: &str, content: &str) -> Value {
    json!({
        "write_files": [{"path": file, "content": content}],
        "commit": true,
        "steps": [{"say": {"text": "done"}}, end_turn()],
    })
}

/// The steps of a leader that proposes `subtasks`, waits for the approval and then runs
/// `steps`.
pub fn planning(subtasks: Value, steps: Vec<Value>) -> Value {
    let mut all = vec![
        call(
            "propose_plan",
            json!({"rationale": "Do it in order.", "subtasks": subtasks}),
        ),
        end_turn(),
        wait_for("plan_approved"),
        end_turn(),
    ];
    all.extend(steps);
    leader_scenario(all)
}

/// A program that tells the fake agent where its stored sessions are (a resumed run has no
/// scenario block to say so) and runs it.
pub fn state_wrapper(data: &Path) -> String {
    use std::os::unix::fs::PermissionsExt;
    let state = data.join("fake-state");
    std::fs::create_dir_all(&state).expect("state dir");
    let path: PathBuf = data.join("fake-leader.sh");
    let script = format!(
        "#!/bin/sh\nFAKE_AGENT_STATE_DIR='{}' exec '{}' \"$@\"\n",
        state.display(),
        fake_agent().display()
    );
    std::fs::write(&path, script).expect("wrapper");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    path.to_string_lossy().into_owned()
}

impl Env {
    /// The input of a leader orchestration whose leader plays `scenario`.
    pub fn leader_input(&self, scenario: &Value) -> NewLeaderOrchestration {
        NewLeaderOrchestration {
            goal: format!("Build the thing.\n```fake-agent-scenario\n{scenario}\n```"),
            repo_path: self.repo.path().display().to_string(),
            leader: LeaderChoice {
                provider: "claude_code".to_owned(),
                model: None,
            },
            concurrency: Some(2),
            model: None,
            allowed_commands: Vec::new(),
            bypass_permissions: false,
            allow_git_remotes: false,
            confirm_dirty: false,
            leader_config: briareu_core::adapter::ConfigSource::Isolated,
            workers_config: briareu_core::adapter::ConfigSource::Isolated,
        }
    }

    pub async fn create_leader(&self, scenario: &Value) -> OrchestrationDetail {
        self.core
            .create_leader_orchestration(self.leader_input(scenario))
            .await
            .expect("the leader orchestration is created")
    }

    /// Commits a script that prints a lot, which `run_checks` can run when allowed.
    pub fn add_big_script(&self) {
        use std::os::unix::fs::PermissionsExt;
        let path = self.repo.path().join("big.sh");
        std::fs::write(&path, "#!/bin/sh\nseq 1 3000\n").expect("script");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        self.repo.git(&["add", "big.sh"]);
        self.repo.git(&[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@localhost",
            "commit",
            "--quiet",
            "--no-verify",
            "-m",
            "script",
        ]);
    }
}

/// Waits (on a subscription) until `ready` holds for the detail of `id`; returns it.
pub async fn wait_detail(
    core: &Briareu,
    id: OrchestrationId,
    what: &str,
    ready: impl Fn(&OrchestrationDetail) -> bool,
) -> OrchestrationDetail {
    let mut subscription = subscribe(core, 0, EntryScope::None).await;
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        let detail = core.get_orchestration(id).await.expect("detail");
        if ready(&detail) {
            return detail;
        }
        let message = tokio::time::timeout_at(deadline, subscription.next())
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for {what}\n{detail:#?}"));
        assert!(message.is_some(), "the subscription ended");
    }
}
