//! HTTP tests of the MCP server with the fake agent as the client, the way Claude Code
//! connects (spec 4, Testing), plus raw HTTP for what the fake agent cannot send. A stub
//! conductor stands in for step 9.

use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

use super::auth::{Caller, RunToken};
use super::hooks::{HookCall, HookDelivery, HookKind, HookSink, HookTool};
use super::tools::{ToolRefused, ToolRequest};
use super::{Delivery, McpConfig, McpServer, NoConductor, ToolCall, ToolSink};
use crate::adapter::AgentAdapter;
use crate::adapter::claude_code::ClaudeCodeAdapter;
use crate::id::{OrchestrationId, WorkerId};
use crate::support::fake_agent::fake_agent;

/// What the stub conductor does with a call.
#[derive(Clone)]
enum Mode {
    /// Answers at once.
    Reply(Value),
    /// Answers after a delay.
    Hold(Duration, Value),
    /// Keeps the call (reply sender and cancel token) for the test to inspect.
    Park,
    /// No conductor.
    Unavailable,
}

#[derive(Clone)]
struct Seen {
    caller: Caller,
    request: ToolRequest,
    tool_use_id: Option<String>,
    cancel: CancellationToken,
}

struct Stub {
    mode: Mutex<Mode>,
    seen: Mutex<Vec<Seen>>,
    parked: Mutex<Vec<ToolCall>>,
}

impl Stub {
    fn new(mode: Mode) -> Arc<Self> {
        Arc::new(Self {
            mode: Mutex::new(mode),
            seen: Mutex::default(),
            parked: Mutex::default(),
        })
    }

    fn seen(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }
}

impl ToolSink for Stub {
    fn deliver(&self, call: ToolCall) -> Delivery<'_> {
        self.seen.lock().unwrap().push(Seen {
            caller: call.caller,
            request: call.request.clone(),
            tool_use_id: call.tool_use_id.clone(),
            cancel: call.cancel.clone(),
        });
        let mode = self.mode.lock().unwrap().clone();
        Box::pin(async move {
            match mode {
                Mode::Reply(value) => {
                    let _ = call.reply.send(Ok(value));
                }
                Mode::Hold(delay, value) => {
                    tokio::spawn(async move {
                        tokio::time::sleep(delay).await;
                        let _ = call.reply.send(Ok(value));
                    });
                }
                Mode::Park => self.parked.lock().unwrap().push(call),
                Mode::Unavailable => return Err(NoConductor),
            }
            Ok(())
        })
    }
}

/// Stands in for the guard: refuses a `Pre` command that contains `deny` and records every call.
#[derive(Default)]
struct StubHooks {
    calls: Mutex<Vec<(Caller, HookCall)>>,
}

impl StubHooks {
    fn calls(&self) -> Vec<(Caller, HookCall)> {
        self.calls.lock().unwrap().clone()
    }
}

impl HookSink for StubHooks {
    fn handle(&self, caller: Caller, call: HookCall) -> HookDelivery<'_> {
        let refuse = call.kind == HookKind::Pre
            && call
                .command
                .as_deref()
                .is_some_and(|command| command.contains("deny"));
        self.calls.lock().unwrap().push((caller, call));
        Box::pin(async move { refuse.then(|| "not here".to_owned()) })
    }
}

struct Fixture {
    server: McpServer,
    stub: Arc<Stub>,
    hooks: Arc<StubHooks>,
    dir: tempfile::TempDir,
    files: AtomicU32,
}

fn config(interval_ms: u64) -> McpConfig {
    McpConfig {
        progress_interval: Duration::from_millis(interval_ms),
        session_close_grace: Duration::from_millis(200),
        ..McpConfig::default()
    }
}

impl Fixture {
    async fn start(mode: Mode) -> Self {
        Self::with(mode, config(100)).await
    }

    async fn with(mode: Mode, config: McpConfig) -> Self {
        // Builds the fake agent once, off the runtime threads.
        tokio::task::spawn_blocking(fake_agent).await.unwrap();
        let stub = Stub::new(mode);
        let hooks = Arc::new(StubHooks::default());
        let server = McpServer::start(stub.clone(), hooks.clone(), config)
            .await
            .unwrap();
        Self {
            server,
            stub,
            hooks,
            dir: tempfile::tempdir().unwrap(),
            files: AtomicU32::new(0),
        }
    }

    fn leader(&self) -> (Caller, RunToken) {
        let caller = Caller::Leader {
            orchestration_id: OrchestrationId::new(),
            worker_id: WorkerId::new(),
            run: 1,
        };
        (caller, self.server.issue(caller).unwrap())
    }

    fn worker(&self) -> (Caller, RunToken) {
        let caller = Caller::Worker {
            orchestration_id: OrchestrationId::new(),
            worker_id: WorkerId::new(),
        };
        (caller, self.server.issue(caller).unwrap())
    }

    /// The `--mcp-config` file the adapter would write for this token.
    fn config_file(&self, token: &RunToken) -> PathBuf {
        let n = self.files.fetch_add(1, Ordering::Relaxed);
        let path = self.dir.path().join(format!("{n}.mcp.json"));
        let attachment = self.server.attachment(token, path.clone());
        let contents = ClaudeCodeAdapter::new()
            .mcp_config_file(&attachment)
            .unwrap();
        std::fs::write(&path, contents).unwrap();
        path
    }

    /// Runs the fake agent with the scenario and waits for it to exit.
    async fn agent(&self, token: &RunToken, scenario: Value) -> Output {
        run_agent(
            self.config_file(token),
            self.dir.path().to_owned(),
            scenario,
        )
        .await
    }

    fn host(&self) -> String {
        self.server.addr().to_string()
    }
}

async fn run_agent(config: PathBuf, cwd: PathBuf, scenario: Value) -> Output {
    let mut child = Command::new(fake_agent())
        .arg(format!("--mcp-config={}", config.display()))
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin
        .write_all(scenario.to_string().as_bytes())
        .await
        .unwrap();
    drop(stdin);
    tokio::time::timeout(Duration::from_secs(30), child.wait_with_output())
        .await
        .expect("the fake agent finishes")
        .unwrap()
}

fn stdout_json(output: &Output) -> Vec<Value> {
    output
        .stdout
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty())
        .map(|line| serde_json::from_slice(line).expect("stdout line is JSON"))
        .collect()
}

fn stderr_json(output: &Output, prefix: &str) -> Vec<Value> {
    String::from_utf8_lossy(&output.stderr)
        .lines()
        .filter_map(|line| line.strip_prefix(prefix))
        .map(|rest| serde_json::from_str(rest.trim()).expect("echo line is JSON"))
        .collect()
}

/// The first line of the stream that is the `init` line.
fn init_line(output: &Output) -> Value {
    stdout_json(output).remove(0)
}

/// The MCP tools the agent saw in `tools/list`, without the `mcp__briareu__` prefix.
fn offered_tools(output: &Output) -> Vec<String> {
    init_line(output)["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|tool| tool.as_str()?.strip_prefix("mcp__briareu__"))
        .map(str::to_owned)
        .collect()
}

/// The `tool_result` block the agent printed for its (only) call.
fn tool_result(output: &Output) -> Value {
    stdout_json(output)
        .iter()
        .find(|line| line["type"] == "user")
        .expect("a tool_result line")["message"]["content"][0]
        .clone()
}

fn result_is_error(block: &Value) -> bool {
    block
        .get("is_error")
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

fn result_text(block: &Value) -> String {
    block["content"][0]["text"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

fn single_call(tool: &str, arguments: Value, expect: &str) -> Value {
    json!({ "steps": [
        { "call": { "tool": tool, "arguments": arguments, "expect": expect } },
        { "end_turn": {} },
    ]})
}

async fn eventually(what: &str, mut condition: impl FnMut() -> bool) {
    for _ in 0..250 {
        if condition() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("timed out waiting for {what}");
}

// ----- Raw HTTP -----

struct Response {
    status: u16,
    head: String,
    body: String,
}

impl Response {
    fn header(&self, name: &str) -> Option<String> {
        self.head.lines().skip(1).find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.eq_ignore_ascii_case(name)
                .then(|| value.trim().to_owned())
        })
    }
}

fn post(host: &str, extra: &[(&str, &str)], body: &str) -> String {
    let mut request = format!(
        "POST /mcp HTTP/1.1\r\nHost: {host}\r\nAccept: application/json, text/event-stream\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\n",
        body.len()
    );
    for (key, value) in extra {
        request.push_str(&format!("{key}: {value}\r\n"));
    }
    request.push_str("\r\n");
    request.push_str(body);
    request
}

fn parse_response(raw: &str) -> Response {
    let (head, body) = raw.split_once("\r\n\r\n").unwrap_or((raw, ""));
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok())
        .unwrap_or(0);
    Response {
        status,
        head: head.to_owned(),
        body: body.to_owned(),
    }
}

/// Sends one request with `Connection: close` and reads the answer until the server closes
/// (or goes quiet for a moment, for event streams that stay open).
async fn exchange(addr: std::net::SocketAddr, request: &str) -> Response {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let request = request.replacen("\r\n", "\r\nConnection: close\r\n", 1);
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut raw = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        match tokio::time::timeout(Duration::from_secs(2), stream.read(&mut chunk)).await {
            Ok(Ok(0) | Err(_)) | Err(_) => break,
            Ok(Ok(read)) => raw.extend_from_slice(&chunk[..read]),
        }
    }
    parse_response(&String::from_utf8_lossy(&raw))
}

fn initialize_body() -> String {
    json!({
        "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {
            "protocolVersion": "2025-11-25",
            "capabilities": {},
            "clientInfo": { "name": "raw-test", "version": "0" },
        },
    })
    .to_string()
}

fn bearer(token: &RunToken) -> String {
    format!("Bearer {}", token.secret())
}

// ----- Authentication -----

#[tokio::test(flavor = "multi_thread")]
async fn a_request_without_a_token_or_with_a_wrong_one_is_401() {
    let fixture = Fixture::start(Mode::Reply(json!({}))).await;
    let (_, token) = fixture.leader();
    let host = fixture.host();

    let none = exchange(fixture.server.addr(), &post(&host, &[], &initialize_body())).await;
    assert_eq!(none.status, 401);
    assert_eq!(none.header("www-authenticate").as_deref(), Some("Bearer"));

    for value in [
        "Bearer ".to_owned(),
        "Bearer short".to_owned(),
        format!("Bearer {}", "0".repeat(64)),
        format!("Basic {}", token.secret()),
    ] {
        let response = exchange(
            fixture.server.addr(),
            &post(&host, &[("Authorization", &value)], &initialize_body()),
        )
        .await;
        assert_eq!(response.status, 401, "{value}");
    }
    assert!(fixture.stub.seen().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_agent_with_a_wrong_token_cannot_connect() {
    let fixture = Fixture::start(Mode::Reply(json!({}))).await;
    let (_, token) = fixture.leader();
    let scenario = json!({
        "mcp_token_override": "0".repeat(64),
        "steps": [{ "call": { "tool": "get_status", "arguments": {}, "expect": "error" } }],
    });

    let output = fixture.agent(&token, scenario).await;

    assert!(output.status.success(), "{output:?}");
    assert_eq!(init_line(&output)["mcp_servers"][0]["status"], "failed");
    let responses = stderr_json(&output, "fake-agent-mcp ");
    assert!(
        responses.iter().all(|r| r["status"] == 401),
        "{responses:?}"
    );
    assert!(fixture.stub.seen().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn any_origin_is_403_even_with_a_valid_token() {
    let fixture = Fixture::start(Mode::Reply(json!({}))).await;
    let (_, token) = fixture.leader();

    let output = fixture
        .agent(
            &token,
            json!({
                "mcp_origin": "http://evil.example",
                "steps": [{ "call": { "tool": "get_status", "arguments": {}, "expect": "error" } }],
            }),
        )
        .await;
    let responses = stderr_json(&output, "fake-agent-mcp ");
    assert!(!responses.is_empty());
    assert!(
        responses.iter().all(|r| r["status"] == 403),
        "{responses:?}"
    );

    // Also without a token, and for an `Origin: null`.
    for extra in [
        vec![("Origin", "null")],
        vec![("Origin", "http://127.0.0.1")],
    ] {
        let response = exchange(
            fixture.server.addr(),
            &post(&fixture.host(), &extra, &initialize_body()),
        )
        .await;
        assert_eq!(response.status, 403);
    }
    assert!(fixture.stub.seen().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn loopback_hosts_with_any_port_pass_and_foreign_hosts_are_refused() {
    let fixture = Fixture::start(Mode::Reply(json!({}))).await;
    let (_, token) = fixture.leader();
    let auth = bearer(&token);

    for host in [
        fixture.host(),
        "127.0.0.1".to_owned(),
        "localhost:4711".to_owned(),
        "[::1]:4711".to_owned(),
    ] {
        let response = exchange(
            fixture.server.addr(),
            &post(&host, &[("Authorization", &auth)], &initialize_body()),
        )
        .await;
        assert_eq!(response.status, 200, "Host {host}: {}", response.body);
    }
    for host in ["evil.example", "evil.example:80", "127.0.0.2:1", "10.0.0.5"] {
        let response = exchange(
            fixture.server.addr(),
            &post(host, &[("Authorization", &auth)], &initialize_body()),
        )
        .await;
        assert_eq!(response.status, 403, "Host {host}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_oversized_body_is_413_and_other_paths_are_404() {
    let mut small = config(100);
    small.max_body_bytes = 2048;
    let fixture = Fixture::with(Mode::Reply(json!({})), small).await;
    let (_, token) = fixture.leader();
    let auth = bearer(&token);

    let padding = "x".repeat(4096);
    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping", "params": { "pad": padding } });
    let response = exchange(
        fixture.server.addr(),
        &post(
            &fixture.host(),
            &[("Authorization", &auth)],
            &body.to_string(),
        ),
    )
    .await;
    assert_eq!(response.status, 413);

    let request = post(&fixture.host(), &[("Authorization", &auth)], "{}").replacen(
        "POST /mcp ",
        "POST /elsewhere ",
        1,
    );
    assert_eq!(exchange(fixture.server.addr(), &request).await.status, 404);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_revoked_token_stops_working() {
    let fixture = Fixture::start(Mode::Reply(json!({}))).await;
    let (_, token) = fixture.leader();
    let request = post(
        &fixture.host(),
        &[("Authorization", &bearer(&token))],
        &initialize_body(),
    );
    assert_eq!(exchange(fixture.server.addr(), &request).await.status, 200);

    token.revoke();

    assert_eq!(exchange(fixture.server.addr(), &request).await.status, 401);
}

// ----- Protocol -----

#[tokio::test(flavor = "multi_thread")]
async fn initialize_negotiates_the_protocol_claude_code_sends_and_names_the_server() {
    let fixture = Fixture::start(Mode::Reply(json!({}))).await;
    let (_, token) = fixture.leader();

    let response = exchange(
        fixture.server.addr(),
        &post(
            &fixture.host(),
            &[("Authorization", &bearer(&token))],
            &initialize_body(),
        ),
    )
    .await;

    assert_eq!(response.status, 200, "{}", response.body);
    assert!(response.header("mcp-session-id").is_some());
    let data = response
        .body
        .lines()
        .filter_map(|line| line.strip_prefix("data:"))
        .find(|data| data.trim().starts_with('{'))
        .unwrap_or(&response.body);
    let message: Value = serde_json::from_str(data.trim()).unwrap();
    assert_eq!(message["result"]["protocolVersion"], "2025-11-25");
    assert_eq!(message["result"]["serverInfo"]["name"], "briareu");
    assert!(message["result"]["capabilities"]["tools"].is_object());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_server_discover_probe_does_not_break_the_handshake() {
    let fixture = Fixture::start(Mode::Reply(json!({ "phase": "planning" }))).await;
    let (_, token) = fixture.leader();

    let output = fixture
        .agent(&token, single_call("get_status", json!({}), "ok"))
        .await;

    assert!(output.status.success(), "{output:?}");
    let responses = stderr_json(&output, "fake-agent-mcp ");
    assert_eq!(responses[0]["method"], "server/discover");
    let status = responses[0]["status"].as_u64().unwrap();
    assert!(status < 500, "discover answered {status}");
    assert_eq!(init_line(&output)["mcp_servers"][0]["status"], "connected");
    assert!(!result_is_error(&tool_result(&output)));
}

// ----- Tools -----

#[tokio::test(flavor = "multi_thread")]
async fn the_leader_sees_the_leader_tools_and_its_call_reaches_the_conductor() {
    let fixture = Fixture::start(Mode::Reply(json!({ "phase": "planning", "n": 1 }))).await;
    let (caller, token) = fixture.leader();

    let output = fixture
        .agent(
            &token,
            single_call("get_status", json!({ "include_briefs": true }), "ok"),
        )
        .await;

    assert!(output.status.success(), "{output:?}");
    let mut offered = offered_tools(&output);
    offered.sort();
    let mut expected: Vec<String> = [
        "get_status",
        "propose_plan",
        "ask_user",
        "answer_worker",
        "read_result",
        "accept_result",
        "cancel_worker",
        "run_checks",
        "submit_summary",
    ]
    .map(str::to_owned)
    .to_vec();
    expected.sort();
    assert_eq!(offered, expected);

    let block = tool_result(&output);
    assert!(!result_is_error(&block));
    let text = result_text(&block);
    assert!(!text.contains('\n'), "compact JSON expected: {text}");
    assert_eq!(
        serde_json::from_str::<Value>(&text).unwrap(),
        json!({ "phase": "planning", "n": 1 })
    );

    let seen = fixture.stub.seen();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].caller, caller);
    assert!(matches!(
        &seen[0].request,
        ToolRequest::GetStatus(args) if args.include_briefs
    ));
    let tool_use = &stdout_json(&output)[1]["message"]["content"][0];
    assert_eq!(seen[0].tool_use_id.as_deref(), tool_use["id"].as_str());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_worker_sees_only_ask_leader() {
    let fixture = Fixture::start(Mode::Reply(json!({ "answer": "use postgres" }))).await;
    let (caller, token) = fixture.worker();

    let output = fixture
        .agent(
            &token,
            single_call(
                "ask_leader",
                json!({ "question": "Which database?", "context": "c" }),
                "ok",
            ),
        )
        .await;

    assert!(output.status.success(), "{output:?}");
    assert_eq!(offered_tools(&output), ["ask_leader"]);
    assert_eq!(
        serde_json::from_str::<Value>(&result_text(&tool_result(&output))).unwrap(),
        json!({ "answer": "use postgres" })
    );
    let seen = fixture.stub.seen();
    assert_eq!(seen[0].caller, caller);
    assert!(matches!(
        &seen[0].request,
        ToolRequest::AskLeader(args) if args.question == "Which database?"
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worker_calling_a_leader_tool_is_refused_and_a_leader_calling_ask_leader_too() {
    let fixture = Fixture::start(Mode::Reply(json!({}))).await;
    let (_, worker) = fixture.worker();
    let (_, leader) = fixture.leader();

    let output = fixture
        .agent(
            &worker,
            single_call("accept_result", json!({ "subtask": "s1" }), "error"),
        )
        .await;
    assert!(output.status.success(), "{output:?}");
    let block = tool_result(&output);
    assert!(result_is_error(&block));
    let text = result_text(&block);
    assert!(text.contains("not available"), "{text}");
    assert!(
        text.contains("ask_leader"),
        "tells the model what it can call: {text}"
    );

    let output = fixture
        .agent(
            &leader,
            single_call("ask_leader", json!({ "question": "q" }), "error"),
        )
        .await;
    assert!(output.status.success(), "{output:?}");
    assert!(result_is_error(&tool_result(&output)));

    assert!(
        fixture.stub.seen().is_empty(),
        "nothing reached a conductor"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn invalid_arguments_are_refused_with_every_problem_and_never_reach_the_conductor() {
    let fixture = Fixture::start(Mode::Reply(json!({}))).await;
    let (_, token) = fixture.worker();

    for arguments in [
        json!({ "question": "q", "colour": "blue" }),
        json!({ "question": 12 }),
        json!({}),
        json!({ "question": "x".repeat(20_001) }),
    ] {
        let output = fixture
            .agent(&token, single_call("ask_leader", arguments, "error"))
            .await;
        assert!(output.status.success(), "{output:?}");
        let text = result_text(&tool_result(&output));
        assert!(
            text.contains("invalid arguments for `ask_leader`"),
            "{text}"
        );
    }
    assert!(fixture.stub.seen().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refusal_from_the_conductor_is_an_error_result_with_its_message() {
    struct Refuse;
    impl ToolSink for Refuse {
        fn deliver(&self, call: ToolCall) -> Delivery<'_> {
            Box::pin(async move {
                let _ = call
                    .reply
                    .send(Err(ToolRefused::new("a plan is already pending")));
                Ok(())
            })
        }
    }
    let fixture = Fixture::start(Mode::Park).await;
    let server = McpServer::start(
        Arc::new(Refuse),
        Arc::new(StubHooks::default()),
        config(100),
    )
    .await
    .unwrap();
    let caller = Caller::Leader {
        orchestration_id: OrchestrationId::new(),
        worker_id: WorkerId::new(),
        run: 1,
    };
    let token = server.issue(caller).unwrap();
    let path = fixture.dir.path().join("refuse.mcp.json");
    let attachment = server.attachment(&token, path.clone());
    std::fs::write(
        &path,
        ClaudeCodeAdapter::new()
            .mcp_config_file(&attachment)
            .unwrap(),
    )
    .unwrap();

    let scenario = single_call(
        "propose_plan",
        json!({ "rationale": "r", "subtasks": [] }),
        "error",
    );
    let output = run_agent(path, fixture.dir.path().to_owned(), scenario).await;

    assert!(output.status.success(), "{output:?}");
    let block = tool_result(&output);
    assert!(result_is_error(&block));
    assert_eq!(result_text(&block), "a plan is already pending");
    server.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_missing_conductor_is_a_tool_error_the_model_can_read() {
    let fixture = Fixture::start(Mode::Unavailable).await;
    let (_, token) = fixture.worker();

    let output = fixture
        .agent(
            &token,
            single_call("ask_leader", json!({ "question": "q" }), "error"),
        )
        .await;

    assert!(output.status.success(), "{output:?}");
    assert!(result_text(&tool_result(&output)).contains("not active"));
}

// ----- Waiting -----

#[tokio::test(flavor = "multi_thread")]
async fn a_waiting_call_gets_progress_every_interval_with_its_own_token() {
    let fixture = Fixture::start(Mode::Hold(
        Duration::from_millis(550),
        json!({ "answer": "late" }),
    ))
    .await;
    let (_, token) = fixture.worker();

    let output = fixture
        .agent(
            &token,
            single_call("ask_leader", json!({ "question": "q" }), "ok"),
        )
        .await;

    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        serde_json::from_str::<Value>(&result_text(&tool_result(&output))).unwrap(),
        json!({ "answer": "late" })
    );
    let progress = stderr_json(&output, "fake-agent-progress ");
    assert!(progress.len() >= 3, "{progress:?}");
    let first_token = &progress[0]["token"];
    assert!(first_token.is_number());
    assert!(
        progress.iter().all(|p| &p["token"] == first_token),
        "{progress:?}"
    );
    let steps: Vec<f64> = progress
        .iter()
        .map(|p| p["progress"].as_f64().unwrap())
        .collect();
    assert!(steps.windows(2).all(|pair| pair[1] > pair[0]), "{steps:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_quick_call_gets_no_progress() {
    let fixture = Fixture::with(Mode::Reply(json!({})), config(5_000)).await;
    let (_, token) = fixture.worker();

    let output = fixture
        .agent(
            &token,
            single_call("ask_leader", json!({ "question": "q" }), "ok"),
        )
        .await;

    assert!(stderr_json(&output, "fake-agent-progress ").is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn revoking_the_token_ends_the_wait_and_cancels_the_call() {
    let fixture = Fixture::start(Mode::Park).await;
    let (_, token) = fixture.worker();
    let config = fixture.config_file(&token);
    let cwd = fixture.dir.path().to_owned();
    let agent = tokio::spawn(run_agent(
        config,
        cwd,
        single_call("ask_leader", json!({ "question": "q" }), "error"),
    ));
    eventually("the call to reach the conductor", || {
        !fixture.stub.seen().is_empty()
    })
    .await;
    let cancel = fixture.stub.seen()[0].cancel.clone();
    assert!(!cancel.is_cancelled());

    token.revoke();

    let output = agent.await.unwrap();
    assert!(output.status.success(), "{output:?}");
    let block = tool_result(&output);
    assert!(result_is_error(&block));
    assert!(result_text(&block).contains("run ended"));
    assert!(
        cancel.is_cancelled(),
        "the conductor is told to close the question"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_conductor_that_answers_late_still_reaches_the_waiting_agent() {
    let fixture = Fixture::start(Mode::Park).await;
    let (_, token) = fixture.worker();
    let config = fixture.config_file(&token);
    let cwd = fixture.dir.path().to_owned();
    let agent = tokio::spawn(run_agent(
        config,
        cwd,
        single_call("ask_leader", json!({ "question": "q" }), "ok"),
    ));
    eventually("the call to be parked", || {
        !fixture.stub.parked.lock().unwrap().is_empty()
    })
    .await;
    tokio::time::sleep(Duration::from_millis(250)).await;

    let call = fixture.stub.parked.lock().unwrap().remove(0);
    call.reply.send(Ok(json!({ "answer": "42" }))).unwrap();

    let output = agent.await.unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        serde_json::from_str::<Value>(&result_text(&tool_result(&output))).unwrap(),
        json!({ "answer": "42" })
    );
    assert!(!stderr_json(&output, "fake-agent-progress ").is_empty());
}

/// Reads from the stream until `needle` shows up in what arrived.
async fn read_until(stream: &mut TcpStream, buffer: &mut String, needle: &str) {
    let mut chunk = [0u8; 4096];
    while !buffer.contains(needle) {
        let read = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut chunk))
            .await
            .expect("data arrives")
            .unwrap();
        assert!(read > 0, "the stream closed before {needle:?}: {buffer}");
        buffer.push_str(&String::from_utf8_lossy(&chunk[..read]));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_cancellation_ends_the_wait() {
    let fixture = Fixture::start(Mode::Park).await;
    let (_, token) = fixture.worker();
    let auth = bearer(&token);
    let host = fixture.host();
    let addr = fixture.server.addr();

    // Handshake by hand: initialize, then the initialized notification.
    let init = exchange(
        addr,
        &post(&host, &[("Authorization", &auth)], &initialize_body()),
    )
    .await;
    let session = init.header("mcp-session-id").expect("a session id");
    let session_headers = [
        ("Authorization", auth.as_str()),
        ("Mcp-Session-Id", session.as_str()),
        ("MCP-Protocol-Version", "2025-11-25"),
    ];
    let initialized = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
    let response = exchange(
        addr,
        &post(&host, &session_headers, &initialized.to_string()),
    )
    .await;
    assert_eq!(response.status, 202);

    // The call stays open; progress shows the handler is waiting.
    let call = json!({
        "jsonrpc": "2.0", "id": 7, "method": "tools/call",
        "params": {
            "name": "ask_leader",
            "arguments": { "question": "q" },
            "_meta": { "progressToken": 9, "claudecode/toolUseId": "toolu_1" },
        },
    });
    let mut stream = TcpStream::connect(addr).await.unwrap();
    stream
        .write_all(post(&host, &session_headers, &call.to_string()).as_bytes())
        .await
        .unwrap();
    let mut buffer = String::new();
    read_until(&mut stream, &mut buffer, "notifications/progress").await;
    assert!(buffer.contains("\"progressToken\":9"), "{buffer}");
    assert_eq!(
        fixture.stub.seen()[0].tool_use_id.as_deref(),
        Some("toolu_1")
    );
    let cancel = fixture.stub.seen()[0].cancel.clone();
    assert!(!cancel.is_cancelled());

    let cancelled = json!({
        "jsonrpc": "2.0", "method": "notifications/cancelled",
        "params": { "requestId": 7, "reason": "user pressed escape" },
    });
    let response = exchange(addr, &post(&host, &session_headers, &cancelled.to_string())).await;
    assert_eq!(response.status, 202);

    eventually("the call to be cancelled", || cancel.is_cancelled()).await;
}

// ----- Sessions -----

/// Initializes a session by hand and returns its id.
async fn open_session(fixture: &Fixture, token: &RunToken) -> String {
    let init = exchange(
        fixture.server.addr(),
        &post(
            &fixture.host(),
            &[("Authorization", &bearer(token))],
            &initialize_body(),
        ),
    )
    .await;
    assert_eq!(init.status, 200, "{}", init.body);
    init.header("mcp-session-id").expect("a session id")
}

/// The 2026-11-09 bug: rmcp's default closed a session after five minutes without a request,
/// so a leader idle while the user read its plan could no longer call `propose_plan`.
#[tokio::test(flavor = "multi_thread")]
async fn sessions_have_no_idle_timeout() {
    let fixture = Fixture::start(Mode::Reply(json!({}))).await;
    assert_eq!(fixture.server.session_idle_timeout(), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_keeps_its_session_until_its_token_is_revoked() {
    let fixture = Fixture::start(Mode::Reply(json!({}))).await;
    let (_, token) = fixture.leader();
    let (_, other) = fixture.worker();
    let session = open_session(&fixture, &token).await;
    let kept = open_session(&fixture, &other).await;
    assert!(fixture.server.has_session(&session).await);

    token.revoke();
    for _ in 0..250 {
        if !fixture.server.has_session(&session).await {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(
        !fixture.server.has_session(&session).await,
        "the ended run's session was not closed"
    );
    // Another run's session is left alone.
    assert!(fixture.server.has_session(&kept).await);
}

// ----- Lifecycle -----

#[tokio::test(flavor = "multi_thread")]
async fn the_server_binds_loopback_and_shutdown_leaves_no_listener_and_ends_waits() {
    let fixture = Fixture::start(Mode::Park).await;
    assert!(fixture.server.addr().ip().is_loopback());
    assert_ne!(fixture.server.addr().port(), 0);
    assert_eq!(
        fixture.server.url(),
        format!("http://{}/mcp", fixture.server.addr())
    );
    let (_, token) = fixture.worker();
    let config = fixture.config_file(&token);
    let cwd = fixture.dir.path().to_owned();
    let agent = tokio::spawn(run_agent(
        config,
        cwd,
        single_call("ask_leader", json!({ "question": "q" }), "error"),
    ));
    eventually("the call to reach the conductor", || {
        !fixture.stub.seen().is_empty()
    })
    .await;
    let addr = fixture.server.addr();
    let Fixture { server, stub, .. } = fixture;

    server.shutdown().await;

    let output = agent.await.unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(stub.seen()[0].cancel.is_cancelled());
    assert!(
        TcpStream::connect(addr).await.is_err(),
        "the port must be closed after shutdown"
    );
    drop(token);
}

#[tokio::test(flavor = "multi_thread")]
async fn dropping_the_server_stops_it() {
    let fixture = Fixture::start(Mode::Reply(json!({}))).await;
    let addr = fixture.server.addr();
    let Fixture { server, .. } = fixture;

    drop(server);

    eventually("the listener to close", || {
        std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(100)).is_err()
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_attachment_carries_the_endpoint_and_the_token_but_hides_it_in_debug() {
    let fixture = Fixture::start(Mode::Reply(json!({}))).await;
    let (_, token) = fixture.leader();

    let attachment = fixture
        .server
        .attachment(&token, Path::new("/tmp/x.mcp.json").to_owned());

    assert_eq!(attachment.server_name, "briareu");
    assert_eq!(attachment.url, fixture.server.url());
    assert_eq!(attachment.bearer_token, token.secret());
    assert!(!format!("{attachment:?}").contains(token.secret()));
    assert!(!format!("{token:?}").contains(token.secret()));
}

// ----- Hook endpoints -----

fn hook_post(host: &str, path: &str, extra: &[(&str, &str)], body: &str) -> String {
    post(host, extra, body).replacen("POST /mcp ", &format!("POST {path} "), 1)
}

fn pre_payload(command: &str) -> String {
    json!({
        "session_id": "s1", "transcript_path": "/t", "cwd": "/w", "permission_mode": "acceptEdits",
        "hook_event_name": "PreToolUse", "tool_name": "Bash",
        "tool_input": { "command": command, "description": "d" }, "tool_use_id": "toolu_1",
    })
    .to_string()
}

fn post_payload(event: &str) -> String {
    json!({
        "session_id": "s1", "cwd": "/w", "hook_event_name": event, "tool_name": "Bash",
        "tool_input": { "command": "git status" }, "tool_use_id": "toolu_1",
        "tool_response": { "stdout": "", "stderr": "", "interrupted": false },
    })
    .to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_hook_routes_need_the_token_and_refuse_any_origin() {
    let fixture = Fixture::start(Mode::Reply(json!({}))).await;
    let (_, token) = fixture.worker();
    let host = fixture.host();
    let body = pre_payload("ls");

    for path in ["/hooks/pre-tool-use", "/hooks/post-tool-use"] {
        let none = exchange(fixture.server.addr(), &hook_post(&host, path, &[], &body)).await;
        assert_eq!(none.status, 401, "{path}");
        let wrong = exchange(
            fixture.server.addr(),
            &hook_post(
                &host,
                path,
                &[("Authorization", &format!("Bearer {}", "0".repeat(64)))],
                &body,
            ),
        )
        .await;
        assert_eq!(wrong.status, 401, "{path}");
        let origin = exchange(
            fixture.server.addr(),
            &hook_post(
                &host,
                path,
                &[
                    ("Authorization", &bearer(&token)),
                    ("Origin", "http://evil.example"),
                ],
                &body,
            ),
        )
        .await;
        assert_eq!(origin.status, 403, "{path}");
    }
    assert!(fixture.hooks.calls().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pre_hook_answers_deny_with_the_reason_or_an_empty_200() {
    let fixture = Fixture::start(Mode::Reply(json!({}))).await;
    let (caller, token) = fixture.worker();
    let auth = bearer(&token);

    let denied = exchange(
        fixture.server.addr(),
        &hook_post(
            &fixture.host(),
            "/hooks/pre-tool-use",
            &[("Authorization", &auth)],
            &pre_payload("git push deny"),
        ),
    )
    .await;
    let allowed = exchange(
        fixture.server.addr(),
        &hook_post(
            &fixture.host(),
            "/hooks/pre-tool-use",
            &[("Authorization", &auth)],
            &pre_payload("git status"),
        ),
    )
    .await;

    assert_eq!(denied.status, 200);
    let body: Value = serde_json::from_str(denied.body.trim()).unwrap_or_else(|_| {
        // A chunked body carries its length lines; take the JSON object.
        let start = denied.body.find('{').unwrap();
        let end = denied.body.rfind('}').unwrap();
        serde_json::from_str(&denied.body[start..=end]).unwrap()
    });
    assert_eq!(
        body,
        json!({ "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "deny",
            "permissionDecisionReason": "not here",
        }})
    );
    assert_eq!(allowed.status, 200);
    assert!(allowed.body.trim().is_empty(), "{:?}", allowed.body);
    let calls = fixture.hooks.calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].0, caller);
    assert_eq!(calls[0].1.cwd.as_deref(), Some("/w"));
    assert_eq!(calls[0].1.tool_use_id, "toolu_1");
}

#[tokio::test(flavor = "multi_thread")]
async fn post_hooks_are_observed_and_never_answered_with_a_decision() {
    let fixture = Fixture::start(Mode::Reply(json!({}))).await;
    let (_, token) = fixture.worker();
    let auth = bearer(&token);

    for event in ["PostToolUse", "PostToolUseFailure"] {
        let response = exchange(
            fixture.server.addr(),
            &hook_post(
                &fixture.host(),
                "/hooks/post-tool-use",
                &[("Authorization", &auth)],
                &post_payload(event),
            ),
        )
        .await;
        assert_eq!(response.status, 200, "{event}");
        assert!(response.body.trim().is_empty(), "{event}");
    }

    let kinds: Vec<HookKind> = fixture.hooks.calls().iter().map(|(_, c)| c.kind).collect();
    assert_eq!(kinds, [HookKind::Post, HookKind::PostFailure]);
}

#[tokio::test(flavor = "multi_thread")]
async fn monitor_powershell_and_agent_payloads_reach_the_sink_as_their_own_tool() {
    let fixture = Fixture::start(Mode::Reply(json!({}))).await;
    let (_, token) = fixture.worker();
    let auth = bearer(&token);
    let (addr, host) = (fixture.server.addr(), fixture.host());
    let send = |path: &'static str, input: Value, tool: &'static str, event: &'static str| {
        let body = json!({ "session_id": "s", "cwd": "/w", "hook_event_name": event,
            "tool_name": tool, "tool_input": input, "tool_use_id": format!("t-{tool}") })
        .to_string();
        let request = hook_post(&host, path, &[("Authorization", &auth)], &body);
        async move { exchange(addr, &request).await }
    };

    let pre = "/hooks/pre-tool-use";
    let post = "/hooks/post-tool-use";
    let denied = send(
        pre,
        json!({ "command": "git push deny" }),
        "Monitor",
        "PreToolUse",
    )
    .await;
    let url = send(
        pre,
        json!({ "url": "http://localhost:3000" }),
        "Monitor",
        "PreToolUse",
    )
    .await;
    let shell = send(
        pre,
        json!({ "command": "git status" }),
        "PowerShell",
        "PreToolUse",
    )
    .await;
    let agent = send(pre, json!({ "subagent_type": "x" }), "Agent", "PreToolUse").await;
    let agent_post = send(post, json!({}), "Agent", "PostToolUse").await;
    let monitor_post = send(post, json!({ "command": "ls" }), "Monitor", "PostToolUse").await;

    assert!(denied.body.contains("not here"), "{:?}", denied.body);
    for response in [&url, &shell, &agent, &agent_post, &monitor_post] {
        assert_eq!(response.status, 200);
        assert!(response.body.trim().is_empty(), "{:?}", response.body);
    }
    let seen: Vec<(HookKind, HookTool, Option<String>)> = fixture
        .hooks
        .calls()
        .into_iter()
        .map(|(_, call)| (call.kind, call.tool, call.command))
        .collect();
    assert_eq!(
        seen,
        [
            (
                HookKind::Pre,
                HookTool::Monitor,
                Some("git push deny".into())
            ),
            (HookKind::Pre, HookTool::Monitor, None),
            (
                HookKind::Pre,
                HookTool::PowerShell,
                Some("git status".into())
            ),
            (HookKind::Pre, HookTool::Agent, None),
            (HookKind::Post, HookTool::Monitor, Some("ls".into())),
        ],
        "an Agent payload on the post route is not delivered"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unreadable_pre_payload_is_a_400_and_another_tool_is_an_empty_200() {
    let fixture = Fixture::start(Mode::Reply(json!({}))).await;
    let (_, token) = fixture.worker();
    let auth = bearer(&token);
    let (addr, host) = (fixture.server.addr(), fixture.host());
    let send = |body: String| {
        let request = hook_post(
            &host,
            "/hooks/pre-tool-use",
            &[("Authorization", &auth)],
            &body,
        );
        async move { exchange(addr, &request).await }
    };

    assert_eq!(send("not json".to_owned()).await.status, 400);
    assert_eq!(
        send(json!({ "tool_name": "Bash", "tool_input": {} }).to_string())
            .await
            .status,
        400
    );
    let write = json!({ "tool_name": "Write", "tool_input": { "file_path": "a" },
                        "tool_use_id": "t" })
    .to_string();
    assert_eq!(send(write).await.status, 200);
    assert!(fixture.hooks.calls().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_oversized_hook_payload_is_413() {
    let mut small = config(100);
    small.max_body_bytes = 2048;
    let fixture = Fixture::with(Mode::Reply(json!({})), small).await;
    let (_, token) = fixture.worker();

    let response = exchange(
        fixture.server.addr(),
        &hook_post(
            &fixture.host(),
            "/hooks/pre-tool-use",
            &[("Authorization", &bearer(&token))],
            &pre_payload(&"x".repeat(4096)),
        ),
    )
    .await;

    assert_eq!(response.status, 413);
    assert!(fixture.hooks.calls().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_token_that_ended_its_run_cannot_call_the_hooks() {
    let fixture = Fixture::start(Mode::Reply(json!({}))).await;
    let (_, token) = fixture.worker();
    let auth = bearer(&token);
    token.revoke();

    let response = exchange(
        fixture.server.addr(),
        &hook_post(
            &fixture.host(),
            "/hooks/pre-tool-use",
            &[("Authorization", &auth)],
            &pre_payload("ls"),
        ),
    )
    .await;

    assert_eq!(response.status, 401);
}
