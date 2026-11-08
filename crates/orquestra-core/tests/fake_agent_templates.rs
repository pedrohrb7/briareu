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

use orquestra_core::adapter::AgentAdapter;
use orquestra_core::adapter::claude_code::ClaudeCodeAdapter;
use orquestra_core::event::{AgentEvent, TokenUsage};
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
        json!({ "mcpServers": { "orquestra": {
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
        .filter(|event| !matches!(event, AgentEvent::Usage { .. }))
        .collect();

    let AgentEvent::SessionStarted {
        session_id, tools, ..
    } = &events[0]
    else {
        panic!("init first: {events:?}");
    };
    assert_eq!(session_id, "fake-session");
    assert!(tools.contains(&"mcp__orquestra__get_status".to_owned()));
    assert!(tools.contains(&"mcp__orquestra__propose_plan".to_owned()));

    assert!(
        matches!(&events[1], AgentEvent::Message { text } if text == "Reading the repository.")
    );
    let AgentEvent::ToolCall { call_id, tool, .. } = &events[2] else {
        panic!("a tool call: {events:?}");
    };
    assert_eq!(tool, "mcp__orquestra__get_status");
    assert!(
        matches!(&events[3], AgentEvent::ToolResult { call_id: id, is_error: false, output }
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
