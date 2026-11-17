//! The fake agent's `steps` lines against the real recordings of step 1: every key the fake
//! prints exists in a recorded line of the same kind with the same JSON type, and the real
//! parser reads the lines as it reads the recordings. A change in the recorded shape (a new
//! fixture) or in the fake's templates that drifts apart fails here.

mod support;

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;

use briareu_core::adapter::AgentAdapter;
use briareu_core::adapter::claude_code::ClaudeCodeAdapter;
use briareu_core::event::{AgentEvent, RunResult, SubagentStatus, TokenUsage};
use serde_json::{Value, json};
use support::fake_agent::{claude_fixture, fake_agent};

/// An MCP server that answers the handshake and every `tools/call` with one text block. It
/// serves a fixed number of connections (the fake agent opens one per request).
fn stub_server(connections: usize) -> (String, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    let handle = thread::spawn(move || {
        for _ in 0..connections {
            let (stream, _) = listener.accept().unwrap();
            serve(stream);
        }
    });
    (url, handle)
}

fn serve(stream: TcpStream) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let mut length = 0;
    loop {
        line.clear();
        reader.read_line(&mut line).unwrap();
        if line.trim().is_empty() {
            break;
        }
        if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            length = value.trim().parse().unwrap();
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    let request: Value = serde_json::from_slice(&body).unwrap();

    let id = request["id"].clone();
    let (status, answer) = match request["method"].as_str().unwrap() {
        "initialize" => (
            200,
            json!({ "protocolVersion": "2025-11-25", "capabilities": {} }),
        ),
        "tools/list" => (
            200,
            json!({ "tools": [{ "name": "get_status" }, { "name": "propose_plan" }] }),
        ),
        "tools/call" => (
            200,
            json!({ "content": [{ "type": "text", "text": "{\"phase\": \"planning\"}" }] }),
        ),
        "server/discover" => (200, Value::Null),
        _ => (202, Value::Null),
    };
    let body = match (status, request["method"].as_str().unwrap()) {
        (202, _) => String::new(),
        (_, "server/discover") => {
            json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": "no" } })
                .to_string()
        }
        _ => json!({ "jsonrpc": "2.0", "id": id, "result": answer }).to_string(),
    };
    let mut out = stream;
    write!(
        out,
        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
}

/// What a line is, in the vocabulary of the recordings.
fn kind(line: &Value) -> Option<&'static str> {
    match line["type"].as_str()? {
        "system" if line["subtype"] == "init" => Some("init"),
        "assistant" => match line["message"]["content"][0]["type"].as_str()? {
            "text" => Some("assistant text"),
            "tool_use" => Some("assistant tool_use"),
            _ => None,
        },
        "user" => Some("user tool_result"),
        "result" => Some("result"),
        _ => None,
    }
}

/// Keys whose value is free-form (a tool's input or output, the model-keyed usage map): only
/// the key's presence is compared.
const FREE_FORM: [&str; 3] = ["input", "content", "tool_use_result"];

/// Every key of `fake` exists in `real` with the same JSON type (`null` matches anything, in
/// either side, since a recording can hold a value where the fake has none).
fn assert_shape_covered(fake: &Value, real: &Value, path: &str) {
    match (fake, real) {
        (Value::Null, _) | (_, Value::Null) => {}
        (Value::Object(fake), Value::Object(real)) => {
            for (key, value) in fake {
                let here = format!("{path}.{key}");
                let Some(recorded) = real.get(key) else {
                    panic!("{here} is printed by the fake agent but not in the recording");
                };
                if FREE_FORM.contains(&key.as_str()) {
                    continue;
                }
                if key == "modelUsage" {
                    // One entry named after the model: compare the entries, not the names.
                    let (fake_entry, real_entry) = (
                        value.as_object().and_then(|map| map.values().next()),
                        recorded.as_object().and_then(|map| map.values().next()),
                    );
                    assert_shape_covered(fake_entry.unwrap(), real_entry.unwrap(), &here);
                    continue;
                }
                assert_shape_covered(value, recorded, &here);
            }
        }
        (Value::Array(fake), Value::Array(real)) => {
            // Compare elements with elements of the recording that look alike (by position).
            for (index, item) in fake.iter().enumerate() {
                if let Some(recorded) = real.get(index).or_else(|| real.first()) {
                    assert_shape_covered(item, recorded, &format!("{path}[{index}]"));
                }
            }
        }
        (fake, real) => {
            let same = matches!(
                (fake, real),
                (Value::Bool(_), Value::Bool(_))
                    | (Value::Number(_), Value::Number(_))
                    | (Value::String(_), Value::String(_))
            );
            assert!(
                same,
                "{path}: the fake prints {fake}, the recording has {real}"
            );
        }
    }
}

fn recorded_lines(names: &[&str]) -> Vec<Value> {
    names
        .iter()
        .flat_map(|name| {
            fs::read_to_string(claude_fixture(name))
                .unwrap()
                .lines()
                .map(|line| serde_json::from_str::<Value>(line).unwrap())
                .collect::<Vec<_>>()
        })
        .collect()
}

fn run_fake(dir: &Path, mcp_url: &str, scenario: &Value) -> Vec<String> {
    let config = dir.join("mcp.json");
    fs::write(
        &config,
        json!({ "mcpServers": { "briareu": {
            "type": "http",
            "url": mcp_url,
            "headers": { "Authorization": "Bearer t" },
        } } })
        .to_string(),
    )
    .unwrap();
    let brief = format!("Goal.\n```fake-agent-scenario\n{scenario}\n```\n");
    let message = json!({
        "type": "user",
        "message": { "role": "user", "content": [{ "type": "text", "text": brief }] },
    });

    let mut child = Command::new(fake_agent())
        .arg("--input-format=stream-json")
        .arg(format!("--mcp-config={}", config.display()))
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the fake agent starts");
    writeln!(child.stdin.take().unwrap(), "{message}").unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect()
}

fn leader_scenario() -> Value {
    json!({
        "steps": [
            { "say": { "text": "Reading the repository." } },
            { "call": { "tool": "get_status" } },
            { "end_turn": { "cost_usd": 0.002 } },
            { "wait": { "contains": "never-sent" } },
        ]
    })
}

#[test]
fn the_fake_agents_lines_have_the_shapes_of_the_recordings() {
    let dir = tempfile::tempdir().unwrap();
    // discover, initialize, initialized, tools/list, tools/call
    let (url, server) = stub_server(5);

    let lines = run_fake(dir.path(), &url, &leader_scenario());
    server.join().unwrap();

    let recordings = recorded_lines(&[
        "leader_multi_turn.jsonl",
        "leader_resumed_stream.jsonl",
        "worker_ask_progress.jsonl",
    ]);
    let mut seen = Vec::new();
    for line in &lines {
        let fake: Value = serde_json::from_str(line).unwrap();
        let kind = kind(&fake).unwrap_or_else(|| panic!("unexpected line {line}"));
        // The fake's line must be covered by at least one recording of its kind.
        let candidates: Vec<&Value> = recordings
            .iter()
            .filter(|recorded| self::kind(recorded) == Some(kind))
            .collect();
        assert!(!candidates.is_empty(), "no recording of a {kind} line");
        let covered = candidates.iter().any(|recorded| {
            std::panic::catch_unwind(|| assert_shape_covered(&fake, recorded, kind)).is_ok()
        });
        if !covered {
            // Report the closest failure with its message.
            assert_shape_covered(&fake, candidates[0], kind);
        }
        seen.push(kind);
    }
    assert_eq!(
        seen,
        [
            "init",
            "assistant text",
            "assistant tool_use",
            "user tool_result",
            "result"
        ]
    );
}

#[test]
fn the_real_parser_reads_the_fake_agents_lines_like_a_recording() {
    let dir = tempfile::tempdir().unwrap();
    let (url, server) = stub_server(5);

    let lines = run_fake(dir.path(), &url, &leader_scenario());
    server.join().unwrap();

    let mut parser = ClaudeCodeAdapter::new().parser();
    let events: Vec<AgentEvent> = lines
        .iter()
        .flat_map(|line| parser.parse_line(line).expect("line parses"))
        .filter(|event| {
            !matches!(
                event,
                AgentEvent::Usage { .. } | AgentEvent::ConfigLoaded { .. }
            )
        })
        .collect();

    let AgentEvent::SessionStarted {
        session_id, tools, ..
    } = &events[0]
    else {
        panic!("init first: {events:?}");
    };
    assert_eq!(session_id, "fake-session");
    assert!(tools.contains(&"mcp__briareu__get_status".to_owned()));
    assert!(tools.contains(&"mcp__briareu__propose_plan".to_owned()));

    assert!(
        matches!(&events[1], AgentEvent::Message { text, .. } if text == "Reading the repository.")
    );
    let AgentEvent::ToolCall { call_id, tool, .. } = &events[2] else {
        panic!("a tool call: {events:?}");
    };
    assert_eq!(tool, "mcp__briareu__get_status");
    assert!(
        matches!(&events[3], AgentEvent::ToolResult { call_id: id, is_error: false, output, .. }
            if id == call_id && output.contains("planning")),
        "{events:?}"
    );
    let Some(AgentEvent::Completed(result)) = events.last() else {
        panic!("the turn ends with a result: {events:?}");
    };
    assert!(!result.is_error);
    assert_eq!(result.session_id.as_deref(), Some("fake-session"));
    assert_eq!(result.cost_usd, Some(0.002));
    assert_eq!(result.text.as_deref(), Some("Reading the repository."));
    let totals = result.session_usage.expect("modelUsage is parsed");
    assert!(totals.output > 0);
    assert_eq!(
        totals.output, result.usage.output,
        "after one turn the totals equal the turn"
    );
    assert_ne!(totals, TokenUsage::default());
}

#[test]
fn the_recordings_the_fake_is_compared_with_still_exist() {
    // A missing or renamed fixture would make the shape test vacuous.
    for name in [
        "leader_multi_turn.jsonl",
        "leader_resumed_stream.jsonl",
        "worker_ask_progress.jsonl",
    ] {
        let mut text = String::new();
        fs::File::open(claude_fixture(name))
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        assert!(text.lines().count() > 3, "{name}");
    }
}

// ---------------------------------------------------------------------------------------------
// Hook lines (`bash` steps with HTTP hooks) against the recordings of task 2.
// ---------------------------------------------------------------------------------------------

/// A hook endpoint: answers `/pre-tool-use` with `pre_body` (empty means an empty 2xx) and every
/// other route with an empty 2xx, for `connections` requests.
fn hook_server(connections: usize, pre_body: &str) -> (String, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let pre_body = pre_body.to_owned();
    let handle = thread::spawn(move || {
        for _ in 0..connections {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request_line = String::new();
            reader.read_line(&mut request_line).unwrap();
            let mut length = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line.trim().is_empty() {
                    break;
                }
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap();
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let text = if request_line.contains(" /pre-tool-use ") {
                pre_body.as_str()
            } else {
                ""
            };
            let mut out = stream;
            write!(
                out,
                "HTTP/1.1 200 X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
                text.len()
            )
            .unwrap();
        }
    });
    (base, handle)
}

/// Runs a scenario with one `bash` step under hook settings pointing at `base`, and returns
/// the printed lines.
fn run_hooked_bash(dir: &Path, base: &str, command: &str) -> Vec<String> {
    let hook = |route: &str| {
        json!([{ "matcher": "Bash", "hooks": [{
            "type": "http",
            "url": format!("{base}/{route}"),
            "headers": { "Authorization": "Bearer t" },
            "timeout": 5,
            "onFailure": "block",
        }] }])
    };
    let settings = dir.join("settings.json");
    fs::write(
        &settings,
        json!({ "disableAllHooks": false, "hooks": {
            "PreToolUse": hook("pre-tool-use"),
            "PostToolUse": hook("post-tool-use"),
            "PostToolUseFailure": hook("post-tool-use-failure"),
        } })
        .to_string(),
    )
    .unwrap();
    let scenario = json!({ "steps": [
        { "bash": { "command": command, "description": "Probe" } },
        { "say": { "text": "Done." } },
        { "end_turn": { "cost_usd": 0.001 } },
        { "wait": { "contains": "never-sent" } },
    ] });
    let brief = format!("Goal.\n```fake-agent-scenario\n{scenario}\n```\n");
    let message = json!({
        "type": "user",
        "message": { "role": "user", "content": [{ "type": "text", "text": brief }] },
    });
    let mut child = Command::new(fake_agent())
        .arg("--input-format=stream-json")
        .arg(format!("--settings={}", settings.display()))
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the fake agent starts");
    writeln!(child.stdin.take().unwrap(), "{message}").unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect()
}

/// The recorded line at `index` of a hook fixture.
fn fixture_line(name: &str, index: usize) -> Value {
    let text = fs::read_to_string(claude_fixture(name)).unwrap();
    serde_json::from_str(text.lines().nth(index).unwrap()).unwrap()
}

fn parse_lines(lines: &[String]) -> Vec<Value> {
    lines
        .iter()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn a_hook_denial_has_the_shape_of_the_recorded_denial() {
    let dir = tempfile::tempdir().unwrap();
    let deny = json!({ "hookSpecificOutput": {
        "hookEventName": "PreToolUse",
        "permissionDecision": "deny",
        "permissionDecisionReason": "briareu test reason deny",
    } })
    .to_string();
    let (base, server) = hook_server(1, &deny);

    let lines = parse_lines(&run_hooked_bash(dir.path(), &base, "echo hello"));
    server.join().unwrap();

    // init, tool_use, tool_result, text, result.
    assert_eq!(lines.len(), 5, "{lines:?}");
    let recorded_use = fixture_line("hook_denied.jsonl", 1);
    assert_shape_covered(&lines[1], &recorded_use, "denied tool_use");
    let recorded_result = fixture_line("hook_denied.jsonl", 3);
    assert_shape_covered(&lines[2], &recorded_result, "denied tool_result");
    // The denial text and its meta are the recorded ones, apart from the ids.
    assert_eq!(
        lines[2]["message"]["content"][0]["content"],
        "PreToolUse:Bash hook error: briareu test reason deny"
    );
    assert_eq!(
        lines[2]["message"]["content"][0]["content"],
        recorded_result["message"]["content"][0]["content"]
    );
    assert_eq!(
        lines[2]["tool_result_meta"][0]["permission_decision"],
        recorded_result["tool_result_meta"][0]["permission_decision"]
    );
    assert_eq!(
        lines[2]["tool_result_meta"][0]["non_execution_kind"],
        recorded_result["tool_result_meta"][0]["non_execution_kind"]
    );
    assert_eq!(
        lines[2]["tool_use_result"],
        recorded_result["tool_use_result"]
    );
    // The result line lists the denied call like the recorded one.
    let recorded_end = fixture_line("hook_denied.jsonl", 5);
    assert_shape_covered(&lines[4], &recorded_end, "denied result");
    assert_eq!(
        lines[4]["permission_denials"][0]
            .as_object()
            .unwrap()
            .keys()
            .collect::<Vec<_>>(),
        recorded_end["permission_denials"][0]
            .as_object()
            .unwrap()
            .keys()
            .collect::<Vec<_>>()
    );
}

#[test]
fn an_allowed_call_has_the_shape_of_the_recorded_post_tool_use_call() {
    let dir = tempfile::tempdir().unwrap();
    // pre and post
    let (base, server) = hook_server(2, "");

    let lines = parse_lines(&run_hooked_bash(dir.path(), &base, "echo hello-post"));
    server.join().unwrap();

    assert_eq!(lines.len(), 5, "{lines:?}");
    assert_shape_covered(
        &lines[1],
        &fixture_line("hook_allowed_post.jsonl", 1),
        "tool_use",
    );
    let recorded = fixture_line("hook_allowed_post.jsonl", 3);
    assert_shape_covered(&lines[2], &recorded, "tool_result");
    assert_eq!(
        lines[2]["tool_result_meta"][0]["permission_decision"],
        recorded["tool_result_meta"][0]["permission_decision"]
    );
    assert_eq!(
        lines[2]["tool_use_result"]
            .as_object()
            .unwrap()
            .keys()
            .collect::<Vec<_>>(),
        recorded["tool_use_result"]
            .as_object()
            .unwrap()
            .keys()
            .collect::<Vec<_>>()
    );
}

#[test]
fn the_real_parser_reads_a_hook_denial_and_a_hooked_success_like_the_recordings() {
    let dir = tempfile::tempdir().unwrap();
    let deny = json!({ "hookSpecificOutput": {
        "hookEventName": "PreToolUse",
        "permissionDecision": "deny",
        "permissionDecisionReason": "no push",
    } })
    .to_string();
    let (base, server) = hook_server(1, &deny);
    let denied = run_hooked_bash(dir.path(), &base, "git push");
    server.join().unwrap();
    let (base, server) = hook_server(2, "");
    let allowed = run_hooked_bash(dir.path(), &base, "echo ok");
    server.join().unwrap();

    let events = |lines: &[String]| -> Vec<AgentEvent> {
        let mut parser = ClaudeCodeAdapter::new().parser();
        lines
            .iter()
            .flat_map(|line| parser.parse_line(line).expect("line parses"))
            .filter(|event| {
                !matches!(
                    event,
                    AgentEvent::Usage { .. } | AgentEvent::ConfigLoaded { .. }
                )
            })
            .collect()
    };

    let denied = events(&denied);
    let AgentEvent::Command {
        call_id, command, ..
    } = &denied[1]
    else {
        panic!("a Bash command: {denied:?}");
    };
    assert_eq!(command, "git push");
    assert!(
        matches!(&denied[2], AgentEvent::ToolResult { call_id: id, is_error: true, output, .. }
            if id == call_id && output.contains("PreToolUse:Bash hook error: no push")),
        "{denied:?}"
    );
    // The result line's `permission_denials` reaches the parser as a denial of that call.
    assert!(
        denied.iter().any(|event| matches!(event,
            AgentEvent::PermissionDenied { call_id: Some(id), tool, .. }
                if id == call_id && tool == "Bash")),
        "{denied:?}"
    );

    let allowed = events(&allowed);
    assert!(
        matches!(&allowed[2], AgentEvent::ToolResult { is_error: false, output, .. }
            if output == "ok"),
        "{allowed:?}"
    );
}

// ---------------------------------------------------------------------------------------------
// Mine lines (configuration lists, `Monitor`, subagents) against the recordings of tasks 1 and 17.
// ---------------------------------------------------------------------------------------------

/// Runs a scenario of the Mine worker's launch (`--setting-sources` naming `project`) with the
/// hooks of `matcher` pointing at `base`, and returns the printed lines.
fn run_mine(dir: &Path, base: &str, matcher: &str, scenario: &Value) -> Vec<Value> {
    let hook = |route: &str| {
        json!([{ "matcher": matcher, "hooks": [{
            "type": "http",
            "url": format!("{base}/{route}"),
            "headers": { "Authorization": "Bearer t" },
            "timeout": 5,
            "onFailure": "block",
        }] }])
    };
    let settings = dir.join("settings.json");
    fs::write(
        &settings,
        json!({ "disableAllHooks": false, "hooks": {
            "PreToolUse": hook("pre-tool-use"),
            "PostToolUse": hook("post-tool-use"),
            "PostToolUseFailure": hook("post-tool-use-failure"),
        } })
        .to_string(),
    )
    .unwrap();
    let brief = format!("Goal.\n```fake-agent-scenario\n{scenario}\n```\n");
    let message = json!({
        "type": "user",
        "message": { "role": "user", "content": [{ "type": "text", "text": brief }] },
    });
    let mut child = Command::new(fake_agent())
        .arg("--input-format=stream-json")
        .arg("--setting-sources=user,project,local")
        .arg(format!("--settings={}", settings.display()))
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the fake agent starts");
    writeln!(child.stdin.take().unwrap(), "{message}").unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

/// The recorded lines of `names` that `wanted` accepts.
fn recorded_where(names: &[&str], wanted: impl Fn(&Value) -> bool) -> Vec<Value> {
    let found: Vec<Value> = recorded_lines(names).into_iter().filter(wanted).collect();
    assert!(!found.is_empty(), "no such recorded line in {names:?}");
    found
}

/// The fake's line is covered by at least one of the recorded lines (every key exists with the
/// same JSON type).
fn assert_covered(fake: &Value, recorded: &[Value], label: &str) {
    let covered = recorded.iter().any(|recorded| {
        std::panic::catch_unwind(|| assert_shape_covered(fake, recorded, label)).is_ok()
    });
    if !covered {
        assert_shape_covered(fake, &recorded[0], label);
    }
}

fn is_system(line: &Value, subtype: &str) -> bool {
    line["type"] == "system" && line["subtype"] == subtype
}

#[test]
fn the_mine_init_and_monitor_lines_have_the_shapes_of_the_recordings() {
    let dir = tempfile::tempdir().unwrap();
    let (base, server) = hook_server(2, "");
    let scenario = json!({ "steps": [
        { "monitor": { "command": "echo MON-LINE", "description": "Echo a line" } },
        { "say": { "text": "Watching." } },
        { "end_turn": { "cost_usd": 0.004, "results": 2 } },
    ] });

    let lines = run_mine(dir.path(), &base, "Bash|Monitor", &scenario);
    server.join().unwrap();

    let init = recorded_where(&["mine_worker_init.jsonl"], |line| is_system(line, "init"));
    assert_covered(&lines[0], &init, "mine init");
    // The configuration lists are lists in the recording too (the fake's are empty).
    for key in ["agents", "skills", "plugins", "slash_commands"] {
        assert_eq!(lines[0][key], json!([]), "{key}");
        assert!(init[0][key].is_array(), "{key} is a list in the recording");
    }

    let monitor = ["mine_monitor.jsonl"];
    let call = recorded_where(&monitor, |line| {
        line["type"] == "assistant" && line["message"]["content"][0]["name"] == "Monitor"
    });
    assert_covered(&lines[1], &call, "Monitor tool_use");
    for (index, subtype) in [
        (2, "background_tasks_changed"),
        (3, "task_started"),
        (5, "task_updated"),
        (6, "task_notification"),
        (7, "background_tasks_changed"),
    ] {
        let recorded = recorded_where(&monitor, |line| is_system(line, subtype));
        assert_covered(&lines[index], &recorded, subtype);
    }
    assert_eq!(lines[3]["task_type"], "local_bash");
    let started = recorded_where(&monitor, |line| {
        line["tool_use_result"]["taskId"].is_string()
    });
    assert_covered(&lines[4], &started, "Monitor started result");
    let results = recorded_where(&monitor, |line| line["type"] == "result");
    let fake_results: Vec<&Value> = lines.iter().filter(|l| l["type"] == "result").collect();
    assert_eq!(fake_results.len(), 2, "two result lines like the recording");
    assert_eq!(results.len(), 2);
    for result in fake_results {
        assert_covered(result, &results, "result");
    }
}

#[test]
fn the_subagent_lines_have_the_shapes_of_the_recordings() {
    let dir = tempfile::tempdir().unwrap();
    let (base, server) = hook_server(2, "");
    let scenario = json!({ "steps": [
        { "agent": { "subagent_type": "user-agent", "description": "Run checks", "prompt": "p" } },
        { "end_turn": {} },
    ] });

    let lines = run_mine(dir.path(), &base, "Agent", &scenario);
    server.join().unwrap();

    let names = ["mine_worker_subagent_foreground.jsonl"];
    let call = recorded_where(&names, |line| {
        line["type"] == "assistant" && line["message"]["content"][0]["name"] == "Agent"
    });
    assert_covered(&lines[1], &call, "Agent tool_use");
    let started = recorded_where(&names, |line| is_system(line, "task_started"));
    assert_covered(&lines[2], &started, "task_started");
    let updated = recorded_where(&names, |line| is_system(line, "task_updated"));
    assert_covered(&lines[3], &updated, "task_updated");
    let finished = recorded_where(&names, |line| {
        line["parent_tool_use_id"].is_null() && line["tool_use_result"]["status"] == "completed"
    });
    assert_covered(&lines[4], &finished, "subagent result");
}

#[test]
fn a_denied_agent_call_reads_like_the_recorded_denial() {
    let dir = tempfile::tempdir().unwrap();
    let deny = json!({ "hookSpecificOutput": {
        "hookEventName": "PreToolUse",
        "permissionDecision": "deny",
        "permissionDecisionReason": "Briareu refused the subagent (probe).",
    } })
    .to_string();
    let (base, server) = hook_server(1, &deny);
    let scenario = json!({ "steps": [
        { "agent": { "subagent_type": "wt-agent", "description": "probe", "prompt": "say hi" } },
        { "end_turn": {} },
    ] });

    let lines = run_mine(dir.path(), &base, "Agent", &scenario);
    server.join().unwrap();

    let names = ["mine_agent_hook_deny.jsonl"];
    assert_eq!(lines.len(), 4, "init, call, denial, result: {lines:?}");
    let recorded = recorded_where(&names, |line| {
        line["tool_result_meta"][0]["permission_decision"]["decision"] == "reject"
    });
    assert_covered(&lines[2], &recorded, "Agent denial");
    assert_eq!(
        lines[2]["message"]["content"][0]["content"],
        recorded[0]["message"]["content"][0]["content"]
    );
    assert_eq!(
        lines[2]["tool_result_meta"][0]["non_execution_kind"],
        recorded[0]["tool_result_meta"][0]["non_execution_kind"]
    );
    let ended = recorded_where(&names, |line| line["type"] == "result");
    assert_covered(&lines[3], &ended, "denied result");
    assert_eq!(
        lines[3]["permission_denials"][0]["tool_name"],
        ended[0]["permission_denials"][0]["tool_name"],
        "the denied subagent call is named Task"
    );
}

/// What the parser makes of the printed lines.
fn parsed(lines: &[Value]) -> Vec<AgentEvent> {
    let mut parser = ClaudeCodeAdapter::new().parser();
    lines
        .iter()
        .flat_map(|line| parser.parse_line(&line.to_string()).expect("line parses"))
        .collect()
}

#[test]
fn the_real_parser_reads_the_fake_agents_mine_lines_like_the_recordings() {
    let dir = tempfile::tempdir().unwrap();
    let (base, server) = hook_server(4, "");
    let scenario = json!({
        "init_override": {
            "agents": ["Explore", "user-agent"],
            "skills": ["user-skill"],
            "plugins": [{ "name": "plug-u", "path": "/p/plug-u", "source": "plug-u@mkt" }],
            "mcp_servers": [{ "name": "briareu", "status": "connected", "source": "dynamic" }],
        },
        "steps": [
            { "monitor": { "command": "echo hi", "description": "Echo" } },
            { "agent": { "subagent_type": "user-agent", "description": "Run checks", "prompt": "p" } },
            { "end_turn": { "cost_usd": 0.002, "results": 2 } },
        ],
    });

    let lines = run_mine(dir.path(), &base, "Monitor|Agent", &scenario);
    server.join().unwrap();
    let events = parsed(&lines);

    let config = events
        .iter()
        .find_map(|event| match event {
            AgentEvent::ConfigLoaded { config } => Some(config),
            _ => None,
        })
        .expect("a configuration report");
    assert_eq!(config.agents, ["Explore", "user-agent"]);
    assert_eq!(config.skills, ["user-skill"]);
    assert_eq!(config.plugins[0].name, "plug-u");
    assert_eq!(config.plugins[0].path.as_deref(), Some("/p/plug-u"));
    assert_eq!(config.mcp_servers[0].name, "briareu");

    assert!(
        events.iter().any(|event| matches!(event,
            AgentEvent::Command { command, .. } if command == "echo hi")),
        "Monitor with a command is a Command: {events:?}"
    );
    let agent_call = events
        .iter()
        .find_map(|event| match event {
            AgentEvent::ToolCall { call_id, tool, .. } if tool == "Agent" => Some(call_id),
            _ => None,
        })
        .expect("the Agent call");
    let statuses: Vec<SubagentStatus> = events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::Subagent {
                call_id, status, ..
            } if call_id == agent_call => Some(*status),
            _ => None,
        })
        .collect();
    assert_eq!(
        statuses,
        [SubagentStatus::Started, SubagentStatus::Finished]
    );
    let completed: Vec<&RunResult> = events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::Completed(result) => Some(result),
            _ => None,
        })
        .collect();
    assert_eq!(completed.len(), 2, "each result line is a Completed");
    assert_eq!(completed[0].cost_usd, Some(0.002));
    assert_eq!(
        completed[1].cost_usd,
        Some(0.004),
        "the totals are cumulative"
    );
}

#[test]
fn the_real_parser_reads_a_denied_agent_call_as_a_denial_of_that_call() {
    let dir = tempfile::tempdir().unwrap();
    let deny = json!({ "hookSpecificOutput": {
        "hookEventName": "PreToolUse",
        "permissionDecision": "deny",
        "permissionDecisionReason": "no worktree subagents",
    } })
    .to_string();
    let (base, server) = hook_server(1, &deny);
    let scenario = json!({ "steps": [
        { "agent": {
            "subagent_type": "wt-agent",
            "description": "probe",
            "prompt": "p",
            "isolation": "worktree",
        } },
        { "end_turn": {} },
    ] });

    let lines = run_mine(dir.path(), &base, "Agent", &scenario);
    server.join().unwrap();
    let events = parsed(&lines);

    let call_id = events
        .iter()
        .find_map(|event| match event {
            AgentEvent::ToolCall { call_id, tool, .. } if tool == "Agent" => Some(call_id),
            _ => None,
        })
        .expect("the Agent call");
    assert!(
        events.iter().any(|event| matches!(event,
            AgentEvent::ToolResult { call_id: id, is_error: true, output, .. }
                if id == call_id && output.contains("PreToolUse:Agent hook error"))),
        "{events:?}"
    );
    assert!(
        events.iter().any(|event| matches!(event,
            AgentEvent::PermissionDenied { call_id: Some(id), tool, .. }
                if id == call_id && tool == "Agent")),
        "{events:?}"
    );
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, AgentEvent::Subagent { .. })),
        "a denied call starts no subagent: {events:?}"
    );
}

#[test]
fn the_mine_recordings_the_fake_is_compared_with_still_exist() {
    for name in [
        "mine_worker_init.jsonl",
        "mine_monitor.jsonl",
        "mine_worker_subagent_foreground.jsonl",
        "mine_agent_hook_deny.jsonl",
    ] {
        let text = fs::read_to_string(claude_fixture(name)).unwrap();
        assert!(text.lines().count() > 3, "{name}");
    }
}
