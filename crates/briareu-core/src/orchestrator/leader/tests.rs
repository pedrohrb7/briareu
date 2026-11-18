//! Conductor tests: the real store, real temporary git repositories and the fake agent as the
//! leader, driven by scripted `steps` that call the MCP tools. The real CLI is never called.
//! Waiting is done on store broadcasts with generous timeouts, never on fixed sleeps.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rusqlite::Connection;
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::runtime::Handle;
use tokio::sync::broadcast;

use super::plan::{PlanBody, PlanInput, PlanSubtaskInput};
use super::prompts::LeaderNotice;
use super::*;
use crate::id::OrchestrationId;
use crate::log::{LogEntry, RunnerRecord};
use crate::orchestrator::{Orchestrator, OrchestratorConfig};
use crate::runner::Timing;
use crate::state::WorkerFailureReason;
use crate::store::rows::{OrchestrationMode, Party, PlanStatus, QuestionState};
use crate::store::{CommittedBatch, StoreConfig};
use crate::support::fake_agent::fake_agent;
use crate::support::repo::{TempRepo, temp_repo};

const WAIT: Duration = Duration::from_secs(60);

// ---- harness --------------------------------------------------------------------------------

/// The agent program of a test: a script that tells the fake agent where its stored sessions
/// are (a resumed run has no scenario block to say so) and runs it. `exec` keeps the pid.
fn agent_wrapper(data: &std::path::Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let state = data.join("fake-state");
    std::fs::create_dir_all(&state).expect("state dir");
    let path = data.join("fake-leader.sh");
    let script = format!(
        "#!/bin/sh\nFAKE_AGENT_STATE_DIR='{}' exec '{}' \"$@\"\n",
        state.display(),
        fake_agent().display()
    );
    std::fs::write(&path, script).expect("wrapper");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    path
}

fn config(data: &std::path::Path) -> OrchestratorConfig {
    let mut config = OrchestratorConfig::new(data);
    config.agent_program = agent_wrapper(data).to_string_lossy().into_owned();
    config.timing = Timing {
        kill_grace: Duration::from_secs(10),
        pipe_drain: Duration::from_secs(2),
        ..Timing::default()
    };
    config.store = StoreConfig {
        batch_window: Duration::from_millis(2),
        ..StoreConfig::default()
    };
    config.watcher_interval = Duration::from_millis(100);
    // Workers' private temporary folders never go under the real home.
    config.temp_root = data.join("tmp-root");
    config
}

struct Harness {
    data: TempDir,
    repo: TempRepo,
    orch: Option<Orchestrator>,
    rx: broadcast::Receiver<Arc<CommittedBatch>>,
    conn: Connection,
}

impl Harness {
    async fn new() -> Self {
        Self::new_with(|_| {}).await
    }

    async fn new_with(tweak: impl FnOnce(&mut OrchestratorConfig)) -> Self {
        let data = tempfile::tempdir().expect("data dir");
        let mut config = config(data.path());
        tweak(&mut config);
        let orch = Orchestrator::open(config, Handle::current())
            .await
            .expect("orchestrator opens");
        let rx = orch.subscribe().expect("subscribe");
        let conn = orch.reader().expect("reader");
        Self {
            data,
            repo: temp_repo(),
            orch: Some(orch),
            rx,
            conn,
        }
    }

    fn orch(&self) -> &Orchestrator {
        self.orch.as_ref().expect("the orchestrator is open")
    }

    /// Shuts the orchestrator down and opens a new one on the same data directory, like an app
    /// restart.
    async fn reopen(&mut self) {
        if let Some(orch) = self.orch.take() {
            orch.shutdown().await;
        }
        let orch = Orchestrator::open(config(self.data.path()), Handle::current())
            .await
            .expect("orchestrator reopens");
        self.rx = orch.subscribe().expect("subscribe");
        self.conn = orch.reader().expect("reader");
        self.orch = Some(orch);
    }

    /// Ends the test: stops every process.
    async fn finish(mut self) {
        if let Some(orch) = self.orch.take() {
            orch.shutdown().await;
        }
    }

    fn state_dir(&self) -> PathBuf {
        let dir = self.data.path().join("fake-state");
        std::fs::create_dir_all(&dir).expect("state dir");
        dir
    }

    /// A leader orchestration whose leader plays `scenario`.
    async fn create(&self, scenario: Value) -> OrchestrationId {
        self.create_with(scenario, |_| {}).await
    }

    async fn create_with(
        &self,
        scenario: Value,
        tweak: impl FnOnce(&mut NewLeaderOrchestration),
    ) -> OrchestrationId {
        let mut input = NewLeaderOrchestration {
            goal: format!("Build the thing.\n```fake-agent-scenario\n{scenario}\n```"),
            repo_path: self.repo.path().display().to_string(),
            leader_provider: None,
            leader_model: None,
            model: None,
            concurrency: Some(2),
            allowed_commands: Vec::new(),
            bypass_permissions: false,
            allow_git_remotes: false,
            confirm_dirty: false,
            leader_config: crate::adapter::ConfigSource::Isolated,
            workers_config: crate::adapter::ConfigSource::Isolated,
        };
        tweak(&mut input);
        self.orch()
            .create_leader_orchestration(input)
            .await
            .expect("the orchestration is created")
            .orchestration
            .id
    }

    async fn wait(&mut self, what: &str, check: impl Fn(&Connection) -> bool) {
        let deadline = tokio::time::Instant::now() + WAIT;
        loop {
            if check(&self.conn) {
                return;
            }
            match tokio::time::timeout_at(deadline, self.rx.recv()).await {
                Ok(Ok(_) | Err(broadcast::error::RecvError::Lagged(_))) => {}
                Ok(Err(broadcast::error::RecvError::Closed)) => panic!("the store closed"),
                Err(_) => panic!("timed out waiting for {what}\n{}", self.diagnostics()),
            }
        }
    }

    /// The runner and orchestrator entries of every orchestration, for a failed wait.
    fn diagnostics(&self) -> String {
        let entries = read::entries_after(&self.conn, 0, None, 1_000_000).unwrap_or_default();
        entries
            .iter()
            .filter(|entry| !matches!(entry.body, EntryBody::Agent { .. }))
            .map(|entry| format!("{} w{} {:?}", entry.id, entry.worker_id, entry.body))
            .collect::<Vec<_>>()
            .join("\n")
    }

    async fn wait_leader(&mut self, id: OrchestrationId, state: WorkerState) {
        self.wait(&format!("the leader to be {state:?}"), move |conn| {
            leader_of(conn, id).state == state
        })
        .await;
    }

    /// The leader is idle and has settled everything it was told.
    async fn wait_idle_and_settled(&mut self, id: OrchestrationId) {
        self.wait(
            "the leader to be idle with every row settled",
            move |conn| {
                leader_of(conn, id).state == WorkerState::Idle
                    && read::inbox(conn, id)
                        .expect("inbox")
                        .iter()
                        .all(|row| row.settled_at.is_some())
            },
        )
        .await;
    }

    async fn wait_pending_plan(&mut self, id: OrchestrationId) -> u32 {
        self.wait("a pending plan", move |conn| {
            pending_plan(conn, id).is_some()
        })
        .await;
        pending_plan(&self.conn, id).expect("pending")
    }

    fn orchestration(&self, id: OrchestrationId) -> OrchestrationRow {
        read::orchestration(&self.conn, id)
            .expect("query")
            .expect("row")
    }

    fn leader(&self, id: OrchestrationId) -> WorkerRow {
        leader_of(&self.conn, id)
    }

    fn log(&self, id: OrchestrationId) -> Vec<LogEntry> {
        read::entries_after(&self.conn, 0, Some(id), 1_000_000).expect("log")
    }

    fn records(&self, id: OrchestrationId) -> Vec<OrchestratorRecord> {
        self.log(id)
            .into_iter()
            .filter_map(|entry| match entry.body {
                EntryBody::Orchestrator { record } => Some(record),
                _ => None,
            })
            .collect()
    }

    /// What the fake agent echoed for the messages it read (`echo_input`).
    fn echoed_input(&self, id: OrchestrationId) -> Vec<String> {
        self.log(id)
            .into_iter()
            .filter_map(|entry| match entry.body {
                EntryBody::Runner {
                    record: RunnerRecord::Stderr { text },
                } if text.starts_with("fake-agent-input") => Some(text),
                _ => None,
            })
            .collect()
    }

    fn inbox(&self, id: OrchestrationId) -> Vec<InboxRow> {
        read::inbox(&self.conn, id).expect("inbox")
    }

    fn git_branches(&self) -> String {
        self.repo.git(&["branch", "--list"])
    }
}

fn leader_of(conn: &Connection, id: OrchestrationId) -> WorkerRow {
    read::workers_of(conn, id)
        .expect("workers")
        .into_iter()
        .find(|worker| worker.role == WorkerRole::Leader)
        .expect("the leader row")
}

fn pending_plan(conn: &Connection, id: OrchestrationId) -> Option<u32> {
    read::orchestration(conn, id)
        .expect("query")
        .expect("row")
        .pending_plan_version
}

/// A leader that waits for its first message, then runs `steps`, then stays idle.
fn leader(steps: Vec<Value>) -> Value {
    let mut all = vec![json!({"wait": {"contains": ""}})];
    all.extend(steps);
    json!({"echo_input": true, "steps": all})
}

/// A leader with a session that can be resumed.
fn resumable(state_dir: &std::path::Path, steps: Vec<Value>, resume: Vec<Value>) -> Value {
    let mut all = vec![json!({"wait": {"contains": ""}})];
    all.extend(steps);
    json!({
        "echo_input": true,
        "session_id": "leader-session",
        "state_dir": state_dir,
        "steps": all,
        "resume_steps": resume,
    })
}

fn end_turn() -> Value {
    json!({"end_turn": {"cost_usd": 0.01}})
}

fn wait_for(text: &str) -> Value {
    json!({"wait": {"contains": text}})
}

fn call(tool: &str, arguments: Value) -> Value {
    json!({"call": {"tool": tool, "arguments": arguments}})
}

fn call_error(tool: &str, arguments: Value) -> Value {
    json!({"call": {"tool": tool, "arguments": arguments, "expect": "error"}})
}

/// Two subtasks whose workers hang until they are stopped.
fn two_subtasks() -> Value {
    json!([
        {"key": "a", "title": "Add model", "brief": scripted("Add the model.", json!({"hang": true}))},
        {"key": "b", "title": "Add API", "brief": scripted("Add the API.", json!({"hang": true})), "depends_on": ["a"]}
    ])
}

/// A subtask brief that carries the fake worker's scenario in a fenced block.
fn scripted(text: &str, scenario: Value) -> String {
    format!("{text}\n```fake-agent-scenario\n{scenario}\n```")
}

/// A worker that writes `file` with `content`, commits, ends its turn and exits.
fn writes(file: &str, content: &str) -> Value {
    json!({
        "write_files": [{"path": file, "content": content}],
        "commit": true,
        "steps": [{"say": {"text": "done"}}, end_turn()],
    })
}

fn propose(subtasks: Value) -> Value {
    call(
        "propose_plan",
        json!({"rationale": "Two steps, the API needs the model.", "subtasks": subtasks}),
    )
}

fn subtask_input(key: &str, title: &str, depends_on: &[&str]) -> PlanSubtaskInput {
    PlanSubtaskInput {
        key: key.to_owned(),
        title: title.to_owned(),
        brief: format!("Do {title}."),
        provider: None,
        model: None,
        depends_on: depends_on.iter().map(|d| (*d).to_owned()).collect(),
        rerun: false,
    }
}

fn leader_input_texts(records: &[OrchestratorRecord]) -> Vec<String> {
    records
        .iter()
        .filter_map(|record| match record {
            OrchestratorRecord::LeaderInput { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

fn mcp_config_files(data: &std::path::Path) -> usize {
    std::fs::read_dir(data.join("run"))
        .map(|dir| {
            dir.filter_map(Result::ok)
                .filter(|entry| entry.file_name().to_string_lossy().ends_with(".mcp.json"))
                .count()
        })
        .unwrap_or(0)
}

// ---- creation -------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn creation_makes_the_branch_the_worktree_and_the_leader_row_and_no_tasks() {
    let mut h = Harness::new().await;
    let id = h.create(leader(vec![end_turn()])).await;

    h.wait_idle_and_settled(id).await;
    let row = h.orchestration(id);
    assert_eq!(row.mode, OrchestrationMode::Leader);
    assert_eq!(row.phase, Some(OrchestrationPhase::Planning));
    let branch = row.orchestration_branch.clone().expect("branch");
    assert!(branch.starts_with("briareu/build-the-thing-"));
    assert!(branch.ends_with(&id.short()));
    assert!(h.git_branches().contains(&branch));
    let worktree = PathBuf::from(row.orchestration_worktree.expect("worktree"));
    assert!(worktree.starts_with(h.data.path().join("worktrees").join(id.short())));
    assert!(worktree.join("README.md").is_file());
    assert_eq!(
        row.orchestration_tip.as_deref(),
        Some(row.base_commit.as_str())
    );

    let leader = h.leader(id);
    assert_eq!(leader.attempt, 1);
    assert!(leader.task_id.is_none());
    assert_eq!(leader.branch, branch);
    assert!(read::tasks(&h.conn, id).expect("tasks").is_empty());
    assert!(h.records(id).iter().any(|r| matches!(
        r,
        OrchestratorRecord::StageChanged { phase } if phase == "planning"
    )));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn creation_validates_input_and_the_leader_provider() {
    let h = Harness::new().await;
    let base = |goal: &str, repo: &TempRepo| NewLeaderOrchestration {
        goal: goal.to_owned(),
        repo_path: repo.path().display().to_string(),
        leader_provider: None,
        leader_model: None,
        model: None,
        concurrency: None,
        allowed_commands: Vec::new(),
        bypass_permissions: false,
        allow_git_remotes: false,
        confirm_dirty: false,
        leader_config: crate::adapter::ConfigSource::Isolated,
        workers_config: crate::adapter::ConfigSource::Isolated,
    };

    let empty_goal = h
        .orch()
        .create_leader_orchestration(base("  ", &h.repo))
        .await;
    assert!(matches!(
        empty_goal,
        Err(OrchestratorError::InvalidInput(fields)) if fields.iter().any(|f| f.field == "goal")
    ));

    let mut other = base("Do it", &h.repo);
    other.leader_provider = Some("some_other_cli".to_owned());
    assert!(matches!(
        h.orch().create_leader_orchestration(other).await,
        Err(OrchestratorError::Leader(LeaderError::Unavailable(_)))
    ));

    let mut blank_model = base("Do it", &h.repo);
    blank_model.leader_model = Some(" ".to_owned());
    assert!(matches!(
        h.orch().create_leader_orchestration(blank_model).await,
        Err(OrchestratorError::InvalidInput(fields)) if fields.iter().any(|f| f.field == "leader_model")
    ));

    std::fs::write(h.repo.path().join("dirty.txt"), "x").expect("write");
    assert!(matches!(
        h.orch()
            .create_leader_orchestration(base("Do it", &h.repo))
            .await,
        Err(OrchestratorError::DirtyTreeUnconfirmed { .. })
    ));
    // Nothing was created by the refusals.
    assert!(
        read::orchestrations_newest_first(&h.conn)
            .expect("list")
            .is_empty()
    );
    assert!(!h.git_branches().contains("briareu/"));
    h.finish().await;
}

// ---- plans ----------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn a_proposal_is_pending_and_a_second_one_is_refused() {
    let mut h = Harness::new().await;
    let id = h
        .create(leader(vec![
            propose(two_subtasks()),
            call_error(
                "propose_plan",
                json!({"rationale": "again", "subtasks": [{"key": "x", "title": "X", "brief": "x"}]}),
            ),
            end_turn(),
        ]))
        .await;

    let version = h.wait_pending_plan(id).await;
    h.wait_idle_and_settled(id).await;

    assert_eq!(version, 1);
    let plans = read::plan_versions(&h.conn, id).expect("plans");
    assert_eq!(plans.len(), 1);
    assert_eq!(plans[0].status, PlanStatus::Pending);
    assert_eq!(plans[0].author, Party::Leader);
    assert_eq!(plans[0].based_on, None);
    let body = PlanBody::from_json(&plans[0].plan).expect("body");
    assert_eq!(body.subtasks[0].reference, "s1");
    assert_eq!(body.subtasks[1].depends_on, vec!["s1".to_owned()]);
    // No task rows and no phase change before the user approves (rule 13).
    assert!(read::tasks(&h.conn, id).expect("tasks").is_empty());
    assert_eq!(
        h.orchestration(id).phase,
        Some(OrchestrationPhase::Planning)
    );
    let records = h.records(id);
    assert!(records.iter().any(|r| matches!(
        r,
        OrchestratorRecord::PlanProposed {
            version: 1,
            replan: false
        }
    )));
    assert!(records.iter().any(|r| matches!(
        r,
        OrchestratorRecord::ToolRefused { tool, message }
            if tool == "propose_plan" && message.contains("still waiting")
    )));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_invalid_plan_is_refused_with_every_error_and_never_stored() {
    let mut h = Harness::new().await;
    let id = h
        .create(leader(vec![
            call_error(
                "propose_plan",
                json!({"rationale": "x", "subtasks": [
                    {"key": "a", "title": "Same", "brief": "one", "depends_on": ["b"]},
                    {"key": "b", "title": "Same", "brief": "two", "depends_on": ["a"]},
                    {"key": "c", "title": "Other", "brief": "three", "depends_on": ["ghost"]}
                ]}),
            ),
            end_turn(),
        ]))
        .await;

    h.wait_idle_and_settled(id).await;

    assert!(read::plan_versions(&h.conn, id).expect("plans").is_empty());
    assert_eq!(pending_plan(&h.conn, id), None);
    let errors = h
        .records(id)
        .into_iter()
        .find_map(|record| match record {
            OrchestratorRecord::PlanRefused { errors } => Some(errors),
            _ => None,
        })
        .expect("a plan_refused entry");
    let fields: Vec<&str> = errors.iter().map(|e| e.field.as_str()).collect();
    assert!(fields.iter().any(|f| f.contains("title")), "{fields:?}");
    assert!(
        fields.iter().any(|f| f.contains("depends_on")),
        "{fields:?}"
    );
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn approving_writes_the_tasks_the_phase_and_tells_the_leader() {
    let mut h = Harness::new().await;
    let id = h
        .create(leader(vec![
            propose(two_subtasks()),
            end_turn(),
            wait_for("plan_approved"),
            call("get_status", json!({})),
            end_turn(),
        ]))
        .await;
    let version = h.wait_pending_plan(id).await;
    h.wait_idle_and_settled(id).await;

    h.orch()
        .approve_plan(id, version, None)
        .await
        .expect("approved");
    h.wait("the notice to be settled", move |conn| {
        read::inbox(conn, id)
            .expect("inbox")
            .iter()
            .any(|row| row.kind == "plan_approved" && row.settled_at.is_some())
    })
    .await;

    let row = h.orchestration(id);
    assert_eq!(row.phase, Some(OrchestrationPhase::Running));
    assert_eq!(row.current_plan_version, Some(1));
    assert_eq!(row.pending_plan_version, None);
    let tasks = read::tasks(&h.conn, id).expect("tasks");
    assert_eq!(tasks.len(), 2);
    assert_eq!(tasks[0].reference.as_deref(), Some("s1"));
    assert_eq!(tasks[0].slug, "add-model");
    assert_eq!(tasks[0].added_in_version, Some(1));
    assert_eq!(tasks[1].depends_on, vec![tasks[0].id]);
    assert_eq!(
        read::plan_versions(&h.conn, id).expect("plans")[0].status,
        PlanStatus::Approved
    );
    // Dispatch started the first subtask only (its brief is no scenario, so it fails at once);
    // the second depends on it.
    let workers = read::workers_of(&h.conn, id).expect("workers");
    assert!(
        workers
            .iter()
            .filter(|w| w.role == WorkerRole::Worker)
            .all(|w| w.task_id == Some(tasks[0].id))
    );
    // The leader was told, in order, and every row has its entry.
    let texts = leader_input_texts(&h.records(id));
    assert_eq!(texts.len(), 1);
    assert!(
        texts[0].starts_with("[briareu plan_approved #1]"),
        "{}",
        texts[0]
    );
    assert!(
        h.echoed_input(id)
            .iter()
            .any(|l| l.contains("plan_approved"))
    );
    let inbox = h.inbox(id);
    assert_eq!(inbox.len(), 1);
    assert!(inbox[0].delivered_at.is_some() && inbox[0].delivered_run == Some(1));
    assert!(
        h.records(id)
            .iter()
            .any(|r| matches!(r, OrchestratorRecord::PlanApproved { version: 1, .. }))
    );
    assert!(h.records(id).iter().any(|r| matches!(
        r,
        OrchestratorRecord::StageChanged { phase } if phase == "running"
    )));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn approving_with_edits_stores_two_versions_with_their_authors() {
    let mut h = Harness::new().await;
    let id = h
        .create(leader(vec![propose(two_subtasks()), end_turn()]))
        .await;
    let version = h.wait_pending_plan(id).await;
    h.wait_idle_and_settled(id).await;

    let edited = PlanInput {
        subtasks: vec![
            subtask_input("s1", "Add the model", &[]),
            subtask_input("docs", "Write docs", &["s1"]),
        ],
    };
    h.orch()
        .approve_plan(id, version, Some(edited))
        .await
        .expect("approved with edits");

    let plans = read::plan_versions(&h.conn, id).expect("plans");
    assert_eq!(plans.len(), 2);
    assert_eq!(plans[0].status, PlanStatus::Edited);
    assert_eq!(plans[1].author, Party::User);
    assert_eq!(plans[1].status, PlanStatus::Approved);
    assert_eq!(plans[1].edits_version, Some(1));
    assert_eq!(plans[1].rationale, "");
    let row = h.orchestration(id);
    assert_eq!(row.current_plan_version, Some(2));
    let tasks = read::tasks(&h.conn, id).expect("tasks");
    assert_eq!(
        tasks.iter().map(|t| t.title.as_str()).collect::<Vec<_>>(),
        vec!["Add the model", "Write docs"]
    );
    // "docs" is a new key: it got the next ref, the existing one kept its own.
    assert_eq!(tasks[0].reference.as_deref(), Some("s1"));
    assert_eq!(tasks[1].reference.as_deref(), Some("s3"));
    let records = h.records(id);
    assert!(records.iter().any(|r| matches!(
        r,
        OrchestratorRecord::PlanEdited {
            version: 2,
            from_version: 1
        }
    )));
    let notice = h.inbox(id).pop().expect("a notice");
    let LeaderNotice::PlanApproved {
        edited_by_user,
        version,
        ..
    } = LeaderNotice::from_json(&notice.body).expect("notice")
    else {
        panic!("a plan_approved notice");
    };
    assert!(edited_by_user);
    assert_eq!(version, 2);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn rejecting_delivers_the_feedback_and_the_leader_proposes_again() {
    let mut h = Harness::new().await;
    let id = h
        .create(leader(vec![
            propose(two_subtasks()),
            end_turn(),
            wait_for("plan_rejected"),
            propose(json!([{"key": "only", "title": "Do all", "brief": "Everything."}])),
            end_turn(),
        ]))
        .await;
    let first = h.wait_pending_plan(id).await;
    h.wait_idle_and_settled(id).await;

    h.orch()
        .reject_plan(id, first, "Too many steps, merge them.".to_owned())
        .await
        .expect("rejected");
    h.wait("version 2 to be pending", move |conn| {
        pending_plan(conn, id) == Some(2)
    })
    .await;

    let plans = read::plan_versions(&h.conn, id).expect("plans");
    assert_eq!(plans[0].status, PlanStatus::Rejected);
    assert_eq!(
        plans[0].feedback.as_deref(),
        Some("Too many steps, merge them.")
    );
    assert_eq!(plans[1].status, PlanStatus::Pending);
    let texts = leader_input_texts(&h.records(id));
    assert!(texts[0].contains("plan_rejected"));
    assert!(texts[0].contains("Too many steps, merge them."));
    assert!(
        h.records(id)
            .iter()
            .any(|r| matches!(r, OrchestratorRecord::PlanRejected { version: 1, .. }))
    );
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn plan_decisions_refuse_a_stale_version_an_empty_plan_and_no_feedback() {
    let mut h = Harness::new().await;
    let id = h
        .create(leader(vec![
            call(
                "propose_plan",
                json!({"rationale": "nothing to do yet", "subtasks": []}),
            ),
            end_turn(),
        ]))
        .await;
    let version = h.wait_pending_plan(id).await;
    h.wait_idle_and_settled(id).await;

    let stale = h.orch().approve_plan(id, 7, None).await;
    assert!(matches!(
        stale,
        Err(OrchestratorError::Leader(LeaderError::PlanNotPending(7)))
    ));
    let empty = h.orch().approve_plan(id, version, None).await;
    assert!(matches!(
        empty,
        Err(OrchestratorError::Leader(LeaderError::InvalidPlan(fields))) if fields[0].field == "subtasks"
    ));
    let no_feedback = h.orch().reject_plan(id, version, "  ".to_owned()).await;
    assert!(matches!(
        no_feedback,
        Err(OrchestratorError::Leader(LeaderError::InvalidInput(_)))
    ));
    // Still pending, nothing written by the refusals.
    assert_eq!(pending_plan(&h.conn, id), Some(1));
    assert!(read::tasks(&h.conn, id).expect("tasks").is_empty());
    h.finish().await;
}

// ---- questions ------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn ask_user_before_any_plan_and_the_answer_comes_back_as_a_notice() {
    let mut h = Harness::new().await;
    let id = h
        .create(leader(vec![
            call(
                "ask_user",
                json!({"question": "Which database?", "context": "The plan depends on it.", "suggestion": "Postgres, it is already in the stack."}),
            ),
            end_turn(),
            wait_for("user_answer"),
            end_turn(),
        ]))
        .await;
    h.wait("the question", move |conn| {
        !read::questions(conn, id).expect("questions").is_empty()
    })
    .await;
    h.wait_idle_and_settled(id).await;

    let question = read::questions(&h.conn, id).expect("questions").remove(0);
    assert_eq!(question.reference, "q1");
    assert_eq!(question.addressed_to, Party::User);
    assert_eq!(question.state, QuestionState::Open);
    assert_eq!(question.context.as_deref(), Some("The plan depends on it."));
    assert_eq!(
        question.suggestion.as_deref(),
        Some("Postgres, it is already in the stack.")
    );
    assert!(question.tool_use_id.is_some());
    assert_eq!(question.asked_by_worker_id, h.leader(id).id);

    h.orch()
        .answer_question(id, "q1".to_owned(), "Postgres.".to_owned())
        .await
        .expect("answered");
    h.wait("the answer to be settled", move |conn| {
        read::inbox(conn, id)
            .expect("inbox")
            .iter()
            .any(|row| row.kind == "user_answer" && row.settled_at.is_some())
    })
    .await;

    let question = read::questions(&h.conn, id).expect("questions").remove(0);
    assert_eq!(question.state, QuestionState::Answered);
    assert_eq!(question.answer.as_deref(), Some("Postgres."));
    assert_eq!(question.answered_by, Some(Party::User));
    let texts = leader_input_texts(&h.records(id));
    assert!(texts[0].contains("Which database?") && texts[0].contains("Postgres."));
    let again = h
        .orch()
        .answer_question(id, "q1".to_owned(), "Again".to_owned())
        .await;
    assert!(matches!(
        again,
        Err(OrchestratorError::Leader(LeaderError::QuestionNotOpen(_)))
    ));
    let unknown = h
        .orch()
        .answer_question(id, "q9".to_owned(), "x".to_owned())
        .await;
    assert!(matches!(
        unknown,
        Err(OrchestratorError::Leader(LeaderError::QuestionNotFound(_)))
    ));
    h.finish().await;
}

// ---- messages and the inbox -----------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn a_message_to_an_idle_leader_is_delivered_at_once_and_settled_on_result() {
    let mut h = Harness::new().await;
    let id = h
        .create(leader(vec![
            end_turn(),
            wait_for("user_message"),
            end_turn(),
        ]))
        .await;
    h.wait_idle_and_settled(id).await;

    h.orch()
        .send_leader_message(id, "Do not touch the database layer.".to_owned())
        .await
        .expect("sent");
    h.wait("the message to be settled", move |conn| {
        read::inbox(conn, id)
            .expect("inbox")
            .iter()
            .any(|row| row.settled_at.is_some())
    })
    .await;

    let inbox = h.inbox(id);
    assert_eq!(inbox[0].kind, "user_message");
    assert!(inbox[0].delivered_at.is_some());
    assert!(inbox[0].settled_at >= inbox[0].delivered_at);
    let records = h.records(id);
    assert!(records.iter().any(|r| matches!(
        r,
        OrchestratorRecord::MessageReceived { text, .. } if text == "Do not touch the database layer."
    )));
    assert!(
        records
            .iter()
            .any(|r| matches!(r, OrchestratorRecord::InboxSettled { .. }))
    );
    assert!(leader_input_texts(&records)[0].contains("Do not touch the database layer."));
    assert!(
        h.echoed_input(id)
            .iter()
            .any(|l| l.contains("Do not touch"))
    );
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn messages_reach_a_leader_in_the_middle_of_a_turn_in_order_and_stay_unsettled() {
    let mut h = Harness::new().await;
    // The turn never ends: no `result` line, so nothing settles.
    let id = h
        .create(leader(vec![
            json!({"say": {"text": "thinking"}}),
            json!("hang"),
        ]))
        .await;
    h.wait_leader(id, WorkerState::Running).await;

    for text in ["first", "second", "third"] {
        h.orch()
            .send_leader_message(id, text.to_owned())
            .await
            .expect("sent");
    }

    let inbox = h.inbox(id);
    assert_eq!(inbox.len(), 3);
    assert_eq!(
        inbox.iter().map(|r| r.seq).collect::<Vec<_>>(),
        vec![1, 2, 3]
    );
    assert!(
        inbox
            .iter()
            .all(|r| r.delivered_at.is_some() && r.settled_at.is_none())
    );
    let texts = leader_input_texts(&h.records(id));
    assert_eq!(texts.len(), 3);
    assert!(
        texts[0].contains("first") && texts[1].contains("second") && texts[2].contains("third")
    );
    assert!(texts[0].starts_with("[briareu user_message #1]"));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn messages_are_refused_when_empty_or_after_the_end() {
    let mut h = Harness::new().await;
    let id = h.create(leader(vec![end_turn()])).await;
    h.wait_idle_and_settled(id).await;

    assert!(matches!(
        h.orch().send_leader_message(id, "  ".to_owned()).await,
        Err(OrchestratorError::Leader(LeaderError::InvalidInput(_)))
    ));
    assert!(h.inbox(id).is_empty());
    h.orch().cancel_orchestration(id).await.expect("cancelled");
    assert!(matches!(
        h.orch().send_leader_message(id, "late".to_owned()).await,
        Err(OrchestratorError::Leader(LeaderError::Terminal(
            "cancelled"
        )))
    ));
    h.finish().await;
}

// ---- crash, restart, dormant, interrupted ---------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn a_crashed_leader_is_restarted_with_resume_and_a_restarted_notice() {
    let mut h = Harness::new().await;
    let state = h.state_dir();
    let id = h
        .create(resumable(
            &state,
            vec![end_turn(), json!({"exit": {"code": 1}})],
            vec![wait_for("restarted"), end_turn()],
        ))
        .await;
    h.wait_leader(id, WorkerState::Failed).await;
    let failed = h.leader(id);
    assert_eq!(
        failed.failure.as_ref().map(|f| f.reason),
        Some(WorkerFailureReason::ExitNonzero)
    );
    assert_eq!(failed.session_id.as_deref(), Some("leader-session"));

    // A message sent while the leader is stopped waits (rule 28a).
    h.orch()
        .send_leader_message(id, "Please hurry.".to_owned())
        .await
        .expect("queued");
    assert!(h.inbox(id)[0].delivered_at.is_none());

    h.orch().restart_leader(id).await.expect("restarted");
    h.wait("the message to be settled", move |conn| {
        read::inbox(conn, id)
            .expect("inbox")
            .iter()
            .any(|r| r.kind == "user_message" && r.settled_at.is_some())
    })
    .await;
    h.wait_idle_and_settled(id).await;

    let leader = h.leader(id);
    assert_eq!(leader.attempt, 2);
    assert_eq!(leader.session_id.as_deref(), Some("leader-session"));
    let texts = leader_input_texts(&h.records(id));
    assert!(
        texts[0].starts_with("[briareu restarted #2]"),
        "{}",
        texts[0]
    );
    assert!(texts[0].contains("exited with code 1"), "{}", texts[0]);
    assert!(texts[1].contains("Please hurry."), "{}", texts[1]);
    // The relaunch used --resume with the stored session.
    let args = h.log(id).into_iter().find_map(|e| match e.body {
        EntryBody::Runner {
            record: RunnerRecord::Spawned { args, .. },
        } if args.iter().any(|a| a.starts_with("--resume=")) => Some(args),
        _ => None,
    });
    assert!(
        args.expect("a resumed spawn")
            .contains(&"--resume=leader-session".to_owned())
    );
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn rows_written_but_never_settled_are_sent_again_after_a_restart() {
    let mut h = Harness::new().await;
    let state = h.state_dir();
    let id = h
        .create(resumable(
            &state,
            // Reads the message, then dies before ending the turn.
            vec![
                end_turn(),
                wait_for("user_message"),
                json!({"exit": {"code": 1}}),
            ],
            vec![wait_for("re-sent"), end_turn()],
        ))
        .await;
    h.wait_idle_and_settled(id).await;
    h.orch()
        .send_leader_message(id, "Remember the changelog.".to_owned())
        .await
        .expect("sent");
    h.wait_leader(id, WorkerState::Failed).await;
    let row = h.inbox(id).remove(0);
    assert!(row.delivered_at.is_some() && row.settled_at.is_none());

    h.orch().restart_leader(id).await.expect("restarted");
    h.wait_idle_and_settled(id).await;

    let texts = leader_input_texts(&h.records(id));
    assert_eq!(texts.len(), 3, "{texts:?}");
    assert!(texts[1].contains("restarted"));
    assert!(
        texts[2].starts_with("[briareu user_message #1 re-sent]"),
        "{}",
        texts[2]
    );
    assert!(texts[2].contains("Remember the changelog."));
    let row = h.inbox(id).remove(0);
    assert_eq!(row.delivered_run, Some(2));
    assert!(row.settled_at.is_some());
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_error_result_fails_the_leader_and_it_can_be_restarted() {
    let mut h = Harness::new().await;
    let state = h.state_dir();
    let id = h
        .create(resumable(
            &state,
            vec![json!({"end_turn": {"is_error": true}})],
            vec![wait_for("restarted"), end_turn()],
        ))
        .await;
    h.wait_leader(id, WorkerState::Failed).await;
    assert_eq!(
        h.leader(id).failure.map(|f| f.reason),
        Some(WorkerFailureReason::ResultError)
    );
    // The orchestration is not over: only the leader stopped (rule 37).
    assert_eq!(
        h.orchestration(id).phase,
        Some(OrchestrationPhase::Planning)
    );

    h.orch().restart_leader(id).await.expect("restarted");
    h.wait_leader(id, WorkerState::Idle).await;
    h.finish().await;
}

/// Found in the real run (step 14): after a restart that failed because the agent CLI was
/// missing, the notice of the next restart must name that last cause, not the first one.
#[tokio::test(flavor = "multi_thread")]
async fn the_restarted_notice_names_the_last_failure_after_failed_restarts() {
    let mut h = Harness::new().await;
    let state = h.state_dir();
    let id = h
        .create(resumable(
            &state,
            vec![json!({"end_turn": {"is_error": true}})],
            vec![wait_for("restarted"), end_turn()],
        ))
        .await;
    h.wait_leader(id, WorkerState::Failed).await;

    // The agent program disappears: two restarts fail to start it.
    let wrapper = h.data.path().join("fake-leader.sh");
    let hidden = h.data.path().join("fake-leader.hidden");
    std::fs::rename(&wrapper, &hidden).expect("hide the program");
    for _ in 0..2 {
        h.orch()
            .restart_leader(id)
            .await
            .expect("restart is accepted");
        h.wait("the leader to fail to start", move |conn| {
            let leader = leader_of(conn, id);
            leader.state == WorkerState::Failed
                && leader.failure.as_ref().map(|f| f.reason)
                    == Some(WorkerFailureReason::CliNotFound)
        })
        .await;
    }

    std::fs::rename(&hidden, &wrapper).expect("restore the program");
    h.orch().restart_leader(id).await.expect("restarted");
    h.wait_leader(id, WorkerState::Idle).await;
    let texts = leader_input_texts(&h.records(id));
    let restarted = texts
        .iter()
        .rev()
        .find(|t| t.contains("[briareu restarted"))
        .expect("a restarted notice");
    assert!(
        restarted
            .contains("An earlier attempt to start you failed because the agent CLI was not found"),
        "{restarted}"
    );
    assert!(!restarted.contains("You stopped because"), "{restarted}");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn restart_is_refused_unless_the_leader_is_failed_or_interrupted() {
    let mut h = Harness::new().await;
    let id = h.create(leader(vec![end_turn()])).await;
    h.wait_idle_and_settled(id).await;

    assert!(matches!(
        h.orch().restart_leader(id).await,
        Err(OrchestratorError::Leader(LeaderError::CannotRestart(_)))
    ));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn restart_is_refused_when_the_orchestration_branch_was_changed() {
    let mut h = Harness::new().await;
    let id = h
        .create(leader(vec![end_turn(), json!({"exit": {"code": 1}})]))
        .await;
    h.wait_leader(id, WorkerState::Failed).await;
    let branch = h.orchestration(id).orchestration_branch.expect("branch");
    h.repo.git(&[
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@localhost",
        "commit",
        "--allow-empty",
        "-q",
        "-m",
        "moved",
        "--no-verify",
    ]);
    h.repo
        .git(&["update-ref", &format!("refs/heads/{branch}"), "main"]);

    let refused = h.orch().restart_leader(id).await;
    assert!(matches!(
        refused,
        Err(OrchestratorError::Leader(
            LeaderError::OrchestrationBranchChanged(_)
        ))
    ));
    assert_eq!(h.leader(id).state, WorkerState::Failed);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_idle_leader_goes_dormant_on_shutdown_and_wakes_on_the_next_notice() {
    let mut h = Harness::new().await;
    let state = h.state_dir();
    let id = h
        .create(resumable(
            &state,
            vec![propose(two_subtasks()), end_turn()],
            vec![wait_for("plan_approved"), end_turn()],
        ))
        .await;
    let version = h.wait_pending_plan(id).await;
    h.wait_idle_and_settled(id).await;

    h.reopen().await;
    assert_eq!(h.leader(id).state, WorkerState::Dormant);
    assert!(h.orch().recovery().interrupted.is_empty());
    // Nothing started on its own: the plan still waits.
    assert_eq!(pending_plan(&h.conn, id), Some(version));
    assert!(h.orch().inner.registry().commands_of(id).is_none());

    h.orch()
        .approve_plan(id, version, None)
        .await
        .expect("approved");
    h.wait_idle_and_settled(id).await;

    let leader = h.leader(id);
    assert_eq!(leader.attempt, 2);
    let texts = leader_input_texts(&h.records(id));
    assert!(
        texts[0].starts_with("[briareu plan_approved #1]"),
        "{texts:?}"
    );
    assert_eq!(h.orchestration(id).current_plan_version, Some(1));
    assert_eq!(read::tasks(&h.conn, id).expect("tasks").len(), 2);
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_leader_in_the_middle_of_a_turn_is_interrupted_on_shutdown_and_resumes() {
    let mut h = Harness::new().await;
    let state = h.state_dir();
    let id = h
        .create(resumable(
            &state,
            vec![json!({"say": {"text": "working"}}), json!("hang")],
            vec![wait_for("restarted"), end_turn()],
        ))
        .await;
    h.wait_leader(id, WorkerState::Running).await;
    h.wait("the session id", move |conn| {
        leader_of(conn, id).session_id.is_some()
    })
    .await;

    h.reopen().await;
    assert_eq!(h.leader(id).state, WorkerState::Interrupted);

    h.orch().restart_leader(id).await.expect("resumed");
    h.wait_leader(id, WorkerState::Idle).await;
    let texts = leader_input_texts(&h.records(id));
    assert!(texts[0].starts_with("[briareu restarted #1]"), "{texts:?}");
    assert!(texts[0].contains("closed"), "{texts:?}");
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn resuming_lists_the_subtasks_whose_workers_were_interrupted() {
    let mut h = Harness::new().await;
    let state = h.state_dir();
    let id = h
        .create(resumable(
            &state,
            vec![
                propose(two_subtasks()),
                end_turn(),
                wait_for("plan_approved"),
                end_turn(),
            ],
            vec![wait_for("restarted"), end_turn()],
        ))
        .await;
    let version = h.wait_pending_plan(id).await;
    h.wait_idle_and_settled(id).await;
    h.orch()
        .approve_plan(id, version, None)
        .await
        .expect("approved");
    h.wait("the first worker to run", move |conn| {
        read::workers_of(conn, id)
            .expect("workers")
            .iter()
            .any(|w| w.role == WorkerRole::Worker && w.state == WorkerState::Running)
    })
    .await;
    h.wait_idle_and_settled(id).await;

    // The app closes: the worker and the leader are interrupted.
    h.reopen().await;
    assert_eq!(h.leader(id).state, WorkerState::Interrupted);
    h.orch().restart_leader(id).await.expect("resumed");
    h.wait_idle_and_settled(id).await;
    let texts = leader_input_texts(&h.records(id));
    let restarted = texts
        .iter()
        .find(|t| t.contains("restarted"))
        .expect("restarted");
    assert!(restarted.contains("s1"), "{restarted}");
    assert!(restarted.contains("Add model"), "{restarted}");
    // Nothing started on its own (rule 38): only the interrupted attempt exists.
    let workers = read::workers_of(&h.conn, id).expect("workers");
    assert_eq!(workers.len(), 2);
    assert_eq!(workers[1].state, WorkerState::Interrupted);
    h.finish().await;
}

// ---- cancel, repository ---------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn cancelling_stops_the_leader_closes_questions_and_keeps_the_branch() {
    let mut h = Harness::new().await;
    let id = h
        .create(leader(vec![
            propose(two_subtasks()),
            call("ask_user", json!({"question": "Which database?"})),
            end_turn(),
        ]))
        .await;
    h.wait_pending_plan(id).await;
    h.wait_idle_and_settled(id).await;
    let row = h.orchestration(id);
    let branch = row.orchestration_branch.clone().expect("branch");
    let worktree = PathBuf::from(row.orchestration_worktree.expect("worktree"));

    h.orch().cancel_orchestration(id).await.expect("cancelled");
    h.wait_leader(id, WorkerState::Cancelled).await;

    let row = h.orchestration(id);
    assert_eq!(row.phase, Some(OrchestrationPhase::Cancelled));
    assert!(row.finished_at.is_some());
    assert_eq!(row.pending_plan_version, None);
    assert_eq!(
        read::plan_versions(&h.conn, id).expect("plans")[0].status,
        PlanStatus::Superseded
    );
    let question = read::questions(&h.conn, id).expect("questions").remove(0);
    assert_eq!(question.state, QuestionState::Closed);
    assert_eq!(
        question.close_reason.as_deref(),
        Some("orchestration_ended")
    );
    let leader = h.leader(id);
    assert_eq!(
        leader.cancel_by,
        Some(crate::state::CancelledBy::Orchestration)
    );
    assert!(h.git_branches().contains(&branch));
    assert!(worktree.is_dir());
    // The conductor is gone, the token revoked and its configuration file removed.
    h.wait("the registry to empty", |_| true).await;
    let deadline = Instant::now() + WAIT;
    while h.orch().inner.registry().sizes() != (0, 0, 0) {
        assert!(Instant::now() < deadline, "the conductor did not end");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(mcp_config_files(h.data.path()), 0);
    assert!(matches!(
        h.orch().cancel_orchestration(id).await,
        Err(OrchestratorError::Leader(LeaderError::Terminal(_)))
    ));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_vanished_repository_stops_the_leader() {
    let mut h = Harness::new().await;
    let id = h.create(leader(vec![end_turn()])).await;
    h.wait_idle_and_settled(id).await;

    std::fs::remove_dir_all(h.repo.path().join(".git")).expect("remove .git");
    h.wait_leader(id, WorkerState::Failed).await;

    assert_eq!(
        h.leader(id).failure.map(|f| f.reason),
        Some(WorkerFailureReason::RepoMissing)
    );
    assert!(matches!(
        h.orch().restart_leader(id).await,
        Err(OrchestratorError::Leader(LeaderError::RepoMissing))
    ));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn commands_for_unknown_or_manual_orchestrations_are_refused() {
    let h = Harness::new().await;
    assert!(matches!(
        h.orch().cancel_orchestration(OrchestrationId::new()).await,
        Err(OrchestratorError::Leader(LeaderError::NotFound(_)))
    ));
    let manual = h
        .orch()
        .create(crate::orchestrator::NewOrchestration {
            goal: "manual".to_owned(),
            repo_path: h.repo.path().display().to_string(),
            tasks: vec![crate::orchestrator::NewTask {
                title: "one".to_owned(),
                brief: json!({"hang": true}).to_string(),
            }],
            concurrency: Some(1),
            model: None,
            allowed_commands: Vec::new(),
            bypass_permissions: false,
            allow_git_remotes: false,
            confirm_dirty: false,
            workers_config: crate::adapter::ConfigSource::Isolated,
        })
        .await
        .expect("manual orchestration");
    assert!(matches!(
        h.orch()
            .send_leader_message(manual.orchestration.id, "hi".to_owned())
            .await,
        Err(OrchestratorError::Leader(
            LeaderError::NotLeaderOrchestration(_)
        ))
    ));
    h.finish().await;
}

mod config;
mod review;
mod workers;

// ---- the guard and the repository check in a leader orchestration (apply feature, task 11) ---

#[tokio::test(flavor = "multi_thread")]
async fn a_leader_orchestration_denies_a_push_and_reports_a_ref_the_worker_wrote() {
    let mut h = Harness::new().await;
    let scenario = json!({ "steps": [
        { "bash": { "command": "git push origin main", "description": "push" } },
        { "bash": {
            "command": "git rev-parse HEAD > \"$(git rev-parse --git-common-dir)/refs/heads/brandnew\"",
            "description": "write a ref by hand",
        } },
        { "say": { "text": "done" } },
        end_turn(),
    ]});
    let subtasks = json!([workers::sub("a", "Push", &scenario, &[])]);
    let id = h
        .create(workers::planning(subtasks, vec![end_turn()]))
        .await;
    workers::approve_pending(&mut h, id).await;

    h.wait("the repository notice", move |conn| {
        !read::notices(conn, id).expect("notices").is_empty()
    })
    .await;
    h.wait("the worker to end", move |conn| {
        workers::latest(conn, id, "s1")
            .is_some_and(|w| w.state.is_final(crate::state::WorkerRole::Worker))
    })
    .await;

    let worker = workers::latest(&h.conn, id, "s1").expect("s1");
    assert_eq!(worker.state, WorkerState::Succeeded);
    let in_worker_log: Vec<OrchestratorRecord> = h
        .log(id)
        .into_iter()
        .filter(|entry| entry.worker_id == worker.id)
        .filter_map(|entry| match entry.body {
            EntryBody::Orchestrator { record } => Some(record),
            _ => None,
        })
        .collect();
    assert!(
        in_worker_log.iter().any(|record| matches!(
            record,
            OrchestratorRecord::GitCommandRefused {
                reach: crate::log::GitReach::Remote { .. },
                ..
            }
        )),
        "{in_worker_log:?}"
    );
    let notices = read::notices(&h.conn, id).expect("notices");
    let [notice] = notices.as_slice() else {
        panic!("one notice expected: {notices:?}");
    };
    assert_eq!(
        notice.kind,
        crate::store::rows::NoticeKind::RepositoryChanged
    );
    assert_eq!(notice.worker_id, worker.id);
    assert_eq!(notice.body.refs.len(), 1, "{:?}", notice.body);
    assert_eq!(notice.body.refs[0].name, "refs/heads/brandnew");
    assert!(
        in_worker_log
            .iter()
            .any(|record| matches!(record, OrchestratorRecord::RepositoryChanged { .. }))
    );
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_leader_worker_whose_call_skips_the_hook_fails_with_guard_bypassed() {
    let mut h = Harness::new().await;
    let scenario = json!({ "steps": [
        { "bash": { "command": "echo unseen", "skip_hooks": true } },
        end_turn(),
    ]});
    let subtasks = json!([workers::sub("a", "Skip", &scenario, &[])]);
    let id = h
        .create(workers::planning(subtasks, vec![end_turn()]))
        .await;
    workers::approve_pending(&mut h, id).await;

    h.wait("the worker to fail", move |conn| {
        workers::latest(conn, id, "s1").is_some_and(|w| w.state == WorkerState::Failed)
    })
    .await;

    let worker = workers::latest(&h.conn, id, "s1").expect("s1");
    assert!(h.log(id).iter().any(|entry| entry.worker_id == worker.id
        && matches!(
            &entry.body,
            EntryBody::Orchestrator {
                record: OrchestratorRecord::GuardBypassed { .. }
            }
        )));
    h.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_leader_orchestration_stores_the_remotes_opt_in_and_refuses_bypass_without_the_sandbox() {
    let h = Harness::new_with(|config| {
        config.sandbox_support = Some(crate::orchestrator::sandbox::SandboxSupport::Missing {
            packages: vec!["bwrap".into()],
        });
    })
    .await;
    let scenario = json!({"steps": []});
    let refused = h
        .orch()
        .create_leader_orchestration(NewLeaderOrchestration {
            goal: format!("Goal.\n```fake-agent-scenario\n{scenario}\n```"),
            repo_path: h.repo.path().display().to_string(),
            leader_provider: None,
            leader_model: None,
            model: None,
            concurrency: None,
            allowed_commands: Vec::new(),
            bypass_permissions: true,
            allow_git_remotes: false,
            confirm_dirty: false,
            leader_config: crate::adapter::ConfigSource::Isolated,
            workers_config: crate::adapter::ConfigSource::Isolated,
        })
        .await
        .expect_err("refused");
    assert!(matches!(
        refused,
        OrchestratorError::BypassUnavailable { .. }
    ));
    let id = h
        .create_with(scenario, |input| input.allow_git_remotes = true)
        .await;
    let stored: bool = h
        .conn
        .query_row(
            "SELECT allow_git_remotes FROM orchestrations WHERE id = ?1",
            [id],
            |row| row.get(0),
        )
        .expect("stored");
    assert!(stored);
    h.finish().await;
}

// ---- the first commit in a leader orchestration (spec 17.2, 17.6) ---------------------------

#[tokio::test(flavor = "multi_thread")]
async fn a_leader_orchestration_claims_the_first_commit_note_and_the_next_does_not() {
    use crate::orchestrator::FirstCommitOffer;
    use crate::orchestrator::first_commit::FirstCommitResult;
    use crate::orchestrator::tests::first_commit_ops::{World, request};

    let world = World::new();
    let h = Harness::new().await;
    h.orch()
        .use_first_commit_config(world.config(h.data.path()));
    let folder = world.folder("plain").canonicalize().expect("canonical");
    std::fs::write(folder.join("README.md"), "# plain\n").expect("file");
    let input = |scenario: Value| NewLeaderOrchestration {
        goal: format!("Build the thing.\n```fake-agent-scenario\n{scenario}\n```"),
        repo_path: folder.display().to_string(),
        leader_provider: None,
        leader_model: None,
        model: None,
        concurrency: Some(2),
        allowed_commands: Vec::new(),
        bypass_permissions: false,
        allow_git_remotes: false,
        confirm_dirty: false,
        leader_config: crate::adapter::ConfigSource::Isolated,
        workers_config: crate::adapter::ConfigSource::Isolated,
    };

    // Before the first commit the creation is refused with the offer.
    match h
        .orch()
        .create_leader_orchestration(input(leader(vec![end_turn()])))
        .await
    {
        Err(OrchestratorError::RepoNotGit { offer, .. }) => assert_eq!(
            offer,
            Some(FirstCommitOffer::Offered {
                folder: folder.clone(),
                init: true
            })
        ),
        other => panic!("{:?}", other.map(|_| ())),
    }
    assert_eq!(read::max_event_id(&h.conn).expect("cursor"), 0);

    let previewed = h
        .orch()
        .preview_first_commit(&folder)
        .await
        .expect("preview");
    let FirstCommitResult::Committed(made) = h
        .orch()
        .make_first_commit(request(&folder, &previewed.preview.token))
        .await
        .expect("commit")
    else {
        panic!("expected a commit");
    };

    let first = h
        .orch()
        .create_leader_orchestration(input(leader(vec![end_turn()])))
        .await
        .expect("created")
        .orchestration
        .id;
    let note = read::first_commit_of(&h.conn, first)
        .expect("query")
        .expect("the note is claimed");
    assert_eq!(note.commit_id, made.commit);
    assert_eq!(note.orchestration_id, Some(first));

    let second = h
        .orch()
        .create_leader_orchestration(input(leader(vec![end_turn()])))
        .await
        .expect("created")
        .orchestration
        .id;
    assert!(
        read::first_commit_of(&h.conn, second)
            .expect("query")
            .is_none()
    );
    h.finish().await;
}
