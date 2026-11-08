//! The fake agent's MCP client: Streamable HTTP over blocking `ureq`, written independently of
//! the server's SDK so the server is tested against a client that is not its own.
//!
//! The request sequence is the one Claude Code 2.1.319 was recorded sending
//! (`docs/concepts/agent-cli-contracts.md`): a `server/discover` probe (an error is fine),
//! `initialize` with protocol `2025-11-25`, `notifications/initialized`, `tools/list`, then
//! `tools/call` with `_meta.progressToken` and `_meta["claudecode/toolUseId"]`. Responses are
//! plain JSON or an SSE stream; progress notifications on the stream are echoed on stderr as
//! `fake-agent-progress {"token":...,"progress":...}`, and every response as
//! `fake-agent-mcp {"method":...,"status":...,"body":...}`.

use std::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::path::Path;

use serde_json::{Map, Value, json};

/// The protocol version Claude Code asks for.
const PROTOCOL_VERSION: &str = "2025-11-25";

/// The result of a `tools/call`, shaped for a `tool_result` line.
#[derive(Debug)]
pub struct ToolOutcome {
    /// A list of content blocks.
    pub content: Value,
    /// A JSON-RPC error, an HTTP error status or a result with `isError: true`.
    pub is_error: bool,
}

#[derive(Debug)]
pub struct McpClient {
    agent: ureq::Agent,
    url: String,
    server_name: String,
    headers: Vec<(String, String)>,
    session: Option<String>,
    initialized: bool,
    next_id: u64,
}

/// One HTTP exchange, after reading the whole (JSON or SSE) body.
#[derive(Debug)]
struct Reply {
    status: u16,
    /// The JSON-RPC message answering the request, when there is one.
    message: Option<Value>,
    /// The body as text when it was not a JSON-RPC answer.
    text: String,
}

impl McpClient {
    /// Reads the first server of an MCP config file (`{"mcpServers":{name:{url,headers}}}`).
    /// `token_override` replaces the bearer token; `origin` adds an `Origin` header.
    pub fn from_config_file(
        path: &Path,
        token_override: Option<&str>,
        origin: Option<&str>,
    ) -> Result<Self, String> {
        let text = fs::read_to_string(path)
            .map_err(|error| format!("cannot read MCP config {}: {error}", path.display()))?;
        let config: Value = serde_json::from_str(&text)
            .map_err(|error| format!("MCP config {} is not JSON: {error}", path.display()))?;
        let servers = config
            .get("mcpServers")
            .and_then(Value::as_object)
            .ok_or("the MCP config has no `mcpServers` object")?;
        let (name, server) = servers
            .iter()
            .next()
            .ok_or("the MCP config lists no server")?;
        let url = server
            .get("url")
            .and_then(Value::as_str)
            .ok_or("the MCP server has no `url`")?
            .to_owned();
        let mut headers: Vec<(String, String)> = server
            .get("headers")
            .and_then(Value::as_object)
            .map(|map| {
                map.iter()
                    .filter_map(|(key, value)| Some((key.clone(), value.as_str()?.to_owned())))
                    .collect()
            })
            .unwrap_or_default();
        if let Some(token) = token_override {
            headers.retain(|(key, _)| !key.eq_ignore_ascii_case("authorization"));
            headers.push(("Authorization".to_owned(), format!("Bearer {token}")));
        }
        if let Some(origin) = origin {
            headers.push(("Origin".to_owned(), origin.to_owned()));
        }
        // 4xx and 5xx are answers to echo and check, not transport errors.
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .user_agent("orquestra-fake-agent")
            .build()
            .into();
        Ok(Self {
            agent,
            url,
            server_name: name.clone(),
            headers,
            session: None,
            initialized: false,
            next_id: 0,
        })
    }

    /// The name tools are prefixed with: `mcp__<server_name>__<tool>`.
    pub fn server_name(&self) -> &str {
        &self.server_name
    }

    /// The handshake Claude Code does before the first `init` line. Returns the tool names.
    /// An `Err` is also echoed; the caller reports the server as failed and goes on.
    pub fn connect(&mut self) -> Result<Vec<String>, String> {
        // The probe's answer does not matter: servers that do not know it reply with an error.
        let _ = self.request("server/discover", json!({}));

        let initialize = self.request(
            "initialize",
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": { "roots": {}, "elicitation": {} },
                "clientInfo": { "name": "orquestra-fake-agent", "version": "0.1.0" },
            }),
        )?;
        require_result(&initialize, "initialize")?;
        self.initialized = true;
        self.notify("notifications/initialized")?;

        let list = self.request("tools/list", json!({}))?;
        let result = require_result(&list, "tools/list")?;
        Ok(result
            .get("tools")
            .and_then(Value::as_array)
            .map(|tools| {
                tools
                    .iter()
                    .filter_map(|tool| tool.get("name")?.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default())
    }

    /// Calls a tool and waits for its answer, however long the server takes.
    pub fn call_tool(&mut self, tool: &str, arguments: &Value, tool_use_id: &str) -> ToolOutcome {
        // The token is the id of the request, like the TypeScript SDK's.
        let token = self.next_id + 1;
        let reply = self.request(
            "tools/call",
            json!({
                "name": tool,
                "arguments": arguments,
                "_meta": { "progressToken": token, "claudecode/toolUseId": tool_use_id },
            }),
        );
        match reply {
            Err(error) => text_outcome(format!("MCP transport error: {error}")),
            Ok(reply) if reply.status >= 400 => {
                text_outcome(format!("HTTP {}: {}", reply.status, reply.text.trim()))
            }
            Ok(reply) => match reply.message {
                Some(message) => match (message.get("result"), message.get("error")) {
                    (Some(result), _) => ToolOutcome {
                        content: result.get("content").cloned().unwrap_or_else(|| json!([])),
                        is_error: result
                            .get("isError")
                            .and_then(Value::as_bool)
                            .unwrap_or(false),
                    },
                    (None, Some(error)) => text_outcome(format!("MCP error: {error}")),
                    (None, None) => text_outcome(format!("MCP reply without a result: {message}")),
                },
                None => text_outcome("MCP reply without a JSON-RPC message".to_owned()),
            },
        }
    }

    /// Sends a request and reads its answer.
    fn request(&mut self, method: &str, params: Value) -> Result<Reply, String> {
        self.next_id += 1;
        let id = self.next_id;
        let body = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        let reply = self.post(&body, Some(id))?;
        let echoed = reply
            .message
            .clone()
            .unwrap_or_else(|| text_or_null(&reply.text));
        echo(
            "fake-agent-mcp",
            &json!({ "method": method, "status": reply.status, "body": echoed }),
        );
        Ok(reply)
    }

    /// Sends a notification; any 2xx is fine.
    fn notify(&mut self, method: &str) -> Result<(), String> {
        let body = json!({ "jsonrpc": "2.0", "method": method });
        let reply = self.post(&body, None)?;
        echo(
            "fake-agent-mcp",
            &json!({ "method": method, "status": reply.status, "body": text_or_null(&reply.text) }),
        );
        if reply.status / 100 == 2 {
            Ok(())
        } else {
            Err(format!("{method} answered HTTP {}", reply.status))
        }
    }

    fn post(&mut self, body: &Value, expect_id: Option<u64>) -> Result<Reply, String> {
        let mut request = self
            .agent
            .post(&self.url)
            .header("Accept", "application/json, text/event-stream")
            .header("Content-Type", "application/json");
        for (key, value) in &self.headers {
            request = request.header(key.as_str(), value.as_str());
        }
        if let Some(session) = &self.session {
            request = request.header("Mcp-Session-Id", session.as_str());
        }
        if self.initialized {
            request = request.header("MCP-Protocol-Version", PROTOCOL_VERSION);
        }
        let response = request
            .send(body.to_string().as_str())
            .map_err(|error| error.to_string())?;

        let status = response.status().as_u16();
        let content_type = response
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if let Some(session) = response
            .headers()
            .get("mcp-session-id")
            .and_then(|value| value.to_str().ok())
        {
            self.session = Some(session.to_owned());
        }
        let mut reader = BufReader::new(response.into_body().into_reader());

        if status / 100 == 2 && content_type.starts_with("text/event-stream") {
            let message = read_sse(&mut reader, expect_id)?;
            return Ok(Reply {
                status,
                message,
                text: String::new(),
            });
        }
        let mut text = String::new();
        io::Read::read_to_string(&mut reader, &mut text)
            .map_err(|error| format!("cannot read the response: {error}"))?;
        let message = serde_json::from_str::<Value>(&text)
            .ok()
            .filter(|value| value.get("jsonrpc").is_some());
        Ok(Reply {
            status,
            message,
            text,
        })
    }
}

/// Reads SSE events until the JSON-RPC answer to request `expect_id` arrives (progress
/// notifications on the way are echoed) or the stream ends.
fn read_sse(reader: &mut impl BufRead, expect_id: Option<u64>) -> Result<Option<Value>, String> {
    let mut data = String::new();
    let mut line = String::new();
    loop {
        line.clear();
        let read = reader
            .read_line(&mut line)
            .map_err(|error| format!("cannot read the event stream: {error}"))?;
        let ended = read == 0;
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if !ended && !trimmed.is_empty() {
            if let Some(rest) = trimmed.strip_prefix("data:") {
                if !data.is_empty() {
                    data.push('\n');
                }
                data.push_str(rest.strip_prefix(' ').unwrap_or(rest));
            }
            // Comments (keep-alives), `event:`, `id:` and `retry:` lines carry nothing we use.
            continue;
        }
        // A blank line (or the end of the stream) closes the event.
        if !data.is_empty() {
            let event = std::mem::take(&mut data);
            if let Ok(message) = serde_json::from_str::<Value>(&event) {
                if message.get("method").and_then(Value::as_str) == Some("notifications/progress") {
                    echo_progress(&message);
                } else if is_answer(&message, expect_id) {
                    return Ok(Some(message));
                }
            }
        }
        if ended {
            return Ok(None);
        }
    }
}

fn is_answer(message: &Value, expect_id: Option<u64>) -> bool {
    let has_outcome = message.get("result").is_some() || message.get("error").is_some();
    has_outcome && message.get("id").and_then(Value::as_u64) == expect_id
}

fn echo_progress(message: &Value) {
    let params = message.get("params").unwrap_or(&Value::Null);
    echo(
        "fake-agent-progress",
        &json!({
            "token": params.get("progressToken").cloned().unwrap_or(Value::Null),
            "progress": params.get("progress").cloned().unwrap_or(Value::Null),
        }),
    );
}

fn echo(prefix: &str, value: &Value) {
    let mut stderr = io::stderr().lock();
    // A closed stderr must not stop the run.
    let _ = writeln!(stderr, "{prefix} {value}");
}

fn text_or_null(text: &str) -> Value {
    if text.trim().is_empty() {
        Value::Null
    } else {
        Value::String(text.trim().to_owned())
    }
}

fn text_outcome(text: String) -> ToolOutcome {
    ToolOutcome {
        content: json!([{ "type": "text", "text": text }]),
        is_error: true,
    }
}

/// The `result` of a successful answer, or a description of what went wrong.
fn require_result<'a>(reply: &'a Reply, method: &str) -> Result<&'a Map<String, Value>, String> {
    if reply.status / 100 != 2 {
        return Err(format!("{method} answered HTTP {}", reply.status));
    }
    reply
        .message
        .as_ref()
        .and_then(|message| message.get("result"))
        .and_then(Value::as_object)
        .ok_or_else(|| format!("{method} has no result"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sse_returns_the_answer_and_skips_progress_and_comments() {
        let stream = ": keep-alive\n\n\
            data: {\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\",\"params\":{\"progressToken\":3,\"progress\":1}}\n\n\
            id: 7\nevent: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{\"ok\":true}}\n\n";
        let message = read_sse(&mut stream.as_bytes(), Some(3)).unwrap().unwrap();
        assert_eq!(message["result"]["ok"], true);
    }

    #[test]
    fn sse_ignores_answers_to_other_requests_and_ends_with_none() {
        let stream = "data: {\"jsonrpc\":\"2.0\",\"id\":9,\"result\":{}}\n\n";
        assert!(read_sse(&mut stream.as_bytes(), Some(3)).unwrap().is_none());
    }

    #[test]
    fn sse_joins_multi_line_data_and_takes_an_unterminated_last_event() {
        let stream = "data: {\"jsonrpc\":\"2.0\",\ndata: \"id\":1,\"result\":{}}";
        assert!(read_sse(&mut stream.as_bytes(), Some(1)).unwrap().is_some());
    }

    #[test]
    fn config_takes_the_first_server_and_applies_overrides() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mcp.json");
        fs::write(
            &path,
            r#"{"mcpServers":{"orquestra":{"type":"http","url":"http://127.0.0.1:1/mcp","headers":{"Authorization":"Bearer real"}}}}"#,
        )
        .unwrap();
        let client =
            McpClient::from_config_file(&path, Some("wrong"), Some("http://evil")).unwrap();
        assert_eq!(client.server_name(), "orquestra");
        assert_eq!(
            client.headers,
            [
                ("Authorization".to_owned(), "Bearer wrong".to_owned()),
                ("Origin".to_owned(), "http://evil".to_owned()),
            ]
        );
    }
}
