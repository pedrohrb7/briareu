//! End to end: the real `briareu lead` and `briareu resume` drive scripted fake agents in
//! real temporary git repositories. The leader and the workers are `briareu-fake-agent`
//! scenarios; nothing here calls the real CLI.
#![cfg(unix)]

#[path = "../../briareu-core/tests/support/mod.rs"]
mod support;

mod cli_support;

use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use briareu_core::api::{
    ApiResponse, CheckState, CheckView, OrchestrationId, OrchestrationStage, OrchestrationSummary,
    PlanVersionView, QuestionView, ReviewSummaryView, StreamMessage, SubtaskStatus, SubtaskView,
    TaskId, WorkerRole, WorkerState, WorkerView,
};
use cli_support::{Env, WAIT, assert_exit, assert_success, output, text};
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use serde_json::{Value, json};
use support::fake_agent::fake_agent;

// ---- scenario helpers (the same shapes the core's API tests use) -------------------------------

fn call(tool: &str, arguments: Value) -> Value {
    json!({"call": {"tool": tool, "arguments": arguments}})
}

fn end_turn() -> Value {
    json!({"end_turn": {}})
}

fn wait_for(text: &str) -> Value {
    json!({"wait": {"contains": text}})
}

/// A leader that waits for its first message, then runs `steps`.
fn leader_steps(steps: Vec<Value>) -> Vec<Value> {
    let mut all = vec![json!({"wait": {"contains": ""}})];
    all.extend(steps);
    all
}

fn leader(steps: Vec<Value>) -> Value {
    json!({ "steps": leader_steps(steps) })
}

/// A subtask of a plan whose worker plays `scenario`.
fn sub(key: &str, title: &str, scenario: &Value, depends_on: &[&str]) -> Value {
    let mut subtask = json!({
        "key": key,
        "title": title,
        "brief": format!("```fake-agent-scenario\n{scenario}\n```"),
    });
    if !depends_on.is_empty() {
        subtask["depends_on"] = json!(depends_on);
    }
    subtask
}

/// A worker that writes `file`, commits and ends.
fn writes(file: &str, content: &str) -> Value {
    json!({
        "write_files": [{"path": file, "content": content}],
        "commit": true,
        "steps": [{"say": {"text": "done"}}, end_turn()],
    })
}

/// The smallest worker that leaves a change behind: the leftover commit saves the file. The
/// goal of an orchestration is limited to 4000 characters and holds the whole script.
fn tiny(file: &str, content: &str) -> Value {
    json!({"write_files": [{"path": file, "content": content}], "steps": [end_turn()]})
}

fn propose(subtasks: &Value) -> Value {
    call(
        "propose_plan",
        json!({"rationale": "r", "subtasks": subtasks}),
    )
}

/// A program that tells a resumed fake agent where the stored sessions are, and runs it.
fn state_wrapper(dir: &Path) -> PathBuf {
    let state = dir.join("fake-state");
    std::fs::create_dir_all(&state).expect("state dir");
    let path = dir.join("fake-leader.sh");
    let script = format!(
        "#!/bin/sh\nFAKE_AGENT_STATE_DIR='{}' exec '{}' \"$@\"\n",
        state.display(),
        fake_agent().display()
    );
    std::fs::write(&path, script).expect("wrapper");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    path
}

impl Env {
    /// Writes the leader orchestration file; the leader plays `scenario`.
    fn lead_file(&self, scenario: &Value, extra: &Value) -> PathBuf {
        let mut body = json!({
            "goal": format!("Build the thing.\n```fake-agent-scenario\n{scenario}\n```"),
            "repo_path": self.repo.path().display().to_string(),
            "leader": {"provider": "claude_code"},
            "concurrency": 2,
        });
        if let (Some(body), Some(extra)) = (body.as_object_mut(), extra.as_object()) {
            body.extend(extra.clone());
        }
        let path = self.files.path().join("lead.json");
        std::fs::write(&path, body.to_string()).expect("lead file");
        path
    }

    fn lead(&self, file: &Path, extra: &[&str]) -> Proc {
        let mut command = self.briareu(&["lead", &file.display().to_string()]);
        command
            .args(extra)
            .arg("--claude-program")
            .arg(fake_agent());
        Proc::start(command)
    }

    fn lead_with_program(&self, file: &Path, extra: &[&str], program: &Path) -> Proc {
        let mut command = self.briareu(&["lead", &file.display().to_string()]);
        command.args(extra).arg("--claude-program").arg(program);
        Proc::start(command)
    }

    fn resume(&self, id: &str, extra: &[&str], program: &Path) -> Proc {
        let mut command = self.briareu(&["resume", id]);
        command.args(extra).arg("--claude-program").arg(program);
        Proc::start(command)
    }
}

// ---- a running briareu process -----------------------------------------------------------------

/// A running `briareu` with its stdin and stdout piped, killed on drop.
struct Proc {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<String>,
    /// Every stdout line read so far.
    seen: Vec<String>,
    stderr: Arc<Mutex<String>>,
    /// Agents started by the orchestration (their pids), killed on drop.
    agents: Vec<u32>,
    /// Reader of stderr, joined once the process exited so no output is read too early.
    stderr_reader: Option<std::thread::JoinHandle<()>>,
}

impl Proc {
    fn start(mut command: std::process::Command) -> Self {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("briareu starts");
        let stdout = child.stdout.take().expect("piped stdout");
        let (sender, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        let stderr = Arc::new(Mutex::new(String::new()));
        let mut pipe = child.stderr.take().expect("piped stderr");
        let sink = Arc::clone(&stderr);
        std::thread::spawn(move || {
            let mut buffer = [0_u8; 4096];
            while let Ok(read) = pipe.read(&mut buffer) {
                if read == 0 {
                    break;
                }
                if let Ok(mut sink) = sink.lock() {
                    sink.push_str(&String::from_utf8_lossy(&buffer[..read]));
                }
            }
        });
        let stdin = child.stdin.take();
        Self {
            child,
            stdin,
            lines,
            seen: Vec::new(),
            stderr,
            agents: Vec::new(),
            stderr_reader: None,
        }
    }

    fn send(&mut self, line: &str) {
        let stdin = self.stdin.as_mut().expect("stdin is open");
        writeln!(stdin, "{line}").expect("write to briareu");
        stdin.flush().expect("flush");
    }

    fn close_stdin(&mut self) {
        self.stdin = None;
    }

    /// The next stdout line, failing after [`WAIT`].
    fn next_line(&mut self) -> String {
        let line = self.lines.recv_timeout(WAIT).unwrap_or_else(|error| {
            panic!("waiting for a line ({error}); so far:\n{}", self.dump())
        });
        self.seen.push(line.clone());
        line
    }

    /// Reads lines until one contains `needle`; returns it.
    fn expect(&mut self, needle: &str) -> String {
        loop {
            let line = self.next_line();
            if line.contains(needle) {
                return line;
            }
        }
    }

    fn dump(&self) -> String {
        format!(
            "stdout:\n{}\nstderr:\n{}",
            self.seen.join("\n"),
            self.stderr()
        )
    }

    fn stderr(&self) -> String {
        self.stderr.lock().map(|s| s.clone()).unwrap_or_default()
    }

    fn signal(&self, signal: Signal) {
        let pid = i32::try_from(self.child.id()).expect("pid fits");
        kill(Pid::from_raw(pid), signal).expect("the signal is sent");
    }

    /// Waits for the process to end and returns its exit code; the rest of stdout is read.
    fn wait_exit(&mut self) -> i32 {
        let deadline = Instant::now() + WAIT;
        let status = loop {
            if let Some(status) = self.child.try_wait().expect("wait works") {
                break status;
            }
            assert!(
                Instant::now() < deadline,
                "briareu did not exit\n{}",
                self.dump()
            );
            std::thread::sleep(Duration::from_millis(25));
        };
        while let Ok(line) = self.lines.recv_timeout(Duration::from_millis(500)) {
            self.seen.push(line);
        }
        if let Some(reader) = self.stderr_reader.take() {
            reader.join().expect("the stderr reader finishes");
        }
        status.code().unwrap_or(-1)
    }

    fn stdout(&self) -> String {
        self.seen.join("\n")
    }
}

impl Drop for Proc {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        for pid in &self.agents {
            if let Ok(raw) = i32::try_from(*pid) {
                // Agents lead their own process group.
                let _ = kill(Pid::from_raw(-raw), Signal::SIGKILL);
                let _ = kill(Pid::from_raw(raw), Signal::SIGKILL);
            }
        }
    }
}

// ---- a --json client ---------------------------------------------------------------------------

/// A `--json` process and the state its stream describes, kept the way a client would.
struct Json {
    proc: Proc,
    id: OrchestrationId,
    summary: OrchestrationSummary,
    workers: HashMap<briareu_core::api::WorkerId, WorkerView>,
    subtasks: HashMap<TaskId, SubtaskView>,
    plans: BTreeMap<u32, PlanVersionView>,
    questions: HashMap<briareu_core::api::QuestionId, QuestionView>,
    checks: HashMap<briareu_core::api::CheckId, CheckView>,
    summaries: HashMap<briareu_core::api::SummaryId, ReviewSummaryView>,
    /// Every status each subtask was ever seen in.
    history: Vec<(String, SubtaskStatus)>,
    responses: Vec<Value>,
    pending_responses: usize,
}

impl Json {
    fn attach(mut proc: Proc) -> Self {
        let first = proc.next_line();
        let value: Value = serde_json::from_str(&first).expect("the first line is JSON");
        let response: ApiResponse =
            serde_json::from_value(value["response"].clone()).expect("an ApiResponse");
        let (ApiResponse::CreateLeaderOrchestration(detail)
        | ApiResponse::GetOrchestration(detail)) = response
        else {
            panic!("unexpected first line: {first}");
        };
        let mut client = Self {
            proc,
            id: detail.summary.id,
            summary: detail.summary.clone(),
            workers: HashMap::new(),
            subtasks: HashMap::new(),
            plans: BTreeMap::new(),
            questions: HashMap::new(),
            checks: HashMap::new(),
            summaries: HashMap::new(),
            history: Vec::new(),
            responses: Vec::new(),
            pending_responses: 0,
        };
        for worker in detail.workers {
            client.workers.insert(worker.id, worker);
        }
        client
    }

    /// Reads one line: a response is kept, a stream message is folded into the state.
    fn pump(&mut self) {
        let line = self.proc.next_line();
        let value: Value = serde_json::from_str(&line)
            .unwrap_or_else(|error| panic!("not JSON ({error}): {line}"));
        if value.get("response").is_some() {
            self.responses.push(value["response"].clone());
            self.pending_responses += 1;
            return;
        }
        let message: StreamMessage = serde_json::from_value(value)
            .unwrap_or_else(|error| panic!("not a StreamMessage ({error}): {line}"));
        let StreamMessage::Batch(batch) = message else {
            return;
        };
        for worker in batch.workers {
            self.workers.insert(worker.id, worker);
        }
        for subtask in batch.subtasks {
            self.history
                .push((subtask.reference.clone(), subtask.status));
            self.subtasks.insert(subtask.id, subtask);
        }
        for plan in batch.plans {
            self.plans.insert(plan.version, plan);
        }
        for question in batch.questions {
            self.questions.insert(question.id, question);
        }
        for check in batch.checks {
            self.checks.insert(check.id, check);
        }
        for summary in batch.summaries {
            self.summaries.insert(summary.id, summary);
        }
        for summary in batch.orchestrations {
            if summary.id == self.id && summary.last_event_id >= self.summary.last_event_id {
                self.summary = summary;
            }
        }
    }

    fn wait_until(&mut self, what: &str, ready: impl Fn(&Self) -> bool) {
        let deadline = Instant::now() + WAIT;
        while !ready(self) {
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {what}\n{}",
                self.proc.dump()
            );
            self.pump();
        }
    }

    /// Sends a request and returns its `{"response": ...}` payload.
    fn request(&mut self, request: &Value) -> Value {
        let before = self.pending_responses;
        self.proc.send(&request.to_string());
        self.wait_until("a response", |client| client.pending_responses > before);
        self.responses.last().cloned().expect("a response")
    }

    fn id_value(&self) -> Value {
        json!(self.id)
    }

    fn pending_plan(&self) -> Option<u32> {
        self.plans
            .values()
            .find(|plan| plan.status == briareu_core::api::PlanStatus::Pending)
            .map(|plan| plan.version)
    }

    fn pending_review(&self) -> Option<&ReviewSummaryView> {
        self.summaries
            .values()
            .find(|s| s.state == briareu_core::api::SummaryState::Pending)
    }

    fn approve_plan(&mut self, version: u32) -> Value {
        let id = self.id_value();
        self.request(&json!({"method": "approve_plan", "params": {"orchestration_id": id, "version": version}}))
    }

    fn subtask(&self, reference: &str) -> Option<&SubtaskView> {
        self.subtasks.values().find(|s| s.reference == reference)
    }
}

fn method_of(response: &Value) -> &str {
    response["method"].as_str().unwrap_or("(error)")
}

// ---- the full flow with --json -----------------------------------------------------------------

fn model_sub() -> Value {
    sub("a", "Model", &tiny("s", "l"), &[])
}

fn api_sub() -> Value {
    sub(
        "b",
        "API",
        &json!({
            "write_files": [{"path": "a", "content": "a"}],
            "steps": [
                {"call": {"tool": "ask_leader", "arguments": {"question": "Which database?"}}},
                end_turn(),
            ],
        }),
        &["a"],
    )
}

fn clashing_sub() -> Value {
    sub("c", "Tests", &tiny("s", "r"), &[])
}

/// The same subtasks addressed by ref, as a replan names them.
fn by_ref(subtask: &Value, reference: &str) -> Value {
    let mut copy = subtask.clone();
    copy["key"] = json!(reference);
    if let Some(keys) = subtask["depends_on"].as_array() {
        copy["depends_on"] = json!(
            keys.iter()
                .map(|key| match key.as_str() {
                    Some("a") => json!("s1"),
                    Some("b") => json!("s2"),
                    Some("c") => json!("s3"),
                    other => json!(other),
                })
                .collect::<Vec<_>>()
        );
    }
    copy
}

fn summary_call(subtasks: &[(&str, &str)], checks: &[&str]) -> Value {
    call(
        "submit_summary",
        json!({
            "subtasks": subtasks
                .iter()
                .map(|(reference, summary)| json!({"subtask": reference, "summary": summary}))
                .collect::<Vec<_>>(),
            "checks": checks,
            "known_issues": "-",
            "verdict": "ready",
            "recommendation": "ok",
        }),
    )
}

/// A wait for a notice kind. Only a prefix of the kind is sent: the goal that carries the whole
/// script is limited to 4000 characters.
fn w(kind: &str) -> Value {
    wait_for(&kind[..kind.len().min(9)])
}

fn full_flow_leader() -> Value {
    let rerun_brief = sub("s3", "Tests", &tiny("o", "t"), &[]);
    let mut rerun = rerun_brief.clone();
    rerun["rerun"] = json!(true);
    let plan_two = |third: &Value| {
        json!([
            by_ref(&model_sub(), "s1"),
            by_ref(&api_sub(), "s2"),
            third.clone()
        ])
    };
    let docs = sub("d", "Docs", &tiny("d", "d"), &[]);
    let mut plan_three = plan_two(&rerun_brief)
        .as_array()
        .cloned()
        .unwrap_or_default();
    plan_three.push(docs);
    leader(vec![
        propose(&json!([model_sub(), api_sub(), clashing_sub()])),
        end_turn(),
        w("plan_approved"),
        end_turn(),
        // s1 and s3 run in parallel and both write shared.txt: the second acceptance conflicts.
        w("worker_succeeded"),
        w("worker_succeeded"),
        call("accept_result", json!({"subtask": "s1"})),
        call("accept_result", json!({"subtask": "s3"})),
        end_turn(),
        // s2 starts after s1 and asks a question that goes on to the user.
        w("worker_question"),
        call(
            "ask_user",
            json!({
                "question": "Postgres or sqlite?",
                "about_question": "q1",
                "suggestion": "sqlite",
            }),
        ),
        end_turn(),
        w("user_answer"),
        call(
            "answer_worker",
            json!({"question": "q1", "answer": "sqlite"}),
        ),
        end_turn(),
        w("worker_succeeded"),
        call("accept_result", json!({"subtask": "s2"})),
        // The conflicting subtask runs again with a brief that does not clash.
        call(
            "propose_plan",
            json!({"rationale": "r", "subtasks": plan_two(&rerun)}),
        ),
        end_turn(),
        w("plan_approved"),
        end_turn(),
        w("worker_succeeded"),
        call("accept_result", json!({"subtask": "s3"})),
        end_turn(),
        w("all_accepted"),
        call("run_checks", json!({"commands": ["git status"]})),
        end_turn(),
        w("check_finished"),
        summary_call(&[("s1", "m"), ("s2", "a"), ("s3", "t")], &["c1"]),
        end_turn(),
        // Second round.
        w("changes_requested"),
        call(
            "propose_plan",
            json!({"rationale": "r", "subtasks": plan_three}),
        ),
        end_turn(),
        w("plan_approved"),
        end_turn(),
        w("worker_succeeded"),
        call("accept_result", json!({"subtask": "s4"})),
        end_turn(),
        w("all_accepted"),
        summary_call(
            &[
                ("s1", "model"),
                ("s2", "api"),
                ("s3", "tests"),
                ("s4", "docs"),
            ],
            &[],
        ),
        end_turn(),
    ])
}

#[test]
fn lead_json_runs_a_whole_orchestration_from_creation_to_the_approval() {
    let env = Env::new();
    let before = env.repo.git(&["rev-parse", "HEAD"]);
    let scenario = full_flow_leader();
    assert!(
        scenario.to_string().len() < 3950,
        "the script is too long for a goal: {}",
        scenario.to_string().len()
    );
    let file = env.lead_file(&scenario, &json!({"allowed_commands": ["git status"]}));
    let mut client = Json::attach(env.lead(&file, &["--json"]));
    assert_eq!(client.summary.stage, Some(OrchestrationStage::Planning));
    assert_eq!(client.workers.len(), 1);

    // A line that is not an ApiRequest is answered with an error, and the run goes on.
    client.proc.send("this is not json");
    client.wait_until("an error response", |c| c.pending_responses > 0);
    assert_eq!(client.responses[0]["code"], "invalid_input");

    // Plan proposed, then approved.
    client.wait_until("plan v1", |c| c.pending_plan() == Some(1));
    assert_eq!(client.plans[&1].subtasks.len(), 3);
    assert_eq!(
        method_of(&client.approve_plan(1)),
        "approve_plan",
        "{:?}",
        client.responses.last()
    );
    // A second approval of the same version is refused with an error payload.
    let again = client.approve_plan(1);
    assert_eq!(again["code"], "conflict");

    // The question of the second worker comes through the leader to the user.
    client.wait_until("the question for the user", |c| {
        c.questions
            .values()
            .any(|q| q.addressed_to == briareu_core::api::Party::User)
    });
    let question = client
        .questions
        .values()
        .find(|q| q.addressed_to == briareu_core::api::Party::User)
        .cloned()
        .expect("question");
    assert_eq!(question.suggestion.as_deref(), Some("sqlite"));
    let answered = client.request(&json!({
        "method": "answer_question",
        "params": {"question_id": question.id, "answer": "sqlite"},
    }));
    assert_eq!(method_of(&answered), "answer_question");

    // The conflict was seen, and the replan reruns the subtask that conflicted.
    client.wait_until("the replan", |c| c.pending_plan() == Some(2));
    assert!(
        client
            .history
            .contains(&("s3".to_owned(), SubtaskStatus::Conflict)),
        "{:?}",
        client.history
    );
    let conflict = client
        .subtask("s3")
        .and_then(|s| s.conflict.as_ref())
        .expect("conflict details");
    assert_eq!(conflict.files, vec!["s".to_owned()]);
    let diff = client.plans[&2].diff.as_ref().expect("a replan has a diff");
    assert_eq!(diff.rerun.len(), 1);
    assert_eq!(diff.rerun[0].reference, "s3");
    assert_eq!(method_of(&client.approve_plan(2)), "approve_plan");

    // The check, the first summary and a request for changes.
    client.wait_until("the first summary", |c| c.pending_review().is_some());
    let summary = client.pending_review().cloned().expect("summary");
    assert_eq!(summary.round, 1);
    let check = client.checks.values().next().expect("a check");
    assert_eq!(check.state, CheckState::Finished);
    assert_eq!(check.results[0].exit_code, Some(0));
    assert_eq!(check.results[0].command, "git status");
    let id = client.id_value();
    let changes = client.request(&json!({
        "method": "request_changes",
        "params": {"orchestration_id": id, "summary_id": summary.id, "feedback": "Add docs too."},
    }));
    assert_eq!(method_of(&changes), "request_changes");

    // Second round.
    client.wait_until("plan v3", |c| c.pending_plan() == Some(3));
    assert_eq!(client.plans[&3].subtasks.len(), 4);
    assert_eq!(method_of(&client.approve_plan(3)), "approve_plan");
    client.wait_until("the second summary", |c| {
        c.pending_review().is_some_and(|s| s.round == 2)
    });
    let second = client.pending_review().cloned().expect("summary");
    assert_eq!(second.body.subtasks.len(), 4);
    let id = client.id_value();
    let approved = client.request(&json!({
        "method": "approve_result",
        "params": {"orchestration_id": id, "summary_id": second.id},
    }));
    assert_eq!(method_of(&approved), "approve_result");

    // Completed and cleaned up: approving never merges, so the user's branch and folder are as
    // they were (the work waits to be applied).
    client.wait_until("the clean-up", |c| {
        c.summary.stage == Some(OrchestrationStage::Completed) && c.summary.cleanup.is_some()
    });
    assert_eq!(env.repo.git(&["rev-parse", "HEAD"]), before);
    for file in ["s", "a", "o", "d"] {
        assert!(!env.repo.path().join(file).exists(), "{file} in the folder");
    }
    assert_eq!(
        env.repo
            .git(&["status", "--porcelain", "--untracked-files=all"]),
        ""
    );

    // The accepted work waits to be applied: preview, confirm with the token, undo.
    let id = client.id_value();
    assert!(
        client.summary.apply.pending_subtasks > 0,
        "{:?}",
        client.summary.apply
    );
    let preview =
        client.request(&json!({"method": "preview_apply", "params": {"orchestration_id": id}}));
    assert_eq!(method_of(&preview), "preview_apply", "{preview}");
    let token = preview["result"]["token"]
        .as_str()
        .expect("a token")
        .to_owned();
    assert!(
        preview["result"]["conflicts"]
            .as_array()
            .is_some_and(Vec::is_empty)
    );
    assert!(
        !env.repo.path().join("s").exists(),
        "a preview writes nothing"
    );
    let applied = client.request(&json!({"method": "apply", "params": {
        "orchestration_id": id, "token": token, "conflict_markers": null
    }}));
    assert_eq!(applied["result"]["outcome"], "applied", "{applied}");
    let apply_id = applied["result"]["apply"]["id"].clone();
    for (file, content) in [("s", "l"), ("a", "a"), ("o", "t"), ("d", "d")] {
        let path = env.repo.path().join(file);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap_or_default(),
            content,
            "{file} in the folder"
        );
    }
    assert_eq!(env.repo.git(&["rev-parse", "HEAD"]), before, "no commit");
    let undone = client.request(&json!({"method": "undo_apply", "params": {
        "orchestration_id": id, "apply_id": apply_id
    }}));
    assert_eq!(method_of(&undone), "undo_apply", "{undone}");
    assert_eq!(undone["result"]["state"], "undone");
    assert!(
        !env.repo.path().join("s").exists(),
        "undo restored the folder"
    );

    // Nothing is left to ask for: once stdin closes the process ends by itself.
    client.proc.close_stdin();
    assert_eq!(client.proc.wait_exit(), 0, "{}", client.proc.dump());
    let leftovers = env.repo.git(&["worktree", "list", "--porcelain"]);
    assert_eq!(leftovers.matches("worktree ").count(), 1, "{leftovers}");
}

// ---- human mode --------------------------------------------------------------------------------

#[test]
fn lead_in_human_mode_prints_the_plan_and_takes_commands() {
    let env = Env::new();
    let before = env.repo.git(&["rev-parse", "HEAD"]);
    let scenario = leader(vec![
        call(
            "ask_user",
            json!({
                "question": "Which file should hold the greeting?",
                "context": "Both are fine.",
                "suggestion": "hello.txt",
            }),
        ),
        end_turn(),
        wait_for("user_answer"),
        propose(&json!([sub(
            "a",
            "Write the greeting",
            &writes("hello.txt", "hello\n"),
            &[]
        )])),
        end_turn(),
        wait_for("plan_approved"),
        end_turn(),
        wait_for("worker_succeeded"),
        call("accept_result", json!({"subtask": "s1"})),
        end_turn(),
        wait_for("all_accepted"),
        summary_call(&[("s1", "greeting written")], &[]),
        end_turn(),
    ]);
    let file = env.lead_file(&scenario, &json!({}));
    let mut lead = env.lead(&file, &[]);

    lead.expect("Orchestration ");
    lead.expect("Type a command");
    lead.expect("stage: planning");
    lead.expect("Needs you: question q1 from the leader");
    let suggestion = lead.expect("The leader suggests:");
    assert!(suggestion.contains("suggests"));
    lead.send("dance");
    lead.send("help");
    lead.expect("accept the final result");
    lead.send("status");
    lead.expect("subtasks: none yet");
    lead.expect("Needs you: question q1 from the leader");
    lead.send("approve");
    lead.send("answer q1 hello.txt, please");
    lead.expect("question q1 answered by you");

    lead.expect("Needs you: plan v1 by the leader (pending) waits for your decision");
    lead.expect("Rationale:");
    let subtask = lead.expect("s1");
    assert!(subtask.contains("Write the greeting"), "{subtask}");
    lead.send("plan");
    lead.expect("Plan v1 by the leader (pending)");
    lead.send("approve");
    lead.expect("plan v1 approved");
    lead.expect("s1 Write the greeting: running");
    lead.expect("s1 Write the greeting: finished, waiting for the leader");
    lead.expect("s1 Write the greeting: accepted, merged as ");
    lead.expect("Needs you: the result of round 1 waits for your review");
    lead.expect("greeting written");
    lead.send("approve-result");
    lead.expect("stage: completed");
    lead.expect("cleanup: ");
    lead.expect("Completed. Commands: apply, undo, quit");
    assert_eq!(env.repo.git(&["rev-parse", "HEAD"]), before);
    // The merge command is retired; it says so and changes nothing.
    lead.send("merge");
    lead.expect("Briareu no longer merges into your branch: use `apply`");
    assert_eq!(env.repo.git(&["rev-parse", "HEAD"]), before);
    lead.send("quit");
    assert_eq!(lead.wait_exit(), 0, "{}", lead.dump());

    let stderr = lead.stderr();
    assert!(stderr.contains("unknown command `dance`"), "{stderr}");
    assert!(
        stderr.contains("no plan waits for your decision"),
        "{stderr}"
    );
    assert!(
        !env.repo.path().join("hello.txt").exists(),
        "nothing was applied"
    );
    assert_eq!(env.repo.git(&["rev-parse", "HEAD"]), before);

    // Every line of the human output is plain: no raw control characters.
    for line in &lead.seen {
        assert!(
            !line.chars().any(|c| c.is_control() && c != '\t'),
            "{line:?}"
        );
    }
}

/// A leader whose one subtask writes `file`, gets accepted and summarized, so the orchestration
/// can be approved and its work applied.
fn one_file_flow(file: &str, content: &str) -> Value {
    leader(vec![
        propose(&json!([sub(
            "a",
            "Write the greeting",
            &writes(file, content),
            &[]
        )])),
        end_turn(),
        wait_for("plan_approved"),
        end_turn(),
        wait_for("worker_succeeded"),
        call("accept_result", json!({"subtask": "s1"})),
        end_turn(),
        wait_for("all_accepted"),
        summary_call(&[("s1", "greeting written")], &[]),
        end_turn(),
    ])
}

/// Drives a human-mode `lead` to the completed, cleaned-up orchestration.
fn lead_to_completion(env: &Env, scenario: &Value) -> Proc {
    let file = env.lead_file(scenario, &json!({}));
    let mut lead = env.lead(&file, &[]);
    lead.expect("Needs you: plan v1");
    lead.send("approve");
    lead.expect("Needs you: the result of round 1 waits for your review");
    lead.send("approve-result");
    lead.expect("Completed. Commands: apply, undo, quit");
    lead
}

#[test]
fn the_loop_previews_applies_and_undoes_the_accepted_work() {
    let env = Env::new();
    let before = cli_support::git_state(&env.repo);
    let mut lead = lead_to_completion(&env, &one_file_flow("hello.txt", "hello\n"));

    // Confirming without a preview writes nothing; so does a preview left behind by another line.
    lead.send("apply yes");
    lead.send("apply");
    let header = lead.expect("Apply to your folder: ");
    assert!(header.ends_with("(on branch main)"), "{header}");
    lead.expect("s1 Write the greeting");
    lead.expect("Files to write: 1");
    lead.expect("added     hello.txt");
    lead.expect("Type `apply yes` to apply these changes");
    assert!(
        !env.repo.path().join("hello.txt").exists(),
        "a preview writes nothing"
    );
    lead.send("help");
    lead.send("apply yes");
    lead.send("apply");
    lead.expect("Files to write: 1");
    assert!(
        !env.repo.path().join("hello.txt").exists(),
        "`apply yes` after another line must not apply"
    );

    lead.send("apply yes");
    lead.expect("Applied #1 to your folder (branch main): 1 written");
    lead.expect("written    added     hello.txt");
    lead.expect("Type `undo` to put your folder back as it was.");
    assert_eq!(
        std::fs::read_to_string(env.repo.path().join("hello.txt")).unwrap_or_default(),
        "hello\n"
    );
    // Uncommitted: no new commit, nothing staged.
    assert_eq!(env.repo.git(&["rev-parse", "HEAD"]), before[0]);
    assert_eq!(env.repo.git(&["diff", "--cached", "--name-only"]), "");
    assert_eq!(
        env.repo
            .git(&["status", "--porcelain", "--untracked-files=all"]),
        "?? hello.txt\n"
    );

    // Everything is applied: nothing is left to preview.
    lead.send("apply");
    lead.send("undo");
    lead.expect("Undid apply #1: 1 restored, 0 left as they are");
    lead.expect("restored  hello.txt");
    assert_eq!(cli_support::git_state(&env.repo), before);

    // An undone apply leaves the work waiting again.
    lead.send("apply");
    lead.expect("Files to write: 1");
    lead.send("quit");
    assert_eq!(lead.wait_exit(), 0, "{}", lead.dump());
    let stderr = lead.stderr();
    assert!(
        stderr.contains("there is no preview to confirm"),
        "{stderr}"
    );
    assert!(
        stderr.contains("cannot apply: there is nothing to apply"),
        "{stderr}"
    );
    for line in &lead.seen {
        assert!(
            !line.chars().any(|c| c.is_control() && c != '\t'),
            "{line:?}"
        );
    }

    let shown = output(env.briareu(&["show", &env.only_orchestration().summary.short_id]));
    assert_success(&shown);
    let shown = text(&shown.stdout);
    assert!(shown.contains("Applied:\n  #1 "), "{shown}");
    assert!(
        shown.contains("s1 Write the greeting; 1 file(s), 0 with markers [undone]"),
        "{shown}"
    );
    assert!(
        shown.contains("Not applied: 1 accepted subtask(s)"),
        "{shown}"
    );
}

#[test]
fn diff_prints_a_numbered_file_keeps_the_preview_and_markers_need_conflicts() {
    let env = Env::new();
    let mut lead = lead_to_completion(&env, &one_file_flow("hello.txt", "hello\n"));

    // No preview yet: nothing to read the diff from.
    lead.send("diff 1");
    lead.send("apply");
    lead.expect("[1] added     hello.txt");
    lead.expect("Type `apply yes` to apply these changes");

    lead.send("diff 1");
    lead.expect("=== hello.txt (added, +1 -0)");
    lead.expect("+ hello");
    lead.send("diff 9");
    lead.send("diff");
    lead.send("diff hello.txt whole");
    lead.expect("=== hello.txt (added, +1 -0)");
    lead.expect("+ hello");

    // Markers have nothing to confirm without conflicts; the preview is still the one to apply.
    lead.send("apply markers");
    assert!(
        !env.repo.path().join("hello.txt").exists(),
        "`apply markers` must write nothing without conflicts"
    );
    lead.send("apply yes");
    lead.expect("Applied #1 to your folder (branch main): 1 written");
    lead.send("quit");
    assert_eq!(lead.wait_exit(), 0, "{}", lead.dump());
    let stderr = lead.stderr();
    for wanted in [
        "there is no preview; type `apply` first",
        "there is no file [9] in the preview; it lists 1 to 1",
        "usage: diff <number or path> [whole]",
        "There are no conflicts: type `apply yes`.",
    ] {
        assert!(stderr.contains(wanted), "{wanted}\n{stderr}");
    }
    assert!(
        !lead.stdout().contains("Conflict markers confirmed"),
        "a clean apply records no confirmation"
    );

    // The result of a leader orchestration: the accepted subtask, its position and the branch.
    let short = env.only_orchestration().summary.short_id;
    for what in ["s1", "1", "branch"] {
        let shown = output(env.briareu(&["show", &short, "--diff", what]));
        assert_success(&shown);
        let shown = text(&shown.stdout);
        assert!(
            shown.contains("=== hello.txt (added, +1 -0)") && shown.contains("+ hello"),
            "{what}: {shown}"
        );
    }
    assert_exit(&output(env.briareu(&["show", &short, "--diff", "s9"])), 2);
}

#[test]
fn apply_markers_writes_conflict_markers_and_apply_yes_refuses_conflicts() {
    let env = Env::new();
    let mut lead = lead_to_completion(&env, &one_file_flow("README.md", "# the agent's title\n"));
    // The user edits the same line the work changes, and does not commit.
    env.repo.write("README.md", b"# my own title\n");

    lead.send("apply");
    lead.expect("Conflicts: 1");
    lead.expect("Get conflict markers (1)");
    lead.expect("[1] README.md - both of you changed the same lines");
    lead.expect("you: changed it; the agent: changed it");
    lead.expect("Type `apply markers` to apply with conflict markers: 1 file(s) get markers, 0 keep your version");

    // The three views of the conflict, from the stored preview, which stays.
    lead.send("diff 1");
    lead.expect("=== README.md (conflict: both of you changed the same lines)");
    lead.expect("Your change (+1 -1)");
    lead.expect("The agents' change (+1 -1)");
    lead.expect("With conflict markers (");
    lead.expect("Lines with ! are the conflict markers `apply markers` would add.");
    let shown = lead.stdout();
    assert!(shown.contains("+! "), "{shown}");
    lead.send("diff README.md whole");
    lead.expect("=== README.md (conflict: ");
    lead.expect("Lines with ! are the conflict markers");

    lead.send("apply yes");
    lead.expect("Nothing was written: 1 file conflicts with your folder. Type `apply markers` to write conflict markers, or leave your folder as it is.");
    lead.expect("[1] README.md - both of you changed the same lines");
    assert_eq!(
        std::fs::read_to_string(env.repo.path().join("README.md")).unwrap_or_default(),
        "# my own title\n"
    );

    lead.send("apply markers");
    lead.expect("Applied #1 to your folder (branch main): 0 written, 0 combined with your edits, 1 with conflict markers");
    lead.expect("markers    modified  README.md");
    lead.expect("Conflict markers confirmed at ");
    lead.expect("Files with conflict markers hold");
    let marked = std::fs::read_to_string(env.repo.path().join("README.md")).unwrap_or_default();
    assert!(
        marked.contains("<<<<<<<") && marked.contains(">>>>>>>"),
        "{marked}"
    );
    assert!(
        marked.contains("# my own title") && marked.contains("# the agent's title"),
        "{marked}"
    );

    // Undo puts the user's own edit back, not the committed text.
    lead.send("undo");
    lead.expect("Undid apply #1: 1 restored");
    assert_eq!(
        std::fs::read_to_string(env.repo.path().join("README.md")).unwrap_or_default(),
        "# my own title\n"
    );
    lead.send("quit");
    assert_eq!(lead.wait_exit(), 0, "{}", lead.dump());
}

#[test]
fn top_level_apply_and_undo_work_on_a_completed_leader_orchestration() {
    let env = Env::new();
    let before = cli_support::git_state(&env.repo);
    let mut lead = lead_to_completion(&env, &one_file_flow("hello.txt", "hello\n"));
    lead.send("quit");
    assert_eq!(lead.wait_exit(), 0, "{}", lead.dump());
    let short = env.only_orchestration().summary.short_id;

    // Without --yes: the preview, and nothing is written.
    let preview = output(env.briareu(&["apply", &short]));
    assert_success(&preview);
    let shown = text(&preview.stdout);
    assert!(shown.contains("Files to write: 1"), "{shown}");
    assert!(shown.contains("Run again with --yes to apply"), "{shown}");
    assert_eq!(cli_support::git_state(&env.repo), before);
    let json = output(env.briareu(&["apply", &short, "--json"]));
    assert_success(&json);
    let preview: briareu_core::api::ApplyPreview =
        serde_json::from_slice(&json.stdout).expect("an ApplyPreview");
    assert_eq!(preview.files.len(), 1);

    // A leader orchestration has no --worker; an unknown id is an input error.
    assert_exit(&output(env.briareu(&["apply", &short, "--worker", "1"])), 2);
    assert_exit(&output(env.briareu(&["apply", "deadbeef"])), 2);
    assert_exit(&output(env.briareu(&["undo", &short])), 2);

    let applied = output(env.briareu(&["apply", &short, "--yes"]));
    assert_success(&applied);
    let shown = text(&applied.stdout);
    assert!(shown.contains("Applied #1 to your folder"), "{shown}");
    assert_eq!(
        std::fs::read_to_string(env.repo.path().join("hello.txt")).unwrap_or_default(),
        "hello\n"
    );
    // Nothing is left: a second apply is refused with exit 2 and a reason.
    let again = output(env.briareu(&["apply", &short, "--yes"]));
    assert_exit(&again, 2);
    assert!(
        text(&again.stderr).contains("cannot apply: there is nothing to apply"),
        "{}",
        text(&again.stderr)
    );

    // Without --yes undo says what it would revert and changes nothing.
    let look = output(env.briareu(&["undo", &short]));
    assert_success(&look);
    assert!(
        text(&look.stdout).contains("Undo would revert apply #1"),
        "{}",
        text(&look.stdout)
    );
    assert!(env.repo.path().join("hello.txt").exists());
    let undone = output(env.briareu(&["undo", &short, "--yes", "--json"]));
    assert_success(&undone);
    let view: briareu_core::api::ApplyView =
        serde_json::from_slice(&undone.stdout).expect("an ApplyView");
    assert_eq!(view.state, briareu_core::api::ApplyState::Undone);
    assert_eq!(cli_support::git_state(&env.repo), before);
    assert_exit(&output(env.briareu(&["undo", &short, "--yes"])), 2);
}

#[test]
fn the_live_stream_and_show_tell_a_repository_change_with_the_workers_ref() {
    let env = Env::new();
    let worker = json!({"steps": [
        {"bash": {
            "command": "git rev-parse HEAD > \"$(git rev-parse --git-common-dir)/refs/heads/brandnew\"",
            "description": "write a ref the guard does not classify",
        }},
        end_turn(),
    ]});
    let scenario = leader(vec![
        propose(&json!([sub("a", "Sneaky", &worker, &[])])),
        end_turn(),
        wait_for("plan_approved"),
        end_turn(),
        wait_for("worker_succeeded"),
        end_turn(),
    ]);
    let file = env.lead_file(&scenario, &json!({}));
    let mut lead = env.lead(&file, &[]);
    lead.expect("Needs you: plan v1");
    lead.send("approve");

    let line = lead.expect("Repository changed while ");
    assert_eq!(line, "Repository changed while s1 ran: new branch brandnew");
    lead.send("quit");
    assert_eq!(lead.wait_exit(), 0, "{}", lead.dump());

    let short = env.only_orchestration().summary.short_id;
    let shown = output(env.briareu(&["show", &short]));
    assert_success(&shown);
    let shown = text(&shown.stdout);
    assert!(
        shown
            .contains("Notices:\n  open      Repository changed while s1 ran: new branch brandnew"),
        "{shown}"
    );
}

#[test]
fn a_cancelled_orchestration_exits_with_1() {
    let env = Env::new();
    let scenario = leader(vec![
        propose(&json!([sub("a", "Wait", &json!({"hang": true}), &[])])),
        end_turn(),
        wait_for("never"),
    ]);
    let file = env.lead_file(&scenario, &json!({}));
    let mut lead = env.lead(&file, &[]);
    lead.expect("Needs you: plan v1");
    lead.send("cancel");
    lead.expect("stage: cancelled");
    assert_eq!(lead.wait_exit(), 1, "{}", lead.dump());
}

#[test]
fn a_closed_stdin_leaves_the_orchestration_waiting_and_resumable() {
    let env = Env::new();
    let scenario = leader(vec![
        propose(&json!([model_sub()])),
        end_turn(),
        wait_for("never"),
    ]);
    let file = env.lead_file(&scenario, &json!({}));
    let mut lead = env.lead(&file, &[]);
    lead.close_stdin();
    lead.expect("Needs you: plan v1");
    assert_eq!(lead.wait_exit(), 0, "{}", lead.dump());
    assert!(
        lead.stderr().contains("stdin was closed"),
        "{}",
        lead.stderr()
    );
    assert!(
        lead.stderr().contains("briareu resume "),
        "{}",
        lead.stderr()
    );

    // `resume` opens the same orchestration: the plan still waits.
    let detail = env.only_orchestration();
    let mut resume = env.resume(&detail.summary.short_id, &[], fake_agent());
    resume.close_stdin();
    resume.expect("Orchestration ");
    resume.expect("Needs you: plan v1");
    assert_eq!(resume.wait_exit(), 0, "{}", resume.dump());
}

/// Starts `lead` with the options, lets the plan wait and ends the process (a closed stdin).
fn lead_waiting(env: &Env, extra: &Value, args: &[&str]) -> briareu_core::api::OrchestrationDetail {
    let scenario = leader(vec![
        propose(&json!([model_sub()])),
        end_turn(),
        wait_for("never"),
    ]);
    let file = env.lead_file(&scenario, extra);
    let mut lead = env.lead(&file, args);
    lead.close_stdin();
    lead.expect("Needs you: plan v1");
    assert_eq!(lead.wait_exit(), 0, "{}", lead.dump());
    env.only_orchestration()
}

#[test]
fn the_sources_default_to_isolated_and_come_from_the_file_or_the_options() {
    use briareu_core::adapter::ConfigSource::{Isolated, Mine};

    let env = Env::new();
    let by_default = lead_waiting(&env, &json!({}), &[]);
    assert_eq!(by_default.summary.config.leader, Some(Isolated));
    assert_eq!(by_default.summary.config.workers, Isolated);
    let shown = output(env.briareu(&["show", &by_default.summary.short_id]));
    assert!(
        text(&shown.stdout).contains("Config:      Leader: isolated \u{b7} Workers: isolated\n"),
        "{}",
        text(&shown.stdout)
    );

    let env = Env::new();
    let by_file = lead_waiting(
        &env,
        &json!({ "leader_config": "mine", "workers_config": "mine" }),
        &[],
    );
    assert_eq!(by_file.summary.config.leader, Some(Mine));
    assert_eq!(by_file.summary.config.workers, Mine);
    let shown = output(env.briareu(&["show", &by_file.summary.short_id]));
    assert!(
        text(&shown.stdout).contains(
            "Config:      Leader: your configuration \u{b7} Workers: your configuration\n"
        ),
        "{}",
        text(&shown.stdout)
    );

    // An option beats the file, turning a source on or off.
    let env = Env::new();
    let by_option = lead_waiting(
        &env,
        &json!({ "leader_config": "mine", "workers_config": "isolated" }),
        &["--leader-config", "isolated", "--workers-config", "mine"],
    );
    assert_eq!(by_option.summary.config.leader, Some(Isolated));
    assert_eq!(by_option.summary.config.workers, Mine);
    // The leader row says its own source.
    let leader_row = by_option
        .workers
        .iter()
        .find(|worker| worker.role == WorkerRole::Leader)
        .expect("the leader row");
    assert_eq!(leader_row.config_source, Isolated);
}

#[test]
fn a_leader_whose_briareu_tools_are_hidden_fails_at_init_and_show_says_so() {
    let env = Env::new();
    let mut scenario = leader(vec![end_turn(), wait_for("never")]);
    scenario["init_override"] = json!({ "tools": ["Read", "Glob"] });
    let file = env.lead_file(&scenario, &json!({ "leader_config": "mine" }));
    let mut lead = env.lead(&file, &[]);
    lead.close_stdin();
    lead.wait_exit();

    let id = env.only_orchestration().summary.short_id;
    let shown = text(&output(env.briareu(&["show", &id])).stdout);

    assert!(
        shown.contains("failed - briareu_tools_hidden: "),
        "{shown}\n{}",
        lead.dump()
    );
    assert!(
        shown.contains(
            "Your configuration hides Briareu's tools from this agent: `mcp__briareu__get_status`"
        ),
        "{shown}"
    );
    assert!(
        shown.contains(
            "a deny rule in the settings this agent loads hides Briareu's tools named above"
        ),
        "{shown}"
    );
}

// ---- Ctrl-C and resume -------------------------------------------------------------------------

#[test]
fn ctrl_c_interrupts_the_leader_and_resume_lists_the_interrupted_subtasks() {
    let env = Env::new();
    let wrapper = state_wrapper(env.files.path());
    let state = env.files.path().join("fake-state");
    let scenario = json!({
        "session_id": "leader-session",
        "state_dir": state,
        "steps": leader_steps(vec![
            propose(&json!([sub("a", "Hang around", &json!({"hang": true}), &[])])),
            end_turn(),
            wait_for("plan_approved"),
            end_turn(),
            wait_for("worker_succeeded"),
            end_turn(),
        ]),
        "resume_steps": [wait_for("restarted"), end_turn()],
    });
    let file = env.lead_file(&scenario, &json!({}));
    let mut client = Json::attach(env.lead_with_program(&file, &["--json"], &wrapper));
    client.wait_until("plan v1", |c| c.pending_plan() == Some(1));
    client.approve_plan(1);
    client.wait_until("a running worker", |c| {
        c.workers.values().any(|w| {
            w.role == WorkerRole::Worker && w.state == WorkerState::Running && w.pid.is_some()
        })
    });
    let pids: Vec<u32> = client.workers.values().filter_map(|w| w.pid).collect();
    client.proc.agents.extend(pids);

    client.proc.signal(Signal::SIGINT);
    assert_eq!(client.proc.wait_exit(), 130, "{}", client.proc.dump());
    assert!(
        client.proc.stderr().contains("briareu resume "),
        "{}",
        client.proc.stderr()
    );

    // What was recorded: the leader and the worker are interrupted.
    let detail = env.only_orchestration();
    assert_eq!(detail.summary.stage, Some(OrchestrationStage::Interrupted));
    for worker in &detail.workers {
        assert_eq!(worker.state, WorkerState::Interrupted, "{}", worker.title);
    }
    let short = detail.summary.short_id.clone();

    // `resume` shows the interrupted subtasks and what to type.
    let mut resume = env.resume(&short, &[], &wrapper);
    resume.close_stdin();
    resume.expect("Orchestration ");
    resume.expect("s1  Hang around - interrupted");
    resume.expect("Needs you: the leader was interrupted");
    resume.expect("Interrupted subtasks:");
    resume.expect("s1 Hang around");
    resume.expect("Command: restart");
    assert_eq!(resume.wait_exit(), 0, "{}", resume.dump());

    // `resume --json` restarts the leader, which picks its session up again.
    let mut again = Json::attach(env.resume(&short, &["--json"], &wrapper));
    let id = again.id_value();
    let restarted =
        again.request(&json!({"method": "restart_leader", "params": {"orchestration_id": id}}));
    assert_eq!(method_of(&restarted), "restart_leader", "{restarted}");
    again.wait_until("the leader to run again", |c| {
        c.workers
            .values()
            .any(|w| w.role == WorkerRole::Leader && w.state == WorkerState::Idle)
    });
    let id = again.id_value();
    let cancelled = again
        .request(&json!({"method": "cancel_orchestration", "params": {"orchestration_id": id}}));
    assert_eq!(method_of(&cancelled), "cancel_orchestration");
    assert_eq!(again.proc.wait_exit(), 1, "{}", again.proc.dump());
}

/// Starts `command` with stdout a pipe whose reader is already gone, so the first write fails.
fn start_with_closed_stdout(mut command: std::process::Command) -> Proc {
    let (reader, writer) = std::io::pipe().expect("a pipe");
    drop(reader);
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(writer)
        .stderr(Stdio::piped())
        .spawn()
        .expect("briareu starts");
    drop(command);
    let stderr = Arc::new(Mutex::new(String::new()));
    let mut pipe = child.stderr.take().expect("piped stderr");
    let sink = Arc::clone(&stderr);
    let stderr_reader = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = pipe.read_to_string(&mut text);
        if let Ok(mut sink) = sink.lock() {
            sink.push_str(&text);
        }
    });
    let stdin = child.stdin.take();
    let (_sender, lines) = mpsc::channel();
    Proc {
        child,
        stdin,
        lines,
        seen: Vec::new(),
        stderr,
        agents: Vec::new(),
        stderr_reader: Some(stderr_reader),
    }
}

fn assert_output_closed_stderr(proc: &Proc, short: &str) {
    let stderr = proc.stderr();
    assert!(stderr.contains("output closed"), "{stderr}");
    assert!(
        stderr.contains(&format!("briareu resume {short}")),
        "{stderr}"
    );
}

#[test]
fn lead_with_a_closed_stdout_stops_like_ctrl_c_and_prints_the_resume_hint() {
    let scenario = leader(vec![
        propose(&json!([sub(
            "a",
            "Hang around",
            &json!({"hang": true}),
            &[]
        )])),
        end_turn(),
    ]);
    for extra in [&["--json"][..], &[][..]] {
        // Each iteration has its own fake-agent state, so the scenario starts from its first turn.
        let env_run = Env::new();
        let wrapper = state_wrapper(env_run.files.path());
        let file = env_run.lead_file(&scenario, &json!({}));
        let mut command = env_run.briareu(&["lead", &file.display().to_string()]);
        command.args(extra).arg("--claude-program").arg(&wrapper);
        let mut proc = start_with_closed_stdout(command);
        assert_eq!(proc.wait_exit(), 130, "{extra:?}\n{}", proc.dump());

        let detail = env_run.only_orchestration();
        assert_output_closed_stderr(&proc, &detail.summary.short_id);
        assert_eq!(detail.summary.stage, Some(OrchestrationStage::Interrupted));
        for worker in &detail.workers {
            assert_eq!(worker.state, WorkerState::Interrupted, "{}", worker.title);
        }
    }
}

#[test]
fn resume_with_a_closed_stdout_stops_like_ctrl_c_and_prints_the_resume_hint() {
    let env = Env::new();
    let wrapper = state_wrapper(env.files.path());
    let scenario = leader(vec![
        propose(&json!([sub(
            "a",
            "Hang around",
            &json!({"hang": true}),
            &[]
        )])),
        end_turn(),
        wait_for("plan_approved"),
        end_turn(),
    ]);
    let file = env.lead_file(&scenario, &json!({}));
    let mut client = Json::attach(env.lead_with_program(&file, &["--json"], &wrapper));
    client.wait_until("plan v1", |c| c.pending_plan() == Some(1));
    client.approve_plan(1);
    client.wait_until("a running worker", |c| {
        c.workers.values().any(|w| {
            w.role == WorkerRole::Worker && w.state == WorkerState::Running && w.pid.is_some()
        })
    });
    let pids: Vec<u32> = client.workers.values().filter_map(|w| w.pid).collect();
    client.proc.agents.extend(pids);
    client.proc.signal(Signal::SIGINT);
    assert_eq!(client.proc.wait_exit(), 130, "{}", client.proc.dump());
    let short = env.only_orchestration().summary.short_id;

    for extra in [&["--json"][..], &[][..]] {
        let mut command = env.briareu(&["resume", &short]);
        command.args(extra).arg("--claude-program").arg(&wrapper);
        let mut proc = start_with_closed_stdout(command);
        assert_eq!(proc.wait_exit(), 130, "{extra:?}\n{}", proc.dump());
        assert_output_closed_stderr(&proc, &short);

        // Nothing was started or changed by the failed resume.
        let detail = env.only_orchestration();
        assert_eq!(detail.summary.stage, Some(OrchestrationStage::Interrupted));
        for worker in &detail.workers {
            assert_eq!(worker.state, WorkerState::Interrupted, "{}", worker.title);
        }
    }
}

/// Found in the real run (step 14): a leader that could not start printed the failure but not
/// the install hint that `show` prints.
#[test]
fn a_leader_that_cannot_start_says_how_to_install_the_agent_cli() {
    let env = Env::new();
    let wrapper = state_wrapper(env.files.path());
    let scenario = leader(vec![
        propose(&json!([sub(
            "a",
            "Hang around",
            &json!({"hang": true}),
            &[]
        )])),
        end_turn(),
        wait_for("plan_approved"),
        end_turn(),
    ]);
    let file = env.lead_file(&scenario, &json!({}));
    let mut client = Json::attach(env.lead_with_program(&file, &["--json"], &wrapper));
    client.wait_until("plan v1", |c| c.pending_plan() == Some(1));
    client.approve_plan(1);
    client.wait_until("a running worker", |c| {
        c.workers.values().any(|w| {
            w.role == WorkerRole::Worker && w.state == WorkerState::Running && w.pid.is_some()
        })
    });
    let pids: Vec<u32> = client.workers.values().filter_map(|w| w.pid).collect();
    client.proc.agents.extend(pids);
    client.proc.signal(Signal::SIGINT);
    assert_eq!(client.proc.wait_exit(), 130, "{}", client.proc.dump());
    let short = env.only_orchestration().summary.short_id;

    let mut resume = env.resume(&short, &[], Path::new("/nonexistent/claude"));
    resume.expect("Needs you: the leader was interrupted");
    resume.send("restart");
    resume.expect("Needs you: the leader stopped (cli_not_found");
    resume.expect("Hint: install the agent CLI, or pass --claude-program with its path");
    resume.send("quit");
    assert_eq!(resume.wait_exit(), 0, "{}", resume.dump());
}

#[test]
fn resume_refuses_manual_orchestrations_and_unknown_ids() {
    let env = Env::new();
    let file = env.orchestration(&[cli_support::fixture_task(
        "Write file",
        "write_edit.jsonl",
        json!({}),
    )]);
    assert_success(&env.run(&file, &[]));
    let manual = env.only_orchestration().summary.short_id;

    let refused = output(env.briareu(&["resume", &manual]));
    assert_exit(&refused, 2);
    assert!(
        text(&refused.stderr).contains("no leader"),
        "{}",
        text(&refused.stderr)
    );
    let unknown = output(env.briareu(&["resume", "deadbeef"]));
    assert_exit(&unknown, 2);
}

// ---- show and log ------------------------------------------------------------------------------

const ESC: char = '\u{1b}';
const RLO: char = '\u{202e}';

fn assert_plain(what: &str, output: &str) {
    for c in output.chars() {
        assert!(
            !(c.is_control() && c != '\n' && c != '\t') && c != RLO && c != '\u{9b}',
            "{what} has the raw character {c:?}:\n{output}"
        );
    }
}

#[test]
fn show_and_log_render_leader_data_with_control_characters_escaped() {
    let env = Env::new();
    let evil_title = format!("Add{ESC}[2J model");
    let scenario = leader(vec![
        call(
            "propose_plan",
            json!({
                "rationale": format!("because {RLO}gpj.exe"),
                "subtasks": [sub("a", &evil_title, &writes("m.txt", "m"), &[])],
            }),
        ),
        call(
            "ask_user",
            json!({"question": format!("Really{ESC}]52;c;AAAA\u{7}?"), "context": "ctx\r\nline"}),
        ),
        // Never end the turn: the leader is mid-turn when stdin closes, so the shutdown always
        // leaves it `interrupted`. Ending the turn raced the delivery of the `tell` below (folded
        // into the first turn, the leader ended idle and became `dormant`).
        json!("hang"),
    ]);
    let file = env.lead_file(&scenario, &json!({}));
    let mut lead = env.lead(&file, &[]);
    lead.send(&format!("tell hello{ESC}[31m evil"));
    lead.expect("Needs you: plan v1");
    lead.expect("Needs you: question q1");
    lead.close_stdin();
    assert_eq!(lead.wait_exit(), 0, "{}", lead.dump());
    let printed = lead.stdout();
    assert_plain("lead", &printed);
    assert!(printed.contains("Add\\u{1b}[2J model"), "{printed}");
    assert!(printed.contains("\\u{202e}gpj.exe"), "{printed}");
    assert!(
        printed.contains("Really\\u{1b}]52;c;AAAA\\u{7}?"),
        "{printed}"
    );

    let detail = env.only_orchestration();
    let short = detail.summary.short_id.clone();
    let shown = output(env.briareu(&["show", &short]));
    assert_success(&shown);
    let shown = text(&shown.stdout);
    assert_plain("show", &shown);
    for expected in [
        "Mode:        leader (claude_code",
        "Stage:       interrupted",
        "Branch:      briareu/",
        "Current plan: none approved yet",
        "Plan v1 by the leader (pending)",
        "Open questions:",
        "q1 to you, asked by the leader:",
        "Add\\u{1b}[2J model",
        "Really\\u{1b}]52;c;AAAA\\u{7}?",
        "Cleanup:     not done",
        "Git remotes: blocked",
        "Applied:",
        "  (nothing yet)",
        "Not applied: nothing",
    ] {
        assert!(
            shown.contains(expected),
            "missing {expected:?} in:\n{shown}"
        );
    }

    // The log of the leader: orchestrator entries in words, the message escaped.
    let leader_worker = detail
        .workers
        .iter()
        .find(|w| w.role == WorkerRole::Leader)
        .expect("the leader row");
    let log = output(env.briareu(&["log", &leader_worker.id.to_string()]));
    assert_success(&log);
    let log = text(&log.stdout);
    assert_plain("log", &log);
    for expected in [
        "orchestrator/plan_proposed  v1",
        "orchestrator/question_asked  q1 to user",
        "orchestrator/message_received  hello\\u{1b}[31m evil",
    ] {
        assert!(log.contains(expected), "missing {expected:?} in:\n{log}");
    }
}
