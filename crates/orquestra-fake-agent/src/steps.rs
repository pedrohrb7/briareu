//! The `steps` list: a scripted agent session. Steps run in order against stdin (messages), the
//! MCP server (tool calls) and stdout (`stream-json` lines from `stream.rs`).

use std::collections::VecDeque;
use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::thread;
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::Value;

use crate::mcp::McpClient;
use crate::stream::{self, Ids, Totals, TurnSummary};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    /// Read messages until `count` of them contain `contains`, then start a turn.
    Wait(WaitStep),
    /// Call an MCP tool, printing the `tool_use` and `tool_result` lines around it.
    Call(CallStep),
    /// Print an assistant text line.
    Say(SayStep),
    /// Print the `result` line that ends the turn.
    EndTurn(EndTurnStep),
    /// Exit with a code now.
    Exit(ExitStep),
    /// Sleep until killed (written as the string `"hang"`).
    Hang,
}

#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WaitStep {
    /// Text a message must contain to count (empty matches every message).
    pub contains: String,
    /// How many matching messages to read.
    pub count: usize,
}

impl Default for WaitStep {
    fn default() -> Self {
        Self {
            contains: String::new(),
            count: 1,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CallStep {
    /// The tool name without the `mcp__<server>__` prefix.
    pub tool: String,
    #[serde(default = "empty_object")]
    pub arguments: Value,
    #[serde(default)]
    pub expect: Expect,
}

fn empty_object() -> Value {
    Value::Object(serde_json::Map::new())
}

/// What a call must come back as; a mismatch fails the run (exit 3).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Expect {
    /// A result without `isError` (the default).
    #[default]
    Ok,
    /// A JSON-RPC error, an HTTP error status or `isError: true`.
    Error,
    /// Either.
    Any,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SayStep {
    pub text: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct EndTurnStep {
    /// Cost of this turn; `total_cost_usd` adds it to the turns before.
    pub cost_usd: f64,
    /// Print the `result` with `is_error: true`.
    pub is_error: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExitStep {
    pub code: u8,
}

/// How a list of steps ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Flow {
    /// Every step ran.
    Done,
    /// An `exit` step.
    Exit(u8),
    /// A `wait` found stdin closed: the process ends like the CLI does (exit 0).
    InputEnded,
}

/// Messages from stdin: those already read, then those a reader thread sends.
pub struct Inbox {
    pending: VecDeque<String>,
    incoming: Receiver<String>,
}

impl Inbox {
    pub fn new(pending: VecDeque<String>, incoming: Receiver<String>) -> Self {
        Self { pending, incoming }
    }

    fn next(&mut self) -> Option<String> {
        self.pending
            .pop_front()
            .or_else(|| self.incoming.recv().ok())
    }

    /// Reads (and drops) messages until stdin closes.
    pub fn drain(&mut self) {
        while self.next().is_some() {}
    }
}

/// Where cumulative totals survive a `--resume`.
pub struct StateFile {
    pub path: PathBuf,
}

/// Everything a session needs to run steps.
pub struct Session {
    pub session_id: String,
    pub model: String,
    pub cwd: String,
    pub inbox: Inbox,
    pub mcp: Option<McpClient>,
    pub totals: Totals,
    pub totals_file: Option<StateFile>,
    ids: Ids,
    started: bool,
    tools: Vec<String>,
    server_connected: bool,
    turn_open: bool,
    turn_started: Option<Instant>,
    turn_lines: u64,
    last_text: String,
}

impl Session {
    pub fn new(
        session_id: String,
        model: String,
        cwd: String,
        inbox: Inbox,
        mcp: Option<McpClient>,
        totals: Totals,
        totals_file: Option<StateFile>,
    ) -> Self {
        Self {
            session_id,
            model,
            cwd,
            inbox,
            mcp,
            totals,
            totals_file,
            ids: Ids::default(),
            started: false,
            tools: Vec::new(),
            server_connected: false,
            turn_open: false,
            turn_started: None,
            turn_lines: 0,
            last_text: String::new(),
        }
    }

    pub fn run(&mut self, steps: &[Step]) -> io::Result<Flow> {
        for step in steps {
            match step {
                Step::Wait(wait) => {
                    if !self.wait(wait) {
                        return Ok(Flow::InputEnded);
                    }
                    self.open_turn()?;
                }
                Step::Call(call) => self.call(call)?,
                Step::Say(say) => {
                    self.open_turn()?;
                    self.last_text.clone_from(&say.text);
                    let line = stream::assistant_text(
                        &mut self.ids,
                        &self.session_id,
                        &self.model,
                        &say.text,
                    );
                    self.print(&line)?;
                }
                Step::EndTurn(end) => self.end_turn(end)?,
                Step::Exit(exit) => return Ok(Flow::Exit(exit.code)),
                Step::Hang => loop {
                    thread::sleep(Duration::from_secs(3600));
                },
            }
        }
        Ok(Flow::Done)
    }

    /// Reads messages until `count` contain the text. `false` when stdin closed first.
    fn wait(&mut self, wait: &WaitStep) -> bool {
        let mut seen = 0;
        while seen < wait.count {
            let Some(message) = self.inbox.next() else {
                return false;
            };
            if message.contains(&wait.contains) {
                seen += 1;
            }
        }
        true
    }

    /// Starts a turn if none is open: connects to the MCP server on the first one (the real
    /// CLI does it at startup, before its first `init`), then prints `init`.
    fn open_turn(&mut self) -> io::Result<()> {
        if self.turn_open {
            return Ok(());
        }
        if !self.started {
            self.started = true;
            if let Some(mcp) = &mut self.mcp {
                match mcp.connect() {
                    Ok(names) => {
                        self.server_connected = true;
                        let server = mcp.server_name().to_owned();
                        self.tools = ["Glob", "Grep", "Read"]
                            .iter()
                            .map(|name| (*name).to_owned())
                            .chain(names.iter().map(|name| format!("mcp__{server}__{name}")))
                            .collect();
                    }
                    Err(error) => {
                        eprintln!("orquestra-fake-agent: MCP connection failed: {error}");
                    }
                }
            }
            if self.tools.is_empty() {
                self.tools = ["Glob", "Grep", "Read"]
                    .iter()
                    .map(|name| (*name).to_owned())
                    .collect();
            }
        }
        let server = self
            .mcp
            .as_ref()
            .map(|mcp| (mcp.server_name(), self.server_connected));
        let line = stream::init(
            &mut self.ids,
            &self.session_id,
            &self.cwd,
            &self.model,
            &self.tools,
            server,
        );
        self.print(&line)?;
        self.turn_open = true;
        self.turn_started = Some(Instant::now());
        self.turn_lines = 0;
        self.last_text.clear();
        Ok(())
    }

    fn call(&mut self, call: &CallStep) -> io::Result<()> {
        self.open_turn()?;
        let Some(mcp) = &self.mcp else {
            return Err(io::Error::other(
                "a `call` step needs `--mcp-config=<file>` in the arguments",
            ));
        };
        let name = format!("mcp__{}__{}", mcp.server_name(), call.tool);
        let tool_use_id = self.ids.tool_use();
        let line = stream::assistant_tool_use(
            &mut self.ids,
            &self.session_id,
            &self.model,
            &tool_use_id,
            &name,
            &call.arguments,
        );
        self.print(&line)?;

        let Some(mcp) = &mut self.mcp else {
            return Err(io::Error::other("the MCP client disappeared"));
        };
        let outcome = mcp.call_tool(&call.tool, &call.arguments, &tool_use_id);
        let line = stream::tool_result(
            &mut self.ids,
            &self.session_id,
            &tool_use_id,
            &outcome.content,
            outcome.is_error,
        );
        self.print(&line)?;

        match (call.expect, outcome.is_error) {
            (Expect::Ok, true) => Err(io::Error::other(format!(
                "`{name}` was expected to succeed but failed: {}",
                outcome.content
            ))),
            (Expect::Error, false) => Err(io::Error::other(format!(
                "`{name}` was expected to fail but succeeded: {}",
                outcome.content
            ))),
            _ => Ok(()),
        }
    }

    fn end_turn(&mut self, end: &EndTurnStep) -> io::Result<()> {
        self.open_turn()?;
        self.totals.cost_usd += end.cost_usd;
        self.totals.turns += 1;
        let duration_ms = self.turn_started.map_or(0, |started| {
            u64::try_from(started.elapsed().as_millis()).unwrap_or(0)
        });
        let line = stream::result(
            &mut self.ids,
            &self.session_id,
            &self.model,
            &self.totals,
            &TurnSummary {
                text: &self.last_text,
                is_error: end.is_error,
                num_turns: self.turn_lines.max(1),
                duration_ms,
            },
        );
        self.print(&line)?;
        self.turn_open = false;
        if let Some(file) = &self.totals_file {
            let json = serde_json::to_string(&self.totals).map_err(io::Error::other)?;
            fs::write(&file.path, json)?;
        }
        Ok(())
    }

    fn print(&mut self, line: &Value) -> io::Result<()> {
        self.turn_lines += 1;
        let mut stdout = io::stdout().lock();
        writeln!(stdout, "{line}")?;
        stdout.flush()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    fn session(messages: &[&str]) -> Session {
        let (tx, rx) = mpsc::channel();
        drop(tx);
        let pending = messages.iter().map(|m| (*m).to_owned()).collect();
        Session::new(
            "s".into(),
            "m".into(),
            "/".into(),
            Inbox::new(pending, rx),
            None,
            Totals::default(),
            None,
        )
    }

    #[test]
    fn steps_parse_in_their_documented_shapes() {
        let steps: Vec<Step> = serde_json::from_str(
            r#"[{"wait":{"contains":"x","count":2}},
                {"call":{"tool":"t","expect":"error"}},
                {"say":{"text":"hi"}},
                {"end_turn":{"cost_usd":0.5}},
                {"exit":{"code":4}},
                "hang"]"#,
        )
        .unwrap();
        assert_eq!(steps.len(), 6);
        let Step::Call(call) = &steps[1] else {
            panic!("a call")
        };
        assert_eq!(call.expect, Expect::Error);
        assert_eq!(call.arguments, serde_json::json!({}));
    }

    #[test]
    fn steps_reject_unknown_fields() {
        assert!(serde_json::from_str::<Step>(r#"{"say":{"txt":"hi"}}"#).is_err());
        assert!(serde_json::from_str::<Step>(r#"{"wait":{"contain":"x"}}"#).is_err());
    }

    #[test]
    fn wait_counts_matching_messages_only() {
        let mut session = session(&["a", "go", "b", "go"]);
        let wait = WaitStep {
            contains: "go".into(),
            count: 2,
        };
        assert!(session.wait(&wait));
        // Both "go" messages were read; nothing is left.
        assert!(!session.wait(&WaitStep::default()));
    }

    #[test]
    fn wait_reports_a_closed_stdin() {
        let mut session = session(&["a"]);
        let wait = WaitStep {
            contains: "never".into(),
            count: 1,
        };
        assert!(!session.wait(&wait));
    }
}
