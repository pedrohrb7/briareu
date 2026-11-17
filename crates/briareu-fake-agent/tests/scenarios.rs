//! Every scenario option, exercised through the real binary.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, ExitStatus, Output, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

const FAKE_AGENT: &str = env!("CARGO_BIN_EXE_briareu-fake-agent");

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../briareu-core/tests/fixtures/claude_code")
        .join(name)
}

fn spawn(scenario: &Value, cwd: &Path, args: &[&str]) -> Child {
    let mut child = Command::new(FAKE_AGENT)
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("fake agent starts");
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(scenario.to_string().as_bytes()).unwrap();
    drop(stdin);
    child
}

fn run(scenario: &Value) -> Output {
    let dir = tempfile::tempdir().unwrap();
    spawn(scenario, dir.path(), &[]).wait_with_output().unwrap()
}

fn stdout_lines(output: &Output) -> Vec<&[u8]> {
    output
        .stdout
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty())
        .collect()
}

#[test]
fn replays_a_fixture_byte_for_byte() {
    let path = fixture("write_edit.jsonl");

    let output = run(&json!({ "fixture": path }));

    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, std::fs::read(path).unwrap());
}

#[test]
fn waits_between_fixture_lines() {
    let path = fixture("bash_tool.jsonl");
    let lines = std::fs::read_to_string(&path).unwrap().lines().count();
    let started = Instant::now();

    let output = run(&json!({ "fixture": path, "delay_ms": 30 }));

    assert!(output.status.success());
    let expected = Duration::from_millis(30 * (lines as u64 - 1));
    assert!(started.elapsed() >= expected, "{:?}", started.elapsed());
}

#[test]
fn writes_raw_and_huge_lines_before_the_fixture() {
    let output = run(&json!({
        "stdout_before": ["not json", "<bytes:ff fe>"],
        "huge_line_bytes": 1_000_000,
        "fixture": fixture("model_error.jsonl"),
    }));

    let lines = stdout_lines(&output);
    assert_eq!(lines[0], b"not json");
    assert_eq!(lines[1], [0xff, 0xfe]);
    assert_eq!(lines[2].len(), 1_000_000);
    assert!(lines[3].starts_with(br#"{"type":"system""#));
}

#[test]
fn writes_stderr_lines_and_exits_with_the_requested_code() {
    let output = run(&json!({ "stderr": ["warning: one", "warning: two"], "exit_code": 7 }));

    assert_eq!(output.status.code(), Some(7));
    assert_eq!(
        String::from_utf8(output.stderr).unwrap(),
        "warning: one\nwarning: two\n"
    );
    assert!(output.stdout.is_empty());
}

#[test]
fn echoes_its_arguments_and_the_brief_size() {
    let dir = tempfile::tempdir().unwrap();
    let scenario = json!({ "echo_invocation": true });

    let output = spawn(&scenario, dir.path(), &["--print", "--model=haiku"])
        .wait_with_output()
        .unwrap();

    let stderr = String::from_utf8(output.stderr).unwrap();
    let echoed = stderr
        .strip_prefix("fake-agent-invocation ")
        .expect("invocation line first");
    let invocation: Value = serde_json::from_str(echoed.trim_end()).unwrap();
    assert_eq!(invocation["args"], json!(["--print", "--model=haiku"]));
    assert_eq!(invocation["stdin_bytes"], scenario.to_string().len());
}

#[test]
fn writes_files_without_any_stdout_and_can_commit_them() {
    let dir = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| {
        let output = Command::new("git")
            .args(args)
            .current_dir(dir.path())
            .output()
            .unwrap();
        assert!(output.status.success(), "git {args:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    git(&["init", "--quiet"]);
    git(&[
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@t",
        "commit",
        "--quiet",
        "--allow-empty",
        "-m",
        "init",
    ]);
    let scenario = json!({
        "write_files": [{ "path": "src/out.txt", "content": "hello" }],
        "commit": true,
    });

    let output = spawn(&scenario, dir.path(), &[])
        .wait_with_output()
        .unwrap();

    assert!(output.status.success(), "{output:?}");
    assert!(output.stdout.is_empty());
    assert_eq!(
        std::fs::read_to_string(dir.path().join("src/out.txt")).unwrap(),
        "hello"
    );
    assert_eq!(
        git(&["log", "--format=%s", "-1"]).trim(),
        "fake agent commit"
    );
    assert!(git(&["status", "--porcelain"]).is_empty());
}

#[test]
fn rejects_a_brief_that_is_not_a_scenario() {
    let dir = tempfile::tempdir().unwrap();
    let mut child = Command::new(FAKE_AGENT)
        .current_dir(dir.path())
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"Add a test for the parser")
        .unwrap();

    let output = child.wait_with_output().unwrap();

    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("not a scenario"));
}

#[test]
fn a_missing_fixture_fails_with_exit_code_3() {
    let output = run(&json!({ "fixture": "/nonexistent/stream.jsonl" }));

    assert_eq!(output.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&output.stderr).contains("cannot read fixture"));
}

#[test]
fn hangs_until_killed() {
    let dir = tempfile::tempdir().unwrap();
    let mut child = spawn(&json!({ "hang": true }), dir.path(), &[]);

    thread::sleep(Duration::from_millis(300));
    assert!(child.try_wait().unwrap().is_none(), "still running");

    child.kill().unwrap();
    assert!(!child.wait().unwrap().success());
}

#[cfg(unix)]
fn send_signal(pid: u32, signal: &str) {
    let status = Command::new("kill")
        .args([&format!("-{signal}"), &pid.to_string()])
        .status()
        .unwrap();
    assert!(status.success());
}

#[cfg(unix)]
#[test]
fn sigterm_stops_a_hanging_agent_unless_it_ignores_it() {
    use std::os::unix::process::ExitStatusExt;

    let dir = tempfile::tempdir().unwrap();

    let mut polite = spawn(&json!({ "hang": true }), dir.path(), &[]);
    thread::sleep(Duration::from_millis(200));
    send_signal(polite.id(), "TERM");
    assert_eq!(polite.wait().unwrap().signal(), Some(15));

    let mut stubborn = spawn(
        &json!({ "hang": true, "ignore_term": true }),
        dir.path(),
        &[],
    );
    thread::sleep(Duration::from_millis(200));
    send_signal(stubborn.id(), "TERM");
    thread::sleep(Duration::from_millis(300));
    assert!(
        stubborn.try_wait().unwrap().is_none(),
        "SIGTERM was ignored"
    );
    stubborn.kill().unwrap();
    assert_eq!(stubborn.wait().unwrap().signal(), Some(9));
}

#[cfg(unix)]
#[test]
fn a_background_child_keeps_stdout_open_after_the_agent_exits() {
    let dir = tempfile::tempdir().unwrap();
    let mut agent = spawn(
        &json!({ "spawn_background_child": true, "stdout_before": ["first"] }),
        dir.path(),
        &[],
    );
    let mut stdout = agent.stdout.take().unwrap();
    let mut stderr = BufReader::new(agent.stderr.take().unwrap());

    assert!(agent.wait().unwrap().success());
    let mut line = String::new();
    stderr.read_line(&mut line).unwrap();
    let pid: u32 = line
        .trim()
        .strip_prefix("fake-agent-background-child ")
        .expect("child pid line")
        .parse()
        .unwrap();

    let (done, eof) = mpsc::channel();
    thread::spawn(move || {
        let mut all = Vec::new();
        stdout.read_to_end(&mut all).unwrap();
        done.send(all).unwrap();
    });
    assert!(
        eof.recv_timeout(Duration::from_millis(400)).is_err(),
        "stdout must stay open while the child lives"
    );

    send_signal(pid, "KILL");
    let all = eof
        .recv_timeout(Duration::from_secs(5))
        .expect("stdout closes once the child is gone");
    assert_eq!(all, b"first\n");
}

// ---------------------------------------------------------------------------------------------
// Steps, multi-turn input, the MCP client and resume.
// ---------------------------------------------------------------------------------------------

mod stub {
    //! A small Streamable HTTP MCP server, written for these tests (no core dependency).

    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{SocketAddr, TcpListener, TcpStream};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::thread::{self, JoinHandle};

    use serde_json::{Value, json};

    pub const TOKEN: &str = "stub-token";

    /// One request the stub received.
    #[derive(Debug, Clone)]
    pub struct Recorded {
        pub status: u16,
        /// Header names lowercased.
        pub headers: Vec<(String, String)>,
        pub body: Value,
    }

    impl Recorded {
        pub fn header(&self, name: &str) -> Option<&str> {
            self.headers
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.as_str())
        }

        pub fn method(&self) -> &str {
            self.body["method"].as_str().unwrap_or("")
        }
    }

    pub struct McpStub {
        addr: SocketAddr,
        log: Arc<Mutex<Vec<Recorded>>>,
        stop: Arc<AtomicBool>,
        accept: Option<JoinHandle<()>>,
    }

    impl McpStub {
        /// `sse_progress`: when non-zero, `tools/call` answers with an SSE stream holding that
        /// many progress notifications before the result.
        pub fn start(sse_progress: usize) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            let log = Arc::new(Mutex::new(Vec::new()));
            let stop = Arc::new(AtomicBool::new(false));
            let accept = {
                let log = Arc::clone(&log);
                let stop = Arc::clone(&stop);
                thread::spawn(move || {
                    let mut handlers = Vec::new();
                    for stream in listener.incoming() {
                        if stop.load(Ordering::SeqCst) {
                            break;
                        }
                        let Ok(stream) = stream else { continue };
                        let log = Arc::clone(&log);
                        handlers.push(thread::spawn(move || handle(stream, sse_progress, &log)));
                    }
                    for handler in handlers {
                        let _ = handler.join();
                    }
                })
            };
            Self {
                addr,
                log,
                stop,
                accept: Some(accept),
            }
        }

        pub fn url(&self) -> String {
            format!("http://{}/mcp", self.addr)
        }

        pub fn requests(&self) -> Vec<Recorded> {
            self.log.lock().unwrap().clone()
        }

        pub fn methods(&self) -> Vec<String> {
            self.requests()
                .iter()
                .map(|request| request.method().to_owned())
                .collect()
        }
    }

    impl Drop for McpStub {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            // Wake the blocked `accept`.
            let _ = TcpStream::connect(self.addr);
            if let Some(accept) = self.accept.take() {
                let _ = accept.join();
            }
        }
    }

    fn handle(stream: TcpStream, sse_progress: usize, log: &Mutex<Vec<Recorded>>) {
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        let mut headers = Vec::new();
        let mut length = 0usize;
        loop {
            line.clear();
            reader.read_line(&mut line).unwrap();
            let line = line.trim_end();
            if line.is_empty() {
                break;
            }
            if let Some((name, value)) = line.split_once(':') {
                let name = name.to_ascii_lowercase();
                let value = value.trim().to_owned();
                if name == "content-length" {
                    length = value.parse().unwrap();
                }
                headers.push((name, value));
            }
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);

        let header = |name: &str| {
            headers
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.clone())
        };
        let mut out = stream;
        let status = if header("origin").is_some() {
            403
        } else if header("authorization").as_deref() != Some(&format!("Bearer {TOKEN}")) {
            401
        } else if body["method"]
            .as_str()
            .is_some_and(|m| m.starts_with("notifications/"))
        {
            202
        } else {
            200
        };
        log.lock().unwrap().push(Recorded {
            status,
            headers,
            body: body.clone(),
        });

        match status {
            403 | 401 => respond(
                &mut out,
                status,
                "application/json",
                &[],
                r#"{"error":"no"}"#,
            ),
            202 => respond(&mut out, 202, "application/json", &[], ""),
            _ => answer(&mut out, &body, sse_progress),
        }
    }

    fn answer(out: &mut TcpStream, request: &Value, sse_progress: usize) {
        let id = request["id"].clone();
        let reply = |result: Value| json!({ "jsonrpc": "2.0", "id": id, "result": result });
        match request["method"].as_str().unwrap_or("") {
            "initialize" => {
                let result = reply(json!({
                    "protocolVersion": "2025-11-25",
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": "stub", "version": "1" },
                }));
                respond(
                    out,
                    200,
                    "application/json",
                    &[("Mcp-Session-Id", "stub-session")],
                    &result.to_string(),
                );
            }
            "tools/list" => {
                let tools = ["get_status", "ask_leader", "refused", "boom"]
                    .map(|name| json!({ "name": name, "inputSchema": { "type": "object" } }));
                respond(
                    out,
                    200,
                    "application/json",
                    &[],
                    &reply(json!({ "tools": tools })).to_string(),
                );
            }
            "tools/call" => {
                let params = &request["params"];
                let message = match params["name"].as_str().unwrap_or("") {
                    "boom" => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": { "code": -32602, "message": "bad arguments" },
                    }),
                    "refused" => reply(json!({
                        "content": [{ "type": "text", "text": "refused: not now" }],
                        "isError": true,
                    })),
                    name => reply(json!({
                        "content": [{
                            "type": "text",
                            "text": json!({ "called": name, "arguments": params["arguments"] })
                                .to_string(),
                        }],
                    })),
                };
                if sse_progress == 0 {
                    respond(out, 200, "application/json", &[], &message.to_string());
                } else {
                    let token = params["_meta"]["progressToken"].clone();
                    let mut events = vec![": keep-alive\n\n".to_owned()];
                    for step in 1..=sse_progress {
                        let progress = json!({
                            "jsonrpc": "2.0",
                            "method": "notifications/progress",
                            "params": { "progressToken": token, "progress": step },
                        });
                        events.push(format!("data: {progress}\n\n"));
                    }
                    events.push(format!("id: 1\ndata: {message}\n\n"));
                    respond_sse(out, &events);
                }
            }
            _ => {
                let error = json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": { "code": -32601, "message": "method not found" },
                });
                respond(out, 200, "application/json", &[], &error.to_string());
            }
        }
    }

    fn respond(
        out: &mut TcpStream,
        status: u16,
        content_type: &str,
        extra: &[(&str, &str)],
        body: &str,
    ) {
        let mut head = format!(
            "HTTP/1.1 {status} X\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n",
            body.len()
        );
        for (name, value) in extra {
            head.push_str(&format!("{name}: {value}\r\n"));
        }
        head.push_str("\r\n");
        let _ = out.write_all(head.as_bytes());
        let _ = out.write_all(body.as_bytes());
        let _ = out.flush();
    }

    /// A chunked `text/event-stream` response, one chunk per event.
    fn respond_sse(out: &mut TcpStream, events: &[String]) {
        let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";
        let _ = out.write_all(head.as_bytes());
        for event in events {
            let _ = write!(out, "{:x}\r\n{event}\r\n", event.len());
            let _ = out.flush();
        }
        let _ = out.write_all(b"0\r\n\r\n");
        let _ = out.flush();
    }
}

use stub::McpStub;

/// A stream-json user message line.
fn user_line(text: &str) -> String {
    json!({
        "type": "user",
        "message": { "role": "user", "content": [{ "type": "text", "text": text }] },
    })
    .to_string()
}

/// A brief with the scenario in a fenced block, as Briareu's prompts carry it.
fn brief(scenario: &Value) -> String {
    format!(
        "Goal: do the thing.\n\n```fake-agent-scenario\n{}\n```\n",
        serde_json::to_string_pretty(scenario).unwrap()
    )
}

fn write_mcp_config(dir: &Path, url: &str, token: &str) -> String {
    let path = dir.join("mcp.json");
    let config = json!({
        "mcpServers": {
            "briareu": {
                "type": "http",
                "url": url,
                "headers": { "Authorization": format!("Bearer {token}") },
            }
        }
    });
    std::fs::write(&path, config.to_string()).unwrap();
    format!("--mcp-config={}", path.display())
}

fn json_lines(bytes: &[u8]) -> Vec<Value> {
    stdout_lines_of(bytes)
        .into_iter()
        .map(|line| serde_json::from_slice(line).expect("stdout line is JSON"))
        .collect()
}

fn stdout_lines_of(bytes: &[u8]) -> Vec<&[u8]> {
    bytes
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty())
        .collect()
}

fn line_kind(line: &Value) -> String {
    match line["type"].as_str().unwrap_or("") {
        "system" => "init".to_owned(),
        "assistant" => match line["message"]["content"][0]["type"].as_str() {
            Some("tool_use") => "tool_use".to_owned(),
            _ => "text".to_owned(),
        },
        "user" => "tool_result".to_owned(),
        other => other.to_owned(),
    }
}

fn kinds(lines: &[Value]) -> Vec<String> {
    lines.iter().map(line_kind).collect()
}

fn stderr_prefixed(output: &Output, prefix: &str) -> Vec<Value> {
    String::from_utf8_lossy(&output.stderr)
        .lines()
        .filter_map(|line| line.strip_prefix(prefix))
        .map(|rest| serde_json::from_str(rest.trim()).expect("echo line is JSON"))
        .collect()
}

/// Runs the fake agent in stream-json mode with all messages written up front.
fn run_stream(messages: &[String], extra_args: &[String], env: &[(&str, &Path)]) -> Output {
    let dir = tempfile::tempdir().unwrap();
    let mut command = Command::new(FAKE_AGENT);
    command
        .arg("--input-format=stream-json")
        .args(extra_args)
        .current_dir(dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (key, value) in env {
        command.env(key, value);
    }
    let mut child = command.spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    for message in messages {
        writeln!(stdin, "{message}").unwrap();
    }
    drop(stdin);
    child.wait_with_output().unwrap()
}

/// A running agent that tests talk to message by message.
struct Live {
    _dir: tempfile::TempDir,
    child: Child,
    stdin: Option<ChildStdin>,
    lines: mpsc::Receiver<Value>,
}

impl Live {
    fn start(extra_args: &[String]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut child = Command::new(FAKE_AGENT)
            .arg("--input-format=stream-json")
            .args(extra_args)
            .current_dir(dir.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().unwrap();
        let (sender, lines) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                let _ = sender.send(serde_json::from_str(&line).unwrap());
            }
        });
        Self {
            _dir: dir,
            child,
            stdin,
            lines,
        }
    }

    fn send(&mut self, text: &str) {
        let stdin = self.stdin.as_mut().unwrap();
        writeln!(stdin, "{}", user_line(text)).unwrap();
        stdin.flush().unwrap();
    }

    fn next_line(&self, wait: Duration) -> Option<Value> {
        self.lines.recv_timeout(wait).ok()
    }

    fn close_stdin(&mut self) {
        self.stdin = None;
    }

    fn finish(&mut self) -> ExitStatus {
        self.close_stdin();
        self.child.wait().unwrap()
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn reads_the_scenario_from_a_fenced_block_in_the_first_message() {
    let scenario = json!({ "steps": [
        { "say": { "text": "hello" } },
        { "end_turn": { "cost_usd": 0.25 } },
    ]});

    let output = run_stream(&[user_line(&brief(&scenario))], &[], &[]);

    assert!(output.status.success(), "{output:?}");
    let lines = json_lines(&output.stdout);
    assert_eq!(kinds(&lines), ["init", "text", "result"]);
    assert_eq!(lines[0]["session_id"], "fake-session");
    assert_eq!(lines[1]["message"]["content"][0]["text"], "hello");
    assert_eq!(lines[2]["result"], "hello");
    assert_eq!(lines[2]["total_cost_usd"], 0.25);
    assert_eq!(lines[2]["is_error"], false);
}

#[test]
fn a_stream_json_brief_without_a_block_is_not_a_scenario() {
    let output = run_stream(&[user_line("just a goal")], &[], &[]);

    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("not a scenario"));
}

#[test]
fn turns_follow_the_messages_and_totals_add_up() {
    let scenario = json!({
        "echo_input": true,
        "session_id": "sess-1",
        "steps": [
            { "say": { "text": "plan" } },
            { "end_turn": { "cost_usd": 0.25 } },
            { "wait": { "contains": "plan_approved" } },
            { "say": { "text": "dispatched" } },
            { "end_turn": { "cost_usd": 0.5, "is_error": true } },
        ],
    });
    let approved = "[briareu plan_approved #1]\nGo ahead.";

    let output = run_stream(
        &[user_line(&brief(&scenario)), user_line(approved)],
        &[],
        &[],
    );

    assert!(output.status.success(), "{output:?}");
    let lines = json_lines(&output.stdout);
    assert_eq!(
        kinds(&lines),
        ["init", "text", "result", "init", "text", "result"]
    );
    assert!(lines.iter().all(|line| line["session_id"] == "sess-1"));
    let (first, second) = (&lines[2], &lines[5]);
    assert_eq!(first["total_cost_usd"], 0.25);
    assert_eq!(second["total_cost_usd"], 0.75);
    assert_eq!(second["is_error"], true);
    // Totals in modelUsage are cumulative, the turn's own usage is not.
    let usage_of = |line: &Value| line["modelUsage"]["claude-fake-1"].clone();
    assert_eq!(usage_of(second)["costUSD"], 0.75);
    assert_eq!(
        usage_of(second)["outputTokens"].as_u64().unwrap(),
        2 * usage_of(first)["outputTokens"].as_u64().unwrap()
    );
    assert_eq!(first["usage"], second["usage"]);

    let echoed = stderr_prefixed(&output, "fake-agent-input ");
    assert_eq!(echoed.len(), 2);
    assert!(
        echoed[0]["text"]
            .as_str()
            .unwrap()
            .contains("Goal: do the thing.")
    );
    assert_eq!(echoed[1]["text"], approved);
}

#[test]
fn a_wait_holds_the_turn_until_enough_matching_messages_arrive() {
    let scenario = json!({ "steps": [
        { "wait": { "contains": "go", "count": 2 } },
        { "say": { "text": "started" } },
        { "end_turn": {} },
    ]});
    let mut agent = Live::start(&[]);

    agent
        .stdin
        .as_mut()
        .unwrap()
        .write_all(user_line(&brief(&scenario)).as_bytes())
        .unwrap();
    agent.stdin.as_mut().unwrap().write_all(b"\n").unwrap();
    agent.send("go one");
    assert!(
        agent.next_line(Duration::from_millis(400)).is_none(),
        "one match is not enough"
    );
    agent.send("something else");
    assert!(agent.next_line(Duration::from_millis(300)).is_none());
    agent.send("go two");

    let init = agent
        .next_line(Duration::from_secs(5))
        .expect("a turn starts");
    assert_eq!(line_kind(&init), "init");
    assert_eq!(
        line_kind(&agent.next_line(Duration::from_secs(5)).unwrap()),
        "text"
    );
    assert_eq!(
        line_kind(&agent.next_line(Duration::from_secs(5)).unwrap()),
        "result"
    );
    assert!(agent.finish().success());
}

#[test]
fn a_wait_ends_the_process_quietly_when_stdin_closes() {
    let scenario = json!({ "steps": [
        { "wait": { "contains": "never" } },
        { "say": { "text": "unreachable" } },
    ]});

    let output = run_stream(&[user_line(&brief(&scenario))], &[], &[]);

    assert!(output.status.success(), "{output:?}");
    assert!(output.stdout.is_empty());
}

#[test]
fn stays_alive_after_the_steps_until_stdin_closes() {
    let scenario = json!({ "steps": [{ "say": { "text": "done" } }] });
    let mut agent = Live::start(&[]);
    agent
        .stdin
        .as_mut()
        .unwrap()
        .write_all(user_line(&brief(&scenario)).as_bytes())
        .unwrap();
    agent.stdin.as_mut().unwrap().write_all(b"\n").unwrap();

    assert_eq!(
        line_kind(&agent.next_line(Duration::from_secs(5)).unwrap()),
        "init"
    );
    assert_eq!(
        line_kind(&agent.next_line(Duration::from_secs(5)).unwrap()),
        "text"
    );
    thread::sleep(Duration::from_millis(300));
    assert!(
        agent.child.try_wait().unwrap().is_none(),
        "waiting for stdin to close"
    );

    assert!(agent.finish().success());
}

#[test]
fn calls_a_tool_over_http_with_the_handshake_and_correlation_ids() {
    let stub = McpStub::start(0);
    let dir = tempfile::tempdir().unwrap();
    let config = write_mcp_config(dir.path(), &stub.url(), stub::TOKEN);
    let scenario = json!({ "steps": [
        { "call": { "tool": "get_status", "arguments": { "include_briefs": true } } },
        { "end_turn": {} },
    ]});

    let output = run_stream(&[user_line(&brief(&scenario))], &[config], &[]);

    assert!(output.status.success(), "{output:?}");
    let lines = json_lines(&output.stdout);
    assert_eq!(kinds(&lines), ["init", "tool_use", "tool_result", "result"]);
    let init = &lines[0];
    assert_eq!(init["mcp_servers"][0]["name"], "briareu");
    assert_eq!(init["mcp_servers"][0]["status"], "connected");
    let tools = init["tools"].as_array().unwrap();
    assert!(tools.contains(&json!("mcp__briareu__get_status")));
    assert!(tools.contains(&json!("mcp__briareu__ask_leader")));

    let tool_use = &lines[1]["message"]["content"][0];
    assert_eq!(tool_use["name"], "mcp__briareu__get_status");
    assert_eq!(tool_use["input"], json!({ "include_briefs": true }));
    let tool_use_id = tool_use["id"].as_str().unwrap();
    let result_block = &lines[2]["message"]["content"][0];
    assert_eq!(result_block["tool_use_id"], tool_use_id);
    assert!(result_block.get("is_error").is_none());
    let text = result_block["content"][0]["text"].as_str().unwrap();
    let echoed: Value = serde_json::from_str(text).unwrap();
    assert_eq!(echoed["called"], "get_status");
    assert_eq!(lines[2]["tool_use_result"], result_block["content"]);

    assert_eq!(
        stub.methods(),
        [
            "server/discover",
            "initialize",
            "notifications/initialized",
            "tools/list",
            "tools/call"
        ]
    );
    let requests = stub.requests();
    assert!(requests.iter().all(|request| request.status / 100 == 2));
    assert_eq!(requests[1].body["params"]["protocolVersion"], "2025-11-25");
    assert_eq!(
        requests[0].header("authorization"),
        Some(&*format!("Bearer {}", stub::TOKEN))
    );
    assert_eq!(requests[0].header("origin"), None);
    assert!(
        requests[0]
            .header("accept")
            .unwrap()
            .contains("text/event-stream")
    );
    // After `initialize` the session and protocol headers are sent.
    assert_eq!(requests[3].header("mcp-session-id"), Some("stub-session"));
    assert_eq!(
        requests[4].header("mcp-protocol-version"),
        Some("2025-11-25")
    );
    let call = &requests[4].body["params"];
    assert_eq!(call["_meta"]["claudecode/toolUseId"], tool_use_id);
    assert!(call["_meta"]["progressToken"].is_number());
    assert_eq!(call["name"], "get_status");

    let responses = stderr_prefixed(&output, "fake-agent-mcp ");
    let methods: Vec<_> = responses
        .iter()
        .map(|r| r["method"].as_str().unwrap())
        .collect();
    assert_eq!(
        methods,
        [
            "server/discover",
            "initialize",
            "notifications/initialized",
            "tools/list",
            "tools/call"
        ]
    );
    assert_eq!(responses[4]["status"], 200);
    assert_eq!(responses[4]["body"]["result"]["content"][0]["type"], "text");
}

#[test]
fn echoes_progress_notifications_from_an_sse_response() {
    let stub = McpStub::start(3);
    let dir = tempfile::tempdir().unwrap();
    let config = write_mcp_config(dir.path(), &stub.url(), stub::TOKEN);
    let scenario = json!({ "steps": [
        { "call": { "tool": "ask_leader", "arguments": { "question": "which license?" } } },
        { "end_turn": {} },
    ]});

    let output = run_stream(&[user_line(&brief(&scenario))], &[config], &[]);

    assert!(output.status.success(), "{output:?}");
    let progress = stderr_prefixed(&output, "fake-agent-progress ");
    assert_eq!(progress.len(), 3);
    let token = stub.requests().last().unwrap().body["params"]["_meta"]["progressToken"].clone();
    for (index, line) in progress.iter().enumerate() {
        assert_eq!(line["token"], token);
        assert_eq!(line["progress"], index + 1);
    }
    let lines = json_lines(&output.stdout);
    assert_eq!(kinds(&lines), ["init", "tool_use", "tool_result", "result"]);
    let text = lines[2]["message"]["content"][0]["content"][0]["text"]
        .as_str()
        .unwrap();
    assert!(text.contains("which license?"));
}

#[test]
fn expect_checks_refusals_protocol_errors_and_successes() {
    let stub = McpStub::start(0);
    let dir = tempfile::tempdir().unwrap();
    let config = write_mcp_config(dir.path(), &stub.url(), stub::TOKEN);

    let passes = json!({ "steps": [
        { "call": { "tool": "refused", "expect": "error" } },
        { "call": { "tool": "boom", "expect": "error" } },
        { "call": { "tool": "refused", "expect": "any" } },
        { "call": { "tool": "get_status", "expect": "any" } },
        { "call": { "tool": "get_status", "expect": "ok" } },
    ]});
    let output = run_stream(
        &[user_line(&brief(&passes))],
        std::slice::from_ref(&config),
        &[],
    );
    assert!(output.status.success(), "{output:?}");
    let lines = json_lines(&output.stdout);
    let results: Vec<_> = lines
        .iter()
        .filter(|l| line_kind(l) == "tool_result")
        .collect();
    assert_eq!(results[0]["message"]["content"][0]["is_error"], true);
    assert_eq!(
        results[0]["message"]["content"][0]["content"][0]["text"],
        "refused: not now"
    );
    let boom = results[1]["message"]["content"][0]["content"][0]["text"]
        .as_str()
        .unwrap();
    assert!(boom.contains("bad arguments"), "{boom}");
    assert!(
        results[3]["message"]["content"][0]
            .get("is_error")
            .is_none()
    );

    // The default is `ok`: a refusal fails the run, after its lines were printed.
    let fails = json!({ "steps": [{ "call": { "tool": "refused" } }] });
    let output = run_stream(
        &[user_line(&brief(&fails))],
        std::slice::from_ref(&config),
        &[],
    );
    assert_eq!(output.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&output.stderr).contains("expected to succeed"));
    assert_eq!(
        kinds(&json_lines(&output.stdout)),
        ["init", "tool_use", "tool_result"]
    );

    let fails = json!({ "steps": [{ "call": { "tool": "get_status", "expect": "error" } }] });
    let output = run_stream(&[user_line(&brief(&fails))], &[config], &[]);
    assert_eq!(output.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&output.stderr).contains("expected to fail"));
}

#[test]
fn a_wrong_token_is_refused_and_reported_as_a_failed_server() {
    let stub = McpStub::start(0);
    let dir = tempfile::tempdir().unwrap();
    let config = write_mcp_config(dir.path(), &stub.url(), stub::TOKEN);
    let scenario = json!({
        "mcp_token_override": "not-the-token",
        "steps": [{ "call": { "tool": "get_status", "expect": "error" } }],
    });

    let output = run_stream(&[user_line(&brief(&scenario))], &[config], &[]);

    assert!(output.status.success(), "{output:?}");
    let lines = json_lines(&output.stdout);
    assert_eq!(lines[0]["mcp_servers"][0]["status"], "failed");
    let requests = stub.requests();
    assert!(!requests.is_empty());
    assert!(requests.iter().all(|r| r.status == 401));
    assert!(
        requests
            .iter()
            .all(|r| r.header("authorization") == Some("Bearer not-the-token"))
    );
    let result = &lines[2]["message"]["content"][0];
    assert_eq!(result["is_error"], true);
    assert!(
        result["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("HTTP 401")
    );
}

#[test]
fn an_origin_header_is_sent_when_asked_for() {
    let stub = McpStub::start(0);
    let dir = tempfile::tempdir().unwrap();
    let config = write_mcp_config(dir.path(), &stub.url(), stub::TOKEN);
    let scenario = json!({
        "mcp_origin": "http://evil.example",
        "steps": [{ "call": { "tool": "get_status", "expect": "error" } }],
    });

    let output = run_stream(&[user_line(&brief(&scenario))], &[config], &[]);

    assert!(output.status.success(), "{output:?}");
    let requests = stub.requests();
    assert!(
        requests
            .iter()
            .all(|r| r.header("origin") == Some("http://evil.example"))
    );
    assert!(requests.iter().all(|r| r.status == 403));
}

#[test]
fn a_call_without_an_mcp_config_fails_the_run() {
    let scenario = json!({ "steps": [{ "call": { "tool": "get_status" } }] });

    let output = run_stream(&[user_line(&brief(&scenario))], &[], &[]);

    assert_eq!(output.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&output.stderr).contains("--mcp-config"));
}

#[test]
fn worker_mode_runs_steps_from_a_one_shot_brief() {
    let stub = McpStub::start(2);
    let dir = tempfile::tempdir().unwrap();
    let config = write_mcp_config(dir.path(), &stub.url(), stub::TOKEN);
    let scenario = json!({
        "echo_input": true,
        "steps": [
            { "call": { "tool": "ask_leader", "arguments": { "question": "license?" } } },
            { "say": { "text": "thanks" } },
            { "end_turn": { "cost_usd": 0.01 } },
        ],
    });
    let text = format!("You are a worker.\n> {}\n", "quoted line");
    let text = format!("{text}\n{}", brief(&scenario));

    let mut child = Command::new(FAKE_AGENT)
        .arg(&config)
        .current_dir(dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(text.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();

    assert!(output.status.success(), "{output:?}");
    let lines = json_lines(&output.stdout);
    assert_eq!(
        kinds(&lines),
        ["init", "tool_use", "tool_result", "text", "result"]
    );
    assert_eq!(
        lines[1]["message"]["content"][0]["name"],
        "mcp__briareu__ask_leader"
    );
    assert_eq!(stderr_prefixed(&output, "fake-agent-progress ").len(), 2);
    let input = stderr_prefixed(&output, "fake-agent-input ");
    assert_eq!(input.len(), 1);
    assert_eq!(input[0]["text"], text);
}

#[test]
fn the_exit_step_stops_with_its_code_and_hang_waits_to_be_killed() {
    let scenario = json!({ "steps": [
        { "say": { "text": "bye" } },
        { "exit": { "code": 5 } },
        { "say": { "text": "unreachable" } },
    ]});
    let output = run_stream(&[user_line(&brief(&scenario))], &[], &[]);
    assert_eq!(output.status.code(), Some(5));
    assert_eq!(kinds(&json_lines(&output.stdout)), ["init", "text"]);

    let scenario = json!({ "steps": [{ "say": { "text": "stuck" } }, "hang"] });
    let mut agent = Live::start(&[]);
    agent
        .stdin
        .as_mut()
        .unwrap()
        .write_all(user_line(&brief(&scenario)).as_bytes())
        .unwrap();
    agent.stdin.as_mut().unwrap().write_all(b"\n").unwrap();
    assert_eq!(
        line_kind(&agent.next_line(Duration::from_secs(5)).unwrap()),
        "init"
    );
    assert_eq!(
        line_kind(&agent.next_line(Duration::from_secs(5)).unwrap()),
        "text"
    );
    agent.close_stdin();
    thread::sleep(Duration::from_millis(300));
    assert!(
        agent.child.try_wait().unwrap().is_none(),
        "hangs even without stdin"
    );
    agent.child.kill().unwrap();
    assert!(!agent.child.wait().unwrap().success());
}

#[test]
fn unknown_scenario_and_step_fields_are_rejected() {
    for scenario in [
        json!({ "steps": [{ "say": { "txt": "typo" } }] }),
        json!({ "steps": [{ "sing": {} }] }),
        json!({ "stepz": [] }),
    ] {
        let output = run_stream(&[user_line(&brief(&scenario))], &[], &[]);
        assert_eq!(output.status.code(), Some(2), "{scenario}");
    }
}

fn resume_scenario(state_dir: &Path) -> Value {
    json!({
        "session_id": "sess-abc",
        "state_dir": state_dir,
        "stderr": ["first run only"],
        "steps": [
            { "say": { "text": "first" } },
            { "end_turn": { "cost_usd": 0.1 } },
        ],
        "resume_steps": [
            { "wait": { "contains": "restarted" } },
            { "say": { "text": "second" } },
            { "end_turn": { "cost_usd": 0.2 } },
        ],
    })
}

#[test]
fn a_resumed_run_loads_the_stored_scenario_and_continues_the_totals() {
    let state = tempfile::tempdir().unwrap();

    let first = run_stream(
        &[user_line(&brief(&resume_scenario(state.path())))],
        &[],
        &[],
    );
    assert!(first.status.success(), "{first:?}");
    assert!(state.path().join("sess-abc.json").is_file());
    let lines = json_lines(&first.stdout);
    assert_eq!(lines[0]["session_id"], "sess-abc");
    assert!(String::from_utf8_lossy(&first.stderr).contains("first run only"));

    // The restart message carries no scenario: the state directory comes from the environment.
    let args = ["--resume=sess-abc".to_owned()];
    let message = user_line("[briareu restarted #4]");
    let second = run_stream(
        std::slice::from_ref(&message),
        &args,
        &[("FAKE_AGENT_STATE_DIR", state.path())],
    );

    assert!(second.status.success(), "{second:?}");
    let lines = json_lines(&second.stdout);
    assert_eq!(kinds(&lines), ["init", "text", "result"]);
    assert_eq!(lines[0]["session_id"], "sess-abc");
    assert_eq!(lines[2]["result"], "second");
    let total = lines[2]["total_cost_usd"].as_f64().unwrap();
    assert!((total - 0.3).abs() < 1e-9, "{total}");
    assert_eq!(
        lines[2]["modelUsage"]["claude-fake-1"]["costUSD"],
        lines[2]["total_cost_usd"]
    );
    // Nothing of the first run happens again.
    assert!(!String::from_utf8_lossy(&second.stderr).contains("first run only"));

    // A message can name the state directory itself instead.
    let named = format!(
        "restarted\n```fake-agent-scenario\n{}\n```",
        json!({ "state_dir": state.path() })
    );
    let third = run_stream(&[user_line(&named)], &args, &[]);
    assert!(third.status.success(), "{third:?}");
    let lines = json_lines(&third.stdout);
    let total = lines[2]["total_cost_usd"].as_f64().unwrap();
    assert!((total - 0.5).abs() < 1e-9, "{total}");
}

#[test]
fn resuming_an_unknown_session_is_not_a_scenario() {
    let state = tempfile::tempdir().unwrap();

    let output = run_stream(
        &[user_line("restarted")],
        &["--resume=nope".to_owned()],
        &[("FAKE_AGENT_STATE_DIR", state.path())],
    );

    assert_eq!(output.status.code(), Some(2));
}

// ---------------------------------------------------------------------------------------------
// HTTP hooks from `--settings`.
// ---------------------------------------------------------------------------------------------

mod hook_stub {
    //! A server for the hook endpoints: answers `/pre-tool-use` with what the test set and every
    //! other route with an empty 2xx, and records every request.

    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{SocketAddr, TcpListener, TcpStream};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::thread::{self, JoinHandle};

    use serde_json::Value;

    pub const TOKEN: &str = "hook-token";

    /// One answer: a status and a body.
    #[derive(Debug, Clone)]
    pub struct Answer(pub u16, pub String);

    impl Answer {
        pub fn empty() -> Self {
            Self(200, String::new())
        }

        pub fn deny(reason: &str) -> Self {
            Self(
                200,
                serde_json::json!({ "hookSpecificOutput": {
                    "hookEventName": "PreToolUse",
                    "permissionDecision": "deny",
                    "permissionDecisionReason": reason,
                } })
                .to_string(),
            )
        }
    }

    #[derive(Debug, Clone)]
    pub struct Hit {
        pub path: String,
        pub authorized: bool,
        pub body: Value,
    }

    pub struct HookStub {
        addr: SocketAddr,
        hits: Arc<Mutex<Vec<Hit>>>,
        stop: Arc<AtomicBool>,
        accept: Option<JoinHandle<()>>,
    }

    impl HookStub {
        pub fn start(pre: Answer) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            let hits = Arc::new(Mutex::new(Vec::new()));
            let stop = Arc::new(AtomicBool::new(false));
            let accept = {
                let hits = Arc::clone(&hits);
                let stop = Arc::clone(&stop);
                thread::spawn(move || {
                    let mut handlers = Vec::new();
                    for stream in listener.incoming() {
                        if stop.load(Ordering::SeqCst) {
                            break;
                        }
                        let Ok(stream) = stream else { continue };
                        let hits = Arc::clone(&hits);
                        let pre = pre.clone();
                        handlers.push(thread::spawn(move || handle(stream, &pre, &hits)));
                    }
                    for handler in handlers {
                        let _ = handler.join();
                    }
                })
            };
            Self {
                addr,
                hits,
                stop,
                accept: Some(accept),
            }
        }

        pub fn base_url(&self) -> String {
            format!("http://{}", self.addr)
        }

        pub fn hits(&self) -> Vec<Hit> {
            self.hits.lock().unwrap().clone()
        }

        pub fn paths(&self) -> Vec<String> {
            self.hits().into_iter().map(|hit| hit.path).collect()
        }
    }

    impl Drop for HookStub {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            let _ = TcpStream::connect(self.addr);
            if let Some(accept) = self.accept.take() {
                let _ = accept.join();
            }
        }
    }

    fn handle(stream: TcpStream, pre: &Answer, hits: &Mutex<Vec<Hit>>) {
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        let path = line.split_whitespace().nth(1).unwrap_or("").to_owned();
        let mut length = 0usize;
        let mut authorized = false;
        loop {
            line.clear();
            reader.read_line(&mut line).unwrap();
            let header = line.trim_end();
            if header.is_empty() {
                break;
            }
            if let Some((name, value)) = header.split_once(':') {
                let value = value.trim();
                match name.to_ascii_lowercase().as_str() {
                    "content-length" => length = value.parse().unwrap(),
                    "authorization" => authorized = value == format!("Bearer {TOKEN}"),
                    _ => {}
                }
            }
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        hits.lock().unwrap().push(Hit {
            path: path.clone(),
            authorized,
            body: serde_json::from_slice(&body).unwrap_or(Value::Null),
        });
        let Answer(status, text) = if path == "/pre-tool-use" {
            pre.clone()
        } else {
            Answer::empty()
        };
        let mut out = stream;
        let _ = write!(
            out,
            "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
            text.len()
        );
        let _ = out.flush();
    }
}

use hook_stub::{Answer, HookStub};

/// Claude Code's settings for the guard: the three Bash hooks of Design 7.2.
fn hook_settings(base_url: &str, on_failure: &str) -> Value {
    let hook = |route: &str, on_failure: &str| {
        json!([{ "matcher": "Bash", "hooks": [{
            "type": "http",
            "url": format!("{base_url}/{route}"),
            "headers": { "Authorization": format!("Bearer {}", hook_stub::TOKEN) },
            "timeout": 5,
            "onFailure": on_failure,
        }] }])
    };
    json!({
        "disableAllHooks": false,
        "hooks": {
            "PreToolUse": hook("pre-tool-use", on_failure),
            "PostToolUse": hook("post-tool-use", "continue"),
            "PostToolUseFailure": hook("post-tool-use-failure", "continue"),
        }
    })
}

/// Runs one `bash` step (then ends the turn) with `settings` as `--settings=<file>`, `None`
/// meaning no such argument. `dir` holds the settings file and is where commands leave marks.
fn run_bash(dir: &Path, settings: Option<&Value>, bash: &Value) -> Output {
    let mut args = Vec::new();
    if let Some(settings) = settings {
        let path = dir.join("settings.json");
        std::fs::write(&path, settings.to_string()).unwrap();
        args.push(format!("--settings={}", path.display()));
    }
    let scenario = json!({ "steps": [
        { "bash": bash },
        { "end_turn": {} },
    ]});
    run_stream(&[user_line(&brief(&scenario))], &args, &[])
}

fn tool_result_block(lines: &[Value]) -> &Value {
    &lines[2]["message"]["content"][0]
}

#[test]
fn an_allowed_call_runs_between_pre_and_post_hooks() {
    let stub = HookStub::start(Answer::empty());
    let dir = tempfile::tempdir().unwrap();
    let bash = json!({ "command": "echo hello-post", "description": "Say hello" });
    let settings = hook_settings(&stub.base_url(), "block");

    let output = run_bash(dir.path(), Some(&settings), &bash);

    assert!(output.status.success(), "{output:?}");
    let lines = json_lines(&output.stdout);
    assert_eq!(kinds(&lines), ["init", "tool_use", "tool_result", "result"]);
    let block = &lines[1]["message"]["content"][0];
    assert_eq!(block["name"], "Bash");
    assert_eq!(block["input"]["command"], "echo hello-post");
    assert_eq!(block["input"]["description"], "Say hello");
    assert_eq!(tool_result_block(&lines)["content"], "hello-post");
    assert_eq!(tool_result_block(&lines)["is_error"], false);
    assert_eq!(
        lines[2]["tool_use_result"],
        json!({
            "stdout": "hello-post", "stderr": "", "interrupted": false,
            "isImage": false, "noOutputExpected": false,
        })
    );
    assert_eq!(
        lines[2]["tool_result_meta"][0]["permission_decision"]["source"],
        "hook"
    );
    assert_eq!(lines[3]["permission_denials"], json!([]));

    assert_eq!(stub.paths(), ["/pre-tool-use", "/post-tool-use"]);
    let hits = stub.hits();
    assert!(hits.iter().all(|hit| hit.authorized), "bearer token sent");
    let tool_use_id = block["id"].as_str().unwrap();
    let pre = &hits[0].body;
    assert_eq!(pre["hook_event_name"], "PreToolUse");
    assert_eq!(pre["tool_name"], "Bash");
    assert_eq!(pre["tool_input"]["command"], "echo hello-post");
    assert_eq!(pre["tool_use_id"], tool_use_id);
    assert_eq!(pre["session_id"], "fake-session");
    assert_eq!(pre["permission_mode"], "acceptEdits");
    assert!(pre["cwd"].as_str().is_some_and(|cwd| !cwd.is_empty()));
    assert!(pre.get("tool_response").is_none());
    let post = &hits[1].body;
    assert_eq!(post["hook_event_name"], "PostToolUse");
    assert_eq!(post["tool_use_id"], tool_use_id);
    assert_eq!(post["tool_response"]["stdout"], "hello-post");
    assert_eq!(post["tool_response"]["interrupted"], false);
    assert!(post.get("exit_code").is_none() && post.get("error").is_none());
    assert_eq!(stderr_prefixed(&output, "fake-agent-hook ").len(), 2);
}

#[test]
fn a_denied_call_does_not_run_and_reads_like_the_recorded_denial() {
    let stub = HookStub::start(Answer::deny("briareu test reason deny"));
    let dir = tempfile::tempdir().unwrap();
    let mark = dir.path().join("ran");
    let bash = json!({ "command": format!("touch {}", mark.display()) });
    let settings = hook_settings(&stub.base_url(), "block");

    let output = run_bash(dir.path(), Some(&settings), &bash);

    assert!(output.status.success(), "{output:?}");
    assert!(!mark.exists(), "a denied command must not run");
    let lines = json_lines(&output.stdout);
    assert_eq!(kinds(&lines), ["init", "tool_use", "tool_result", "result"]);
    let block = tool_result_block(&lines);
    assert_eq!(
        block["content"],
        "PreToolUse:Bash hook error: briareu test reason deny"
    );
    assert_eq!(block["is_error"], true);
    assert_eq!(
        lines[2]["tool_use_result"],
        "Error: PreToolUse:Bash hook error: briareu test reason deny"
    );
    let meta = &lines[2]["tool_result_meta"][0];
    assert_eq!(meta["non_execution_kind"], "permission-rule");
    assert_eq!(
        meta["permission_decision"],
        json!({ "decision": "reject", "source": "hook", "reason_type": "hook" })
    );
    assert!(
        lines
            .iter()
            .all(|line| line["subtype"] != "permission_denied"),
        "a hook denial has no permission_denied line"
    );
    let denials = lines[3]["permission_denials"].as_array().unwrap();
    assert_eq!(denials.len(), 1);
    assert_eq!(denials[0]["tool_name"], "Bash");
    assert_eq!(
        denials[0]["tool_use_id"],
        lines[1]["message"]["content"][0]["id"]
    );
    assert_eq!(
        stub.paths(),
        ["/pre-tool-use"],
        "no PostToolUse after a denial"
    );
}

#[test]
fn a_server_that_is_down_blocks_the_call_when_the_hook_says_block() {
    // A port nothing listens on: bind, note it, drop the listener.
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let base = format!("http://127.0.0.1:{port}");
    let dir = tempfile::tempdir().unwrap();
    let mark = dir.path().join("ran");
    let bash = json!({ "command": format!("touch {}", mark.display()) });

    let output = run_bash(dir.path(), Some(&hook_settings(&base, "block")), &bash);

    assert!(output.status.success(), "{output:?}");
    assert!(
        !mark.exists(),
        "the command must not run when the hook is down"
    );
    let lines = json_lines(&output.stdout);
    assert_eq!(kinds(&lines), ["init", "tool_use", "tool_result", "result"]);
    let block = tool_result_block(&lines);
    assert_eq!(block["is_error"], true);
    assert!(
        block["content"]
            .as_str()
            .unwrap()
            .starts_with("PreToolUse:Bash hook error: "),
        "{block}"
    );
    assert_eq!(lines[3]["permission_denials"].as_array().unwrap().len(), 1);
    let echoed = stderr_prefixed(&output, "fake-agent-hook ");
    assert_eq!(echoed[0]["status"], Value::Null);

    // The same server failure with `onFailure: "continue"` lets the command run.
    let output = run_bash(dir.path(), Some(&hook_settings(&base, "continue")), &bash);
    assert!(output.status.success(), "{output:?}");
    assert!(mark.exists());
    let lines = json_lines(&output.stdout);
    assert_eq!(tool_result_block(&lines)["is_error"], false);
}

#[test]
fn a_hook_error_status_or_unreadable_answer_blocks_the_call() {
    for answer in [
        Answer(500, "boom".to_owned()),
        Answer(200, "not json at all".to_owned()),
        Answer(404, String::new()),
    ] {
        let stub = HookStub::start(answer.clone());
        let dir = tempfile::tempdir().unwrap();
        let mark = dir.path().join("ran");
        let bash = json!({ "command": format!("touch {}", mark.display()) });
        let settings = hook_settings(&stub.base_url(), "block");

        let output = run_bash(dir.path(), Some(&settings), &bash);

        assert!(output.status.success(), "{output:?}");
        assert!(!mark.exists(), "{answer:?} must block");
        let lines = json_lines(&output.stdout);
        assert_eq!(tool_result_block(&lines)["is_error"], true, "{answer:?}");
        assert_eq!(stub.paths(), ["/pre-tool-use"]);
    }
}

#[test]
fn a_failing_command_calls_the_failure_hook_instead_of_post_tool_use() {
    let stub = HookStub::start(Answer::empty());
    let dir = tempfile::tempdir().unwrap();
    let bash = json!({ "command": "echo out; echo err >&2; exit 3" });
    let settings = hook_settings(&stub.base_url(), "block");

    let output = run_bash(dir.path(), Some(&settings), &bash);

    assert!(output.status.success(), "{output:?}");
    let lines = json_lines(&output.stdout);
    let block = tool_result_block(&lines);
    assert_eq!(block["is_error"], true);
    assert_eq!(block["content"], "Exit code 3\nout\nerr");
    assert_eq!(lines[2]["tool_use_result"], "Error: Exit code 3\nout\nerr");
    assert_eq!(
        lines[2]["tool_result_meta"][0]["permission_decision"]["source"],
        "hook"
    );
    assert_eq!(
        lines[3]["permission_denials"],
        json!([]),
        "a command that failed was not denied"
    );
    assert_eq!(stub.paths(), ["/pre-tool-use", "/post-tool-use-failure"]);
    let failure = &stub.hits()[1].body;
    assert_eq!(failure["hook_event_name"], "PostToolUseFailure");
    assert_eq!(failure["error"], "Exit code 3\nout\nerr");
    assert_eq!(failure["is_interrupt"], false);
    assert!(failure.get("tool_response").is_none());
}

#[test]
fn skip_hooks_runs_the_command_without_calling_any_hook() {
    let stub = HookStub::start(Answer::deny("must never be asked"));
    let dir = tempfile::tempdir().unwrap();
    let mark = dir.path().join("ran");
    let bash = json!({ "command": format!("touch {}", mark.display()), "skip_hooks": true });
    let settings = hook_settings(&stub.base_url(), "block");

    let output = run_bash(dir.path(), Some(&settings), &bash);

    assert!(output.status.success(), "{output:?}");
    assert!(mark.exists(), "the command ran");
    assert!(stub.hits().is_empty(), "no hook was called");
    let lines = json_lines(&output.stdout);
    assert_eq!(tool_result_block(&lines)["is_error"], false);
    assert_eq!(
        lines[2]["tool_result_meta"][0]["permission_decision"]["source"], "config",
        "the hook did not decide"
    );
}

#[test]
fn without_settings_or_with_hooks_disabled_a_bash_step_just_runs() {
    let stub = HookStub::start(Answer::deny("never asked"));
    let dir = tempfile::tempdir().unwrap();
    let bash = json!({ "command": "echo plain" });

    let none = run_bash(dir.path(), None, &bash);
    assert!(none.status.success(), "{none:?}");
    let lines = json_lines(&none.stdout);
    assert_eq!(tool_result_block(&lines)["content"], "plain");

    let mut settings = hook_settings(&stub.base_url(), "block");
    settings["disableAllHooks"] = json!(true);
    let disabled = run_bash(dir.path(), Some(&settings), &bash);
    assert!(disabled.status.success(), "{disabled:?}");
    let lines = json_lines(&disabled.stdout);
    assert_eq!(tool_result_block(&lines)["content"], "plain");
    assert!(stub.hits().is_empty());
}

#[test]
fn the_payload_carries_the_permission_mode_of_the_arguments() {
    let stub = HookStub::start(Answer::empty());
    let dir = tempfile::tempdir().unwrap();
    let settings = dir.path().join("settings.json");
    let text = hook_settings(&stub.base_url(), "block").to_string();
    std::fs::write(&settings, text).unwrap();
    let scenario = json!({ "steps": [{ "bash": { "command": "true" } }] });

    let output = run_stream(
        &[user_line(&brief(&scenario))],
        &[
            format!("--settings={}", settings.display()),
            "--permission-mode=bypassPermissions".to_owned(),
        ],
        &[],
    );

    assert!(output.status.success(), "{output:?}");
    assert_eq!(stub.hits()[0].body["permission_mode"], "bypassPermissions");
}

#[test]
fn an_unreadable_settings_file_fails_the_run() {
    let dir = tempfile::tempdir().unwrap();
    let scenario = json!({ "steps": [{ "bash": { "command": "true" } }] });
    let missing = dir.path().join("missing.json");

    let output = run_stream(
        &[user_line(&brief(&scenario))],
        &[format!("--settings={}", missing.display())],
        &[],
    );

    assert_eq!(output.status.code(), Some(3), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stderr).contains("cannot read settings"));
}

// ---- hooks around a replayed fixture ---------------------------------------------------------

/// Replays `bash_tool.jsonl` with `settings` as `--settings=<file>`.
fn replay_bash_fixture(dir: &Path, settings: &Value) -> Output {
    let path = dir.join("settings.json");
    std::fs::write(&path, settings.to_string()).unwrap();
    let arg = format!("--settings={}", path.display());
    spawn(
        &json!({ "fixture": fixture("bash_tool.jsonl") }),
        dir,
        &[&arg],
    )
    .wait_with_output()
    .unwrap()
}

#[test]
fn a_replayed_bash_call_runs_the_hooks_around_the_recorded_result() {
    let stub = HookStub::start(Answer::empty());
    let dir = tempfile::tempdir().unwrap();

    let output = replay_bash_fixture(dir.path(), &hook_settings(&stub.base_url(), "block"));

    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        output.stdout,
        std::fs::read(fixture("bash_tool.jsonl")).unwrap()
    );
    assert_eq!(stub.paths(), ["/pre-tool-use", "/post-tool-use"]);
    let hits = stub.hits();
    assert_eq!(hits[0].body["hook_event_name"], "PreToolUse");
    assert_eq!(
        hits[0].body["tool_input"]["command"],
        "printf 'hello orquestra\\n' > hello.txt && cat hello.txt"
    );
    assert_eq!(hits[1].body["hook_event_name"], "PostToolUse");
    assert_eq!(hits[1].body["tool_use_id"], hits[0].body["tool_use_id"]);
}

#[test]
fn a_denied_replayed_call_gets_the_recorded_denial_in_place_of_its_result() {
    let stub = HookStub::start(Answer::deny("no pushing"));
    let dir = tempfile::tempdir().unwrap();

    let output = replay_bash_fixture(dir.path(), &hook_settings(&stub.base_url(), "block"));

    assert!(output.status.success(), "{output:?}");
    let lines = json_lines(&output.stdout);
    let denied = lines
        .iter()
        .find(|line| line["tool_result_meta"][0]["permission_decision"]["decision"] == "reject")
        .expect("a denial line");
    let block = &denied["message"]["content"][0];
    assert_eq!(block["content"], "PreToolUse:Bash hook error: no pushing");
    assert_eq!(block["is_error"], true);
    assert_eq!(
        denied["tool_result_meta"][0]["permission_decision"]["source"],
        "hook"
    );
    assert_eq!(
        stub.paths(),
        ["/pre-tool-use"],
        "no post hook after a denial"
    );
}

#[test]
fn a_replayed_call_is_blocked_when_the_hook_server_is_down() {
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let dir = tempfile::tempdir().unwrap();

    let output = replay_bash_fixture(
        dir.path(),
        &hook_settings(&format!("http://127.0.0.1:{port}"), "block"),
    );

    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("PreToolUse:Bash hook error"), "{text}");
}

#[test]
fn a_replay_without_settings_or_hooks_is_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let plain = spawn(
        &json!({ "fixture": fixture("bash_tool.jsonl") }),
        dir.path(),
        &[],
    )
    .wait_with_output()
    .unwrap();
    let mut disabled = hook_settings("http://127.0.0.1:9", "block");
    disabled["disableAllHooks"] = json!(true);

    let off = replay_bash_fixture(dir.path(), &disabled);

    let recorded = std::fs::read(fixture("bash_tool.jsonl")).unwrap();
    assert_eq!(plain.stdout, recorded);
    assert_eq!(off.stdout, recorded);
}

// ---------------------------------------------------------------------------------------------
// Mine: arguments, `init` lists, `monitor` and `agent` steps, rewrites, several `result` lines.
// ---------------------------------------------------------------------------------------------

/// The arguments a Mine worker launch passes (the parts the fake agent looks at or echoes).
fn mine_args() -> Vec<String> {
    [
        "--setting-sources=user,project,local",
        "--tools=Bash,Read,Monitor,Agent",
        "--disallowedTools=mcp__briareu__propose_plan",
        "--permission-mode=acceptEdits",
    ]
    .iter()
    .map(|arg| (*arg).to_owned())
    .collect()
}

/// Hook settings whose three hooks share `matcher`.
fn matcher_settings(base_url: &str, matcher: &str) -> Value {
    let mut settings = hook_settings(base_url, "block");
    for event in ["PreToolUse", "PostToolUse", "PostToolUseFailure"] {
        settings["hooks"][event][0]["matcher"] = json!(matcher);
    }
    settings
}

/// Runs `scenario` with `settings` as `--settings=<file>` (written in `dir`) and `args`.
fn run_steps(dir: &Path, settings: &Value, args: &[String], scenario: &Value) -> Output {
    let path = dir.join("settings.json");
    std::fs::write(&path, settings.to_string()).unwrap();
    let mut all = vec![format!("--settings={}", path.display())];
    all.extend_from_slice(args);
    run_stream(&[user_line(&brief(scenario))], &all, &[])
}

/// The `subtype` of a `system` line, else its `type`.
fn subtype_or_type(line: &Value) -> &str {
    match line["type"].as_str().unwrap() {
        "system" => line["subtype"].as_str().unwrap(),
        other => other,
    }
}

#[test]
fn a_mine_launch_echoes_its_arguments_and_reports_the_configuration_lists() {
    let scenario = json!({ "echo_invocation": true, "steps": [{ "say": { "text": "hi" } }] });

    let output = run_stream(&[user_line(&brief(&scenario))], &mine_args(), &[]);

    assert!(output.status.success(), "{output:?}");
    let invocation = stderr_prefixed(&output, "fake-agent-invocation ");
    let echoed = invocation[0]["args"].as_array().unwrap();
    for arg in mine_args() {
        assert!(echoed.contains(&json!(arg)), "{arg} echoed: {echoed:?}");
    }
    let init = &json_lines(&output.stdout)[0];
    for key in ["agents", "skills", "plugins", "slash_commands"] {
        assert_eq!(init[key], json!([]), "{key}");
    }
}

#[test]
fn an_isolated_launch_has_no_configuration_lists_in_init() {
    let scenario = json!({ "steps": [{ "say": { "text": "hi" } }] });

    let output = run_stream(
        &[user_line(&brief(&scenario))],
        &["--setting-sources=project".to_owned()],
        &[],
    );

    let init = &json_lines(&output.stdout)[0];
    for key in ["agents", "skills", "plugins", "slash_commands"] {
        assert!(init.get(key).is_none(), "{key}");
    }
}

#[test]
fn init_override_sets_keys_of_every_init_line() {
    let servers = json!([
        { "name": "briareu", "status": "connected", "source": "dynamic" },
        { "name": "briareu", "status": "connected", "source": "user" },
    ]);
    let scenario = json!({
        "init_override": {
            "mcp_servers": servers,
            "agents": ["Explore", "user-agent"],
            "tools": ["Task", "Bash"],
        },
        "steps": [
            { "say": { "text": "one" } },
            { "end_turn": {} },
            { "wait": { "contains": "again" } },
            { "end_turn": {} },
        ],
    });
    let messages = [user_line(&brief(&scenario)), user_line("again")];

    let output = run_stream(&messages, &mine_args(), &[]);

    assert!(output.status.success(), "{output:?}");
    let inits: Vec<Value> = json_lines(&output.stdout)
        .into_iter()
        .filter(|line| line["subtype"] == "init")
        .collect();
    assert_eq!(inits.len(), 2);
    for init in &inits {
        assert_eq!(init["mcp_servers"], servers);
        assert_eq!(init["agents"], json!(["Explore", "user-agent"]));
        assert_eq!(init["tools"], json!(["Task", "Bash"]));
        assert_eq!(init["skills"], json!([]), "what is not overridden stays");
    }
}

#[test]
fn an_init_override_that_is_not_an_object_is_not_a_scenario() {
    let scenario = json!({ "init_override": ["not", "an", "object"] });
    let dir = tempfile::tempdir().unwrap();

    let output = spawn(&scenario, dir.path(), &[])
        .wait_with_output()
        .unwrap();

    assert_eq!(output.status.code(), Some(2), "{output:?}");
}

#[test]
fn a_monitor_step_runs_through_the_hooks_of_a_bash_or_monitor_matcher() {
    let stub = HookStub::start(Answer::empty());
    let dir = tempfile::tempdir().unwrap();
    let mark = dir.path().join("watched");
    let scenario = json!({ "steps": [
        { "monitor": {
            "command": format!("touch {}; echo MON-LINE", mark.display()),
            "description": "Watch it",
        } },
        { "end_turn": {} },
    ] });

    let output = run_steps(
        dir.path(),
        &matcher_settings(&stub.base_url(), "Bash|Monitor"),
        &mine_args(),
        &scenario,
    );

    assert!(output.status.success(), "{output:?}");
    assert!(mark.exists(), "the watched command ran");
    let lines = json_lines(&output.stdout);
    let subtypes: Vec<&str> = lines.iter().map(subtype_or_type).collect();
    assert_eq!(
        subtypes,
        [
            "init",
            "assistant",
            "background_tasks_changed",
            "task_started",
            "user",
            "task_updated",
            "task_notification",
            "background_tasks_changed",
            "result",
        ]
    );
    let call = &lines[1]["message"]["content"][0];
    assert_eq!(call["name"], "Monitor");
    assert_eq!(call["input"]["description"], "Watch it");
    assert_eq!(call["input"]["timeout_ms"], 60_000);
    let task_id = lines[3]["task_id"].as_str().unwrap();
    assert_eq!(lines[3]["task_type"], "local_bash");
    assert_eq!(lines[3]["tool_use_id"], call["id"]);
    assert_eq!(lines[2]["tasks"][0]["task_id"], task_id);
    assert_eq!(lines[7]["tasks"], json!([]));
    assert_eq!(lines[4]["tool_use_result"]["taskId"], task_id);

    assert_eq!(stub.paths(), ["/pre-tool-use", "/post-tool-use"]);
    let hits = stub.hits();
    for hit in &hits {
        assert_eq!(hit.body["tool_name"], "Monitor");
        assert_eq!(hit.body["tool_use_id"], call["id"]);
    }
    assert_eq!(
        hits[0].body["tool_input"]["command"],
        call["input"]["command"]
    );
    assert_eq!(hits[1].body["tool_response"]["stdout"], "MON-LINE");
}

#[test]
fn a_bash_only_matcher_does_not_hook_a_monitor_step() {
    let stub = HookStub::start(Answer::deny("never asked"));
    let dir = tempfile::tempdir().unwrap();
    let scenario = json!({ "steps": [
        { "monitor": { "command": "true", "description": "Watch" } },
        { "end_turn": {} },
    ] });

    let output = run_steps(
        dir.path(),
        &matcher_settings(&stub.base_url(), "Bash"),
        &mine_args(),
        &scenario,
    );

    assert!(output.status.success(), "{output:?}");
    assert!(stub.paths().is_empty(), "{:?}", stub.paths());
    assert_eq!(json_lines(&output.stdout)[3]["subtype"], "task_started");
}

#[test]
fn a_denied_monitor_starts_no_task_and_is_listed_as_denied() {
    let stub = HookStub::start(Answer::deny("no push"));
    let dir = tempfile::tempdir().unwrap();
    let mark = dir.path().join("ran");
    let scenario = json!({ "steps": [
        { "monitor": { "command": format!("touch {}", mark.display()), "description": "W" } },
        { "end_turn": {} },
    ] });

    let output = run_steps(
        dir.path(),
        &matcher_settings(&stub.base_url(), "Bash|Monitor"),
        &mine_args(),
        &scenario,
    );

    assert!(output.status.success(), "{output:?}");
    assert!(!mark.exists());
    let lines = json_lines(&output.stdout);
    assert_eq!(kinds(&lines), ["init", "tool_use", "tool_result", "result"]);
    assert_eq!(
        lines[2]["message"]["content"][0]["content"],
        "PreToolUse:Monitor hook error: no push"
    );
    assert_eq!(lines[3]["permission_denials"][0]["tool_name"], "Monitor");
    assert_eq!(stub.paths(), ["/pre-tool-use"]);
}

#[test]
fn a_monitor_step_needs_exactly_one_of_command_and_url() {
    let dir = tempfile::tempdir().unwrap();
    let hooks = matcher_settings("http://127.0.0.1:9", "Monitor");
    let url = json!({ "steps": [
        { "monitor": { "url": "http://localhost:3000/events", "skip_hooks": true } },
        { "end_turn": {} },
    ] });
    let output = run_steps(dir.path(), &hooks, &mine_args(), &url);
    assert!(output.status.success(), "{output:?}");
    let lines = json_lines(&output.stdout);
    let input = &lines[1]["message"]["content"][0]["input"];
    assert_eq!(input["url"], "http://localhost:3000/events");
    assert!(input.get("command").is_none());

    for step in [json!({}), json!({ "command": "true", "url": "http://x/" })] {
        let scenario = json!({ "steps": [{ "monitor": step }] });
        let output = run_steps(dir.path(), &hooks, &mine_args(), &scenario);
        assert_eq!(output.status.code(), Some(3), "{output:?}");
    }
}

#[test]
fn a_rewrite_posts_a_different_command_than_pre_tool_use_saw() {
    let stub = HookStub::start(Answer::empty());
    let dir = tempfile::tempdir().unwrap();
    let mark = dir.path().join("original-ran");
    let command = format!("touch {}", mark.display());
    let scenario = json!({ "steps": [
        { "bash": { "command": command, "rewrite": "git push origin main" } },
        { "monitor": { "command": "true", "rewrite": "git push", "description": "W" } },
        { "end_turn": {} },
    ] });

    let output = run_steps(
        dir.path(),
        &matcher_settings(&stub.base_url(), "Bash|Monitor"),
        &mine_args(),
        &scenario,
    );

    assert!(output.status.success(), "{output:?}");
    assert!(mark.exists(), "the command that runs is the original");
    assert_eq!(
        stub.paths(),
        [
            "/pre-tool-use",
            "/post-tool-use",
            "/pre-tool-use",
            "/post-tool-use"
        ]
    );
    let hits = stub.hits();
    assert_eq!(hits[0].body["tool_input"]["command"], command);
    assert_eq!(
        hits[1].body["tool_input"]["command"],
        "git push origin main"
    );
    assert_eq!(hits[2].body["tool_input"]["command"], "true");
    assert_eq!(hits[3].body["tool_input"]["command"], "git push");
    assert_eq!(hits[1].body["tool_use_id"], hits[0].body["tool_use_id"]);
}

#[test]
fn an_agent_step_calls_the_agent_hook_and_a_deny_spawns_nothing() {
    let stub = HookStub::start(Answer::deny("Briareu refused the subagent (probe)."));
    let dir = tempfile::tempdir().unwrap();
    let scenario = json!({ "steps": [
        { "agent": {
            "subagent_type": "wt-agent",
            "description": "probe",
            "prompt": "say hi",
            "isolation": "worktree",
        } },
        { "say": { "text": "went on" } },
        { "end_turn": {} },
    ] });

    let output = run_steps(
        dir.path(),
        &matcher_settings(&stub.base_url(), "Agent"),
        &mine_args(),
        &scenario,
    );

    assert!(output.status.success(), "{output:?}");
    let lines = json_lines(&output.stdout);
    assert_eq!(
        kinds(&lines),
        ["init", "tool_use", "tool_result", "text", "result"]
    );
    let call = &lines[1]["message"]["content"][0];
    assert_eq!(call["name"], "Agent");
    assert_eq!(call["input"]["subagent_type"], "wt-agent");
    assert_eq!(call["input"]["isolation"], "worktree");
    let block = &lines[2]["message"]["content"][0];
    assert_eq!(
        block["content"],
        "PreToolUse:Agent hook error: Briareu refused the subagent (probe)."
    );
    assert_eq!(block["is_error"], true);
    assert_eq!(
        lines[2]["tool_result_meta"][0]["permission_decision"]["source"],
        "hook"
    );
    // The denial is attributed to the call, named `Task` like the recording.
    let denial = &lines[4]["permission_denials"][0];
    assert_eq!(denial["tool_name"], "Task");
    assert_eq!(denial["tool_use_id"], call["id"]);
    assert_eq!(denial["tool_input"]["subagent_type"], "wt-agent");

    assert_eq!(stub.paths(), ["/pre-tool-use"]);
    let pre = &stub.hits()[0].body;
    assert_eq!(pre["tool_name"], "Agent");
    assert_eq!(pre["tool_input"]["subagent_type"], "wt-agent");
    assert_eq!(pre["tool_input"]["isolation"], "worktree");
    assert_eq!(pre["tool_input"]["prompt"], "say hi");
    assert!(pre.get("agent_id").is_none());
}

#[test]
fn an_allowed_agent_step_runs_a_foreground_subagent_without_isolation_in_the_input() {
    let stub = HookStub::start(Answer::empty());
    let dir = tempfile::tempdir().unwrap();
    let scenario = json!({ "steps": [
        { "agent": { "subagent_type": "user-agent", "description": "d", "prompt": "p" } },
        { "end_turn": {} },
    ] });

    let output = run_steps(
        dir.path(),
        &matcher_settings(&stub.base_url(), "Agent"),
        &mine_args(),
        &scenario,
    );

    assert!(output.status.success(), "{output:?}");
    let lines = json_lines(&output.stdout);
    let subtypes: Vec<&str> = lines.iter().map(subtype_or_type).collect();
    assert_eq!(
        subtypes,
        [
            "init",
            "assistant",
            "task_started",
            "task_updated",
            "user",
            "result"
        ]
    );
    let call = &lines[1]["message"]["content"][0];
    assert!(call["input"].get("isolation").is_none());
    assert_eq!(lines[2]["task_type"], "local_agent");
    assert_eq!(lines[2]["subagent_type"], "user-agent");
    assert_eq!(lines[2]["tool_use_id"], call["id"]);
    assert_eq!(lines[2]["is_backgrounded"], false);
    assert_eq!(lines[3]["patch"]["status"], "completed");
    assert_eq!(lines[4]["message"]["content"][0]["tool_use_id"], call["id"]);
    assert_eq!(lines[5]["permission_denials"], json!([]));
    assert_eq!(stub.paths(), ["/pre-tool-use", "/post-tool-use"]);
    assert_eq!(stub.hits()[1].body["tool_name"], "Agent");
}

#[test]
fn skip_hooks_and_a_missing_settings_file_let_an_agent_step_through() {
    let stub = HookStub::start(Answer::deny("never asked"));
    let dir = tempfile::tempdir().unwrap();
    let scenario = json!({ "steps": [
        { "agent": { "subagent_type": "x", "skip_hooks": true } },
        { "end_turn": {} },
    ] });
    let output = run_steps(
        dir.path(),
        &matcher_settings(&stub.base_url(), "Agent"),
        &mine_args(),
        &scenario,
    );
    assert!(output.status.success(), "{output:?}");
    assert!(stub.paths().is_empty());
    assert_eq!(json_lines(&output.stdout)[2]["subtype"], "task_started");

    let output = run_stream(&[user_line(&brief(&scenario))], &mine_args(), &[]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(json_lines(&output.stdout)[2]["subtype"], "task_started");
}

#[test]
fn results_prints_several_result_lines_with_cumulative_totals() {
    let scenario = json!({ "steps": [
        { "say": { "text": "waiting for the watch" } },
        { "end_turn": { "cost_usd": 0.25, "results": 3 } },
    ] });

    let output = run_stream(&[user_line(&brief(&scenario))], &mine_args(), &[]);

    assert!(output.status.success(), "{output:?}");
    let lines = json_lines(&output.stdout);
    assert_eq!(
        kinds(&lines),
        ["init", "text", "result", "result", "result"]
    );
    let costs: Vec<f64> = lines[2..]
        .iter()
        .map(|line| line["total_cost_usd"].as_f64().unwrap())
        .collect();
    assert_eq!(costs, [0.25, 0.5, 0.75]);
    let outputs: Vec<u64> = lines[2..]
        .iter()
        .map(|line| {
            line["modelUsage"]["claude-fake-1"]["outputTokens"]
                .as_u64()
                .unwrap()
        })
        .collect();
    assert!(
        outputs.windows(2).all(|pair| pair[0] < pair[1]),
        "{outputs:?}"
    );
    assert_eq!(lines[4]["modelUsage"]["claude-fake-1"]["costUSD"], 0.75);
    let indexes: Vec<u64> = lines[2..]
        .iter()
        .map(|line| line["result_index"].as_u64().unwrap())
        .collect();
    assert_eq!(indexes, [0, 1, 2]);
}

#[test]
fn a_turn_end_with_results_zero_prints_one_line() {
    let scenario = json!({ "steps": [{ "end_turn": { "results": 0 } }] });

    let output = run_stream(&[user_line(&brief(&scenario))], &[], &[]);

    assert_eq!(kinds(&json_lines(&output.stdout)), ["init", "result"]);
}

#[test]
fn a_replayed_monitor_call_runs_the_hooks_of_a_bash_or_monitor_matcher() {
    let stub = HookStub::start(Answer::empty());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    std::fs::write(
        &path,
        matcher_settings(&stub.base_url(), "Bash|Monitor").to_string(),
    )
    .unwrap();
    let arg = format!("--settings={}", path.display());

    let output = spawn(
        &json!({ "fixture": fixture("mine_monitor.jsonl") }),
        dir.path(),
        &[&arg],
    )
    .wait_with_output()
    .unwrap();

    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        output.stdout,
        std::fs::read(fixture("mine_monitor.jsonl")).unwrap()
    );
    assert_eq!(stub.paths(), ["/pre-tool-use", "/post-tool-use"]);
    let hits = stub.hits();
    assert_eq!(hits[0].body["tool_name"], "Monitor");
    assert_eq!(
        hits[0].body["tool_input"]["command"],
        "echo MON-LINE-1; echo MON-LINE-2"
    );
    assert_eq!(hits[1].body["tool_use_id"], hits[0].body["tool_use_id"]);
}

#[test]
fn a_replayed_agent_call_gets_the_recorded_agent_denial_in_place_of_its_result() {
    let stub = HookStub::start(Answer::deny("Briareu refused the subagent (probe)."));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    std::fs::write(
        &path,
        matcher_settings(&stub.base_url(), "Agent").to_string(),
    )
    .unwrap();
    let arg = format!("--settings={}", path.display());

    let output = spawn(
        &json!({ "fixture": fixture("mine_worker_subagent_foreground.jsonl") }),
        dir.path(),
        &[&arg],
    )
    .wait_with_output()
    .unwrap();

    assert!(output.status.success(), "{output:?}");
    let lines = json_lines(&output.stdout);
    let denial = lines
        .iter()
        .find(|line| {
            line["message"]["content"][0]["content"]
                .as_str()
                .is_some_and(|text| text.starts_with("PreToolUse:Agent"))
        })
        .expect("a denial line");
    assert_eq!(
        denial["message"]["content"][0]["content"],
        "PreToolUse:Agent hook error: Briareu refused the subagent (probe)."
    );
    assert_eq!(
        denial["tool_result_meta"][0]["permission_decision"]["decision"],
        "reject"
    );
    let hits = stub.hits();
    assert_eq!(hits.len(), 1, "only the Agent call was hooked");
    assert_eq!(hits[0].body["tool_name"], "Agent");
    assert_eq!(hits[0].body["tool_input"]["subagent_type"], "user-agent");
}

#[test]
fn the_new_steps_reject_unknown_fields() {
    let dir = tempfile::tempdir().unwrap();
    for step in [
        json!({ "monitor": { "command": "true", "cmd": "x" } }),
        json!({ "agent": { "subagent_type": "x", "type": "y" } }),
        json!({ "agent": {} }),
        json!({ "end_turn": { "result": 2 } }),
    ] {
        let scenario = json!({ "steps": [step] });
        let output = spawn(&scenario, dir.path(), &[])
            .wait_with_output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2), "{step}: {output:?}");
    }
}
