//! Claude Code adapter: `claude --print` with `--output-format stream-json`.
//!
//! Stream format, as verified against Claude Code 2.1.319 (see
//! `docs/concepts/agent-cli-contracts.md`):
//! - `system` / `init` opens the run with the session id, model, tools and CLI version. Other
//!   `system` subtypes (hooks, status) are ignored.
//! - `assistant` lines carry content blocks (`text`, `tool_use`, `thinking`). Several lines can
//!   belong to one model call: they share `message.id`, and their usage grows as the call
//!   streams, so it is only an estimate until the `result` line. API failures arrive as
//!   synthetic `assistant` lines flagged `is_api_error_message`.
//! - `user` lines carry `tool_result` blocks, plus a top-level `tool_use_result` with structured
//!   details. For `Write` and `Edit` it has `filePath`, and `Write` adds `type`: `create` or
//!   `update`.
//! - `result` closes the run. Its `is_error` is authoritative: a failed run can still report
//!   `subtype: "success"`.
//! - Any other line type (for example `rate_limit_event`) is ignored.
//!
//! JSON `null` is treated like a missing field throughout, since the CLI emits it freely.

use std::collections::HashMap;
use std::path::Path;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer};
use serde_json::Value;

use super::{
    AgentAdapter, LaunchError, LaunchRequest, LaunchSpec, ParseError, PermissionMode, Provider,
    StreamParser,
};
use crate::event::{AgentEvent, FileChange, RunResult, TokenUsage};

/// Tools a worker gets. Without an explicit list Claude Code also exposes orchestration tools
/// (subagents, workflows, messaging, worktrees, cron) that would let a worker act outside the
/// orchestrator's control.
pub const WORKER_TOOLS: &[&str] = &["Read", "Edit", "Write", "Glob", "Grep", "Bash"];

/// Tools whose structured result names a file the agent wrote.
const FILE_WRITING_TOOLS: &[&str] = &["Write", "Edit", "MultiEdit", "NotebookEdit"];

const SHELL_TOOL: &str = "Bash";

/// Launches and reads Claude Code workers.
#[derive(Debug, Clone)]
pub struct ClaudeCodeAdapter {
    program: String,
}

impl ClaudeCodeAdapter {
    /// Uses the `claude` binary found on `PATH`.
    pub fn new() -> Self {
        Self::with_program("claude")
    }

    pub fn with_program(program: impl Into<String>) -> Self {
        Self {
            program: program.into(),
        }
    }
}

impl Default for ClaudeCodeAdapter {
    fn default() -> Self {
        Self::new()
    }
}

impl AgentAdapter for ClaudeCodeAdapter {
    fn provider(&self) -> Provider {
        Provider::ClaudeCode
    }

    fn launch_spec(&self, request: &LaunchRequest) -> Result<LaunchSpec, LaunchError> {
        request.validate()?;

        // Values always use the `--flag=value` form, so a value that starts with `-` can never
        // be read as another flag.
        let mut args = vec![
            "--print".to_owned(),
            "--output-format=stream-json".to_owned(),
            "--verbose".to_owned(),
            // Only the repository's own settings: the user's global hooks, plugins and MCP
            // servers must not run inside workers.
            "--setting-sources=project".to_owned(),
            "--strict-mcp-config".to_owned(),
            // Nobody answers permission prompts yet, so anything that would prompt is denied
            // (and reported in the result) instead of blocking the run.
            "--permission-prompts=none".to_owned(),
            format!("--tools={}", WORKER_TOOLS.join(",")),
            format!(
                "--permission-mode={}",
                permission_mode_arg(request.permission_mode)
            ),
        ];
        if let Some(model) = &request.model {
            args.push(format!("--model={model}"));
        }
        if let Some(budget) = request.max_budget_usd {
            args.push(format!("--max-budget-usd={budget}"));
        }
        if let Some(session_id) = &request.resume_session_id {
            args.push(format!("--resume={session_id}"));
        }
        if let Some(config) = &request.mcp_config {
            args.push(format!("--mcp-config={}", config.display()));
        }

        Ok(LaunchSpec {
            program: self.program.clone(),
            args,
            working_dir: request.working_dir.clone(),
            stdin: Some(request.brief.clone()),
        })
    }

    fn parser(&self) -> Box<dyn StreamParser> {
        Box::new(ClaudeCodeParser::default())
    }
}

fn permission_mode_arg(mode: PermissionMode) -> &'static str {
    match mode {
        PermissionMode::AcceptEdits => "acceptEdits",
        PermissionMode::Plan => "plan",
        PermissionMode::BypassPermissions => "bypassPermissions",
    }
}

/// Parses one Claude Code run. Remembers the session's working directory and which tool each
/// call id belongs to, so results can be attributed.
#[derive(Debug, Default)]
pub struct ClaudeCodeParser {
    cwd: Option<String>,
    tools_by_call: HashMap<String, String>,
}

impl StreamParser for ClaudeCodeParser {
    fn parse_line(&mut self, line: &str) -> Result<Vec<AgentEvent>, ParseError> {
        if line.trim().is_empty() {
            return Ok(Vec::new());
        }
        let value: Value = serde_json::from_str(line).map_err(ParseError::InvalidJson)?;
        let object = value.as_object().ok_or(ParseError::NotAnObject)?;
        let line_type = object.get("type").and_then(Value::as_str).unwrap_or("");
        let subtype = object.get("subtype").and_then(Value::as_str).unwrap_or("");

        match (line_type, subtype) {
            ("system", "init") => {
                let init: InitLine = decode("system/init", value)?;
                Ok(self.on_init(init))
            }
            ("assistant", _) => {
                let assistant: AssistantLine = decode("assistant", value)?;
                Ok(self.on_assistant(assistant))
            }
            ("user", _) => {
                let user: UserLine = decode("user", value)?;
                Ok(self.on_user(user))
            }
            ("result", _) => {
                let result: ResultLine = decode("result", value)?;
                Ok(vec![AgentEvent::Completed(result.into())])
            }
            _ => Ok(Vec::new()),
        }
    }
}

impl ClaudeCodeParser {
    fn on_init(&mut self, init: InitLine) -> Vec<AgentEvent> {
        self.cwd = init.cwd;
        vec![AgentEvent::SessionStarted {
            session_id: init.session_id,
            model: init.model,
            tools: init.tools,
            cli_version: init.claude_code_version,
        }]
    }

    fn on_assistant(&mut self, line: AssistantLine) -> Vec<AgentEvent> {
        let message = line.message;
        if line.is_api_error_message {
            // Written by the CLI, not the model: report it as an error, and skip its usage,
            // which is zero under a made-up message id.
            let text = text_of(&message.content);
            let message = if text.is_empty() {
                line.error
                    .unwrap_or_else(|| "the provider API returned an error".to_owned())
            } else {
                text
            };
            return vec![AgentEvent::Error { message }];
        }

        let mut events = Vec::new();
        for block in message.content {
            match block {
                AssistantBlock::Text { text } if !text.trim().is_empty() => {
                    events.push(AgentEvent::Message { text });
                }
                AssistantBlock::ToolUse { id, name, input } => {
                    if name == SHELL_TOOL {
                        let command = input
                            .get("command")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned();
                        events.push(AgentEvent::Command {
                            call_id: id.clone(),
                            command,
                        });
                    } else {
                        events.push(AgentEvent::ToolCall {
                            call_id: id.clone(),
                            tool: name.clone(),
                            input,
                        });
                    }
                    self.tools_by_call.insert(id, name);
                }
                AssistantBlock::Text { .. } | AssistantBlock::Other => {}
            }
        }
        if let Some(usage) = message.usage {
            events.push(AgentEvent::Usage {
                message_id: message.id,
                usage: usage.into(),
            });
        }
        events
    }

    fn on_user(&mut self, line: UserLine) -> Vec<AgentEvent> {
        let Some(UserContent::Blocks(blocks)) = line.message.content else {
            return Vec::new();
        };
        let results: Vec<(String, bool, Value)> = blocks
            .into_iter()
            .filter_map(|block| match block {
                UserBlock::ToolResult {
                    tool_use_id,
                    is_error,
                    content,
                } => Some((tool_use_id, is_error, content)),
                UserBlock::Other => None,
            })
            .collect();

        // `tool_use_result` belongs to the whole line, so it can only be attributed when the
        // line holds exactly one tool result.
        let file_change = match (results.as_slice(), &line.tool_use_result) {
            ([(call_id, false, _)], Some(details)) => self.file_change(call_id, details),
            _ => None,
        };

        let mut events: Vec<AgentEvent> = results
            .into_iter()
            .map(|(call_id, is_error, content)| AgentEvent::ToolResult {
                call_id,
                is_error,
                output: flatten_text(&content),
            })
            .collect();
        events.extend(file_change);
        events
    }

    fn file_change(&self, call_id: &str, details: &Value) -> Option<AgentEvent> {
        let tool = self.tools_by_call.get(call_id)?;
        if !FILE_WRITING_TOOLS.contains(&tool.as_str()) {
            return None;
        }
        let path = details.get("filePath")?.as_str()?;
        let change = match details.get("type").and_then(Value::as_str) {
            Some("create") => FileChange::Created,
            _ => FileChange::Modified,
        };
        Some(AgentEvent::FileChanged {
            path: self.relative_to_cwd(path),
            change,
        })
    }

    fn relative_to_cwd(&self, path: &str) -> String {
        self.cwd
            .as_deref()
            .and_then(|cwd| Path::new(path).strip_prefix(cwd).ok())
            .map(|relative| relative.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_owned())
    }
}

fn decode<T: DeserializeOwned>(line_type: &str, value: Value) -> Result<T, ParseError> {
    serde_json::from_value(value).map_err(|source| ParseError::UnexpectedShape {
        line_type: line_type.to_owned(),
        source,
    })
}

/// Deserializes `null` like a missing field.
fn null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

/// Tool result content is either a string or a list of content blocks.
fn flatten_text(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter_map(|block| block.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn text_of(blocks: &[AssistantBlock]) -> String {
    blocks
        .iter()
        .filter_map(|block| match block {
            AssistantBlock::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[derive(Deserialize)]
struct InitLine {
    session_id: String,
    model: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    tools: Vec<String>,
    claude_code_version: Option<String>,
    cwd: Option<String>,
}

#[derive(Deserialize)]
struct AssistantLine {
    message: AssistantMessage,
    #[serde(default, deserialize_with = "null_as_default")]
    is_api_error_message: bool,
    error: Option<String>,
}

#[derive(Deserialize)]
struct AssistantMessage {
    id: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    content: Vec<AssistantBlock>,
    usage: Option<WireUsage>,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum AssistantBlock {
    Text {
        text: String,
    },
    ToolUse {
        id: String,
        name: String,
        #[serde(default)]
        input: Value,
    },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct UserLine {
    message: UserMessage,
    tool_use_result: Option<Value>,
}

#[derive(Deserialize)]
struct UserMessage {
    content: Option<UserContent>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum UserContent {
    Blocks(Vec<UserBlock>),
    Text(#[allow(dead_code)] String),
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum UserBlock {
    ToolResult {
        tool_use_id: String,
        #[serde(default, deserialize_with = "null_as_default")]
        is_error: bool,
        #[serde(default)]
        content: Value,
    },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct ResultLine {
    subtype: Option<String>,
    is_error: Option<bool>,
    result: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    errors: Vec<Value>,
    session_id: Option<String>,
    total_cost_usd: Option<f64>,
    #[serde(default, deserialize_with = "null_as_default")]
    usage: WireUsage,
    num_turns: Option<u32>,
    duration_ms: Option<u64>,
}

impl From<ResultLine> for RunResult {
    fn from(line: ResultLine) -> Self {
        let is_error = line
            .is_error
            .unwrap_or_else(|| line.subtype.as_deref() != Some("success"));
        let text = line.result.or_else(|| {
            let errors: Vec<String> = line.errors.iter().map(flatten_text).collect();
            (!errors.is_empty()).then(|| errors.join("\n"))
        });
        Self {
            is_error,
            text,
            session_id: line.session_id,
            cost_usd: line.total_cost_usd,
            usage: line.usage.into(),
            num_turns: line.num_turns,
            duration_ms: line.duration_ms,
        }
    }
}

#[derive(Deserialize, Default)]
struct WireUsage {
    #[serde(default, deserialize_with = "null_as_default")]
    input_tokens: u64,
    #[serde(default, deserialize_with = "null_as_default")]
    output_tokens: u64,
    #[serde(default, deserialize_with = "null_as_default")]
    cache_read_input_tokens: u64,
    #[serde(default, deserialize_with = "null_as_default")]
    cache_creation_input_tokens: u64,
}

impl From<WireUsage> for TokenUsage {
    fn from(wire: WireUsage) -> Self {
        Self {
            input: wire.input_tokens,
            output: wire.output_tokens,
            cache_read: wire.cache_read_input_tokens,
            cache_write: wire.cache_creation_input_tokens,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn parse(parser: &mut ClaudeCodeParser, line: &str) -> Vec<AgentEvent> {
        parser.parse_line(line).expect("line parses")
    }

    fn launch(request: &LaunchRequest) -> LaunchSpec {
        ClaudeCodeAdapter::new()
            .launch_spec(request)
            .expect("valid request")
    }

    #[test]
    fn launch_spec_isolates_the_worker_and_sends_the_brief_on_stdin() {
        let request = LaunchRequest::new("Add a test", "/tmp/wt-1");

        let spec = launch(&request);

        assert_eq!(spec.program, "claude");
        assert_eq!(spec.working_dir, PathBuf::from("/tmp/wt-1"));
        assert_eq!(spec.stdin.as_deref(), Some("Add a test"));
        assert_eq!(
            spec.args,
            [
                "--print",
                "--output-format=stream-json",
                "--verbose",
                "--setting-sources=project",
                "--strict-mcp-config",
                "--permission-prompts=none",
                "--tools=Read,Edit,Write,Glob,Grep,Bash",
                "--permission-mode=acceptEdits",
            ]
        );
    }

    #[test]
    fn launch_spec_passes_optional_settings() {
        let mut request = LaunchRequest::new("brief", "/tmp/wt-2");
        request.model = Some("haiku".into());
        request.permission_mode = PermissionMode::Plan;
        request.max_budget_usd = Some(0.5);
        request.resume_session_id = Some("abc".into());
        request.mcp_config = Some(PathBuf::from("/tmp/mcp.json"));

        let spec = ClaudeCodeAdapter::with_program("/opt/claude")
            .launch_spec(&request)
            .expect("valid request");

        assert_eq!(spec.program, "/opt/claude");
        let tail: Vec<&str> = spec.args[7..].iter().map(String::as_str).collect();
        assert_eq!(
            tail,
            [
                "--permission-mode=plan",
                "--model=haiku",
                "--max-budget-usd=0.5",
                "--resume=abc",
                "--mcp-config=/tmp/mcp.json",
            ]
        );
    }

    #[test]
    fn values_that_look_like_flags_stay_values() {
        let mut request = LaunchRequest::new("brief", "/tmp/wt-3");
        request.model = Some("--dangerously-skip-permissions".into());

        let spec = launch(&request);

        assert!(
            spec.args
                .contains(&"--model=--dangerously-skip-permissions".to_owned())
        );
        assert!(
            !spec
                .args
                .contains(&"--dangerously-skip-permissions".to_owned())
        );
    }

    #[test]
    fn launch_spec_rejects_invalid_requests() {
        let adapter = ClaudeCodeAdapter::new();
        let mut request = LaunchRequest::new("brief", "/tmp/wt-4");
        request.max_budget_usd = Some(f64::NAN);
        assert!(matches!(
            adapter.launch_spec(&request),
            Err(LaunchError::InvalidBudget(_))
        ));

        let request = LaunchRequest::new("  ", "/tmp/wt-4");
        assert_eq!(
            adapter.launch_spec(&request),
            Err(LaunchError::Empty { field: "brief" })
        );
    }

    #[test]
    fn blank_lines_and_unknown_types_yield_nothing() {
        let mut parser = ClaudeCodeParser::default();

        assert!(parse(&mut parser, "   ").is_empty());
        assert!(parse(&mut parser, r#"{"type":"rate_limit_event","x":1}"#).is_empty());
        assert!(parse(&mut parser, r#"{"type":"system","subtype":"hook_started"}"#).is_empty());
        assert!(parse(&mut parser, r#"{"no_type":true}"#).is_empty());
    }

    #[test]
    fn rejects_lines_that_are_not_json_objects() {
        let mut parser = ClaudeCodeParser::default();

        assert!(matches!(
            parser.parse_line("Error: something went wrong"),
            Err(ParseError::InvalidJson(_))
        ));
        assert!(matches!(
            parser.parse_line("[1,2]"),
            Err(ParseError::NotAnObject)
        ));
    }

    #[test]
    fn reports_known_lines_with_an_unexpected_shape() {
        let mut parser = ClaudeCodeParser::default();

        let error = parser
            .parse_line(r#"{"type":"assistant","message":"not an object"}"#)
            .unwrap_err();

        assert!(
            matches!(error, ParseError::UnexpectedShape { ref line_type, .. } if line_type == "assistant")
        );
    }

    #[test]
    fn null_fields_are_treated_as_missing() {
        let mut parser = ClaudeCodeParser::default();

        let events = parse(
            &mut parser,
            r#"{"type":"assistant","message":{"id":"m1","content":null,"usage":{"input_tokens":3,"output_tokens":null}},"is_api_error_message":null}"#,
        );
        assert_eq!(
            events,
            [AgentEvent::Usage {
                message_id: Some("m1".into()),
                usage: TokenUsage {
                    input: 3,
                    ..TokenUsage::default()
                },
            }]
        );

        let events = parse(
            &mut parser,
            r#"{"type":"result","is_error":false,"usage":null,"errors":null}"#,
        );
        assert!(matches!(events.as_slice(), [AgentEvent::Completed(result)] if !result.is_error));
    }

    #[test]
    fn failed_edits_report_no_file_change() {
        let mut parser = ClaudeCodeParser::default();
        parse(
            &mut parser,
            r#"{"type":"assistant","message":{"id":"m1","content":[{"type":"tool_use","id":"t1","name":"Edit","input":{"file_path":"/w/a.rs"}}]}}"#,
        );

        let events = parse(
            &mut parser,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","is_error":true,"content":"String not found"}]},"tool_use_result":"Error: String not found"}"#,
        );

        assert_eq!(
            events,
            [AgentEvent::ToolResult {
                call_id: "t1".into(),
                is_error: true,
                output: "String not found".into(),
            }]
        );
    }

    #[test]
    fn line_level_details_are_not_attributed_when_a_line_has_several_results() {
        let mut parser = ClaudeCodeParser::default();
        parse(
            &mut parser,
            r#"{"type":"assistant","message":{"id":"m1","content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls"}},{"type":"tool_use","id":"t2","name":"Write","input":{"file_path":"/w/a.rs"}}]}}"#,
        );

        let events = parse(
            &mut parser,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"a.rs"},{"type":"tool_result","tool_use_id":"t2","content":"ok"}]},"tool_use_result":{"type":"create","filePath":"/w/a.rs"}}"#,
        );

        assert_eq!(events.len(), 2);
        assert!(
            events
                .iter()
                .all(|event| matches!(event, AgentEvent::ToolResult { .. }))
        );
    }

    #[test]
    fn synthetic_api_error_without_text_falls_back_to_the_error_code() {
        let mut parser = ClaudeCodeParser::default();

        let events = parse(
            &mut parser,
            r#"{"type":"assistant","message":{"id":"x","content":[],"usage":{"input_tokens":0}},"is_api_error_message":true,"error":"overloaded"}"#,
        );

        assert_eq!(
            events,
            [AgentEvent::Error {
                message: "overloaded".into()
            }]
        );
    }

    #[test]
    fn result_without_is_error_falls_back_to_subtype_and_errors() {
        let mut parser = ClaudeCodeParser::default();

        let events = parse(
            &mut parser,
            r#"{"type":"result","subtype":"error_max_turns","errors":["Reached max turns"]}"#,
        );

        let [AgentEvent::Completed(result)] = events.as_slice() else {
            panic!("expected one Completed event, got {events:?}");
        };
        assert!(result.is_error);
        assert_eq!(result.text.as_deref(), Some("Reached max turns"));
        assert_eq!(result.cost_usd, None);
    }
}
