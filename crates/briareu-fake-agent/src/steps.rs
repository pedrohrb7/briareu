//! The `steps` list: a scripted agent session. Steps run in order against stdin (messages), the
//! MCP server (tool calls) and stdout (`stream-json` lines from `stream.rs`).

use std::collections::VecDeque;
use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::Receiver;
use std::thread;
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::Value;

use crate::hooks::{Hooks, PreDecision};
use crate::mcp::McpClient;
use crate::stream::{self, BashOutcome, Decider, Ids, Totals, TurnSummary};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    /// Read messages until `count` of them contain `contains`, then start a turn.
    Wait(WaitStep),
    /// Call an MCP tool, printing the `tool_use` and `tool_result` lines around it.
    Call(CallStep),
    /// Run a `Bash` command the way the CLI does, with the hooks of `--settings`.
    Bash(BashStep),
    /// A `Monitor` call: a background watch started through the same hooks as `Bash`.
    Monitor(MonitorStep),
    /// An `Agent` (subagent) call through the `Agent` hooks of `--settings`.
    Agent(AgentStep),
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
pub struct BashStep {
    /// Run with `sh -c` in the working directory (unless a hook refuses it first). Its exit
    /// code decides between `PostToolUse` (0) and `PostToolUseFailure`.
    pub command: String,
    /// The tool input's `description`.
    #[serde(default)]
    pub description: String,
    /// Run the command without calling any hook, like a CLI whose hooks were lost: the
    /// guard's observation test needs a `Bash` call the hook never saw.
    #[serde(default)]
    pub skip_hooks: bool,
    /// What a user hook that rewrote the command would leave: `PostToolUse` carries this
    /// command in `tool_input` where `PreToolUse` carried `command`. The command that runs is
    /// still `command`, so a test can rewrite to a refused command without running it.
    #[serde(default)]
    pub rewrite: Option<String>,
}

/// A `Monitor` call. Exactly one of `command` (run to completion, like `Bash`) and `url`
/// (nothing runs) is given.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MonitorStep {
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    /// The tool input's `description`.
    #[serde(default)]
    pub description: String,
    /// Call no hook.
    #[serde(default)]
    pub skip_hooks: bool,
    /// As for `bash`: the command `PostToolUse` reports (a `command` watch only).
    #[serde(default)]
    pub rewrite: Option<String>,
}

/// An `Agent` call. The hooks see `subagent_type`, `description`, `prompt` and, when set,
/// `isolation`. A refusal prints the hook denial and nothing starts; otherwise a foreground
/// subagent starts and ends at once (`task_started`, `task_updated`, the call's result).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentStep {
    pub subagent_type: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub prompt: String,
    /// `tool_input.isolation` (`"worktree"`), left out of the input when `None`.
    #[serde(default)]
    pub isolation: Option<String>,
    /// Call no hook.
    #[serde(default)]
    pub skip_hooks: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SayStep {
    pub text: String,
}

#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct EndTurnStep {
    /// Cost of this turn; `total_cost_usd` adds it to the turns before.
    pub cost_usd: f64,
    /// Print the `result` with `is_error: true`.
    pub is_error: bool,
    /// How many `result` lines the turn prints (default 1; 0 counts as 1), like a run with a
    /// background task that wakes the agent again. Each line adds `cost_usd` and one turn to
    /// the totals, so `total_cost_usd` and `modelUsage` are cumulative across them.
    pub results: u32,
}

impl Default for EndTurnStep {
    fn default() -> Self {
        Self {
            cost_usd: 0.0,
            is_error: false,
            results: 1,
        }
    }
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
    /// The HTTP hooks of `--settings=<file>`, when the CLI was given one.
    pub hooks: Option<Hooks>,
    /// The launch loads the user's configuration (`--setting-sources` names `project`): the
    /// `init` line carries the configuration lists.
    pub mine: bool,
    /// Keys set on every `init` line after the fake's own (the scenario's `init_override`).
    pub init_override: serde_json::Map<String, Value>,
    ids: Ids,
    started: bool,
    tools: Vec<String>,
    server_connected: bool,
    turn_open: bool,
    turn_started: Option<Instant>,
    turn_lines: u64,
    last_text: String,
    /// `permission_denials` of the open turn: the calls a hook refused.
    denials: Vec<Value>,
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
            hooks: None,
            mine: false,
            init_override: serde_json::Map::new(),
            ids: Ids::default(),
            started: false,
            tools: Vec::new(),
            server_connected: false,
            turn_open: false,
            turn_started: None,
            turn_lines: 0,
            last_text: String::new(),
            denials: Vec::new(),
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
                Step::Bash(bash) => self.bash(bash)?,
                Step::Monitor(monitor) => self.monitor(monitor)?,
                Step::Agent(agent) => self.agent(agent)?,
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
                        eprintln!("briareu-fake-agent: MCP connection failed: {error}");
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
        let mut line = stream::init(
            &mut self.ids,
            &self.session_id,
            &self.cwd,
            &self.model,
            &self.tools,
            server,
            self.mine,
        );
        for (key, value) in &self.init_override {
            line[key] = value.clone();
        }
        self.print(&line)?;
        self.turn_open = true;
        self.turn_started = Some(Instant::now());
        self.turn_lines = 0;
        self.last_text.clear();
        self.denials.clear();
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

    /// One `Bash` call: the `tool_use` line, `PreToolUse`, the command, `PostToolUse` (or
    /// `PostToolUseFailure`) and the `tool_result` line. A refusal or a blocking hook failure
    /// ends the call before the command runs.
    fn bash(&mut self, bash: &BashStep) -> io::Result<()> {
        self.open_turn()?;
        let tool_use_id = self.ids.tool_use();
        let mut input = serde_json::json!({ "command": bash.command });
        if !bash.description.is_empty() {
            input["description"] = Value::String(bash.description.clone());
        }
        let line = stream::assistant_tool_use(
            &mut self.ids,
            &self.session_id,
            &self.model,
            &tool_use_id,
            "Bash",
            &input,
        );
        self.print(&line)?;

        let hooks = applicable(self.hooks.as_ref(), "Bash", bash.skip_hooks);
        if let Some(hooks) = hooks
            && let Some(reason) = refusal(hooks.pre_tool_use("Bash", &input, &tool_use_id))
        {
            self.denials.push(serde_json::json!({
                "tool_name": "Bash",
                "tool_use_id": tool_use_id,
                "tool_input": input,
            }));
            let line = stream::bash_refused(&mut self.ids, &self.session_id, &tool_use_id, &reason);
            return self.print(&line);
        }

        let started = Instant::now();
        let ran = run_shell(&bash.command)?;
        let error = ran.failure_text();
        let outcome = match &error {
            None => BashOutcome::Succeeded {
                stdout: &ran.stdout,
                stderr: &ran.stderr,
            },
            Some(error) => BashOutcome::Failed { error },
        };
        if let Some(hooks) = hooks {
            let reported = rewritten(&input, bash.rewrite.as_deref());
            hooks.post_tool_use("Bash", &reported, &tool_use_id, &outcome, started.elapsed());
        }
        let decider = if hooks.is_some() {
            Decider::Hook
        } else {
            Decider::Config
        };
        let line = stream::bash_result(
            &mut self.ids,
            &self.session_id,
            &tool_use_id,
            &outcome,
            decider,
        );
        self.print(&line)
    }

    /// One `Monitor` call. The watch is a background task: the call's result says it started,
    /// then (the command having run to completion) the task is updated, notified and gone, as
    /// in `mine_monitor.jsonl`. Hooks work as for `Bash`; a refusal prints the denial and starts
    /// nothing.
    fn monitor(&mut self, monitor: &MonitorStep) -> io::Result<()> {
        if monitor.command.is_some() == monitor.url.is_some() {
            return Err(io::Error::other(
                "a `monitor` step needs exactly one of `command` and `url`",
            ));
        }
        self.open_turn()?;
        let tool_use_id = self.ids.tool_use();
        let mut input = serde_json::json!({ "timeout_ms": MONITOR_TIMEOUT_MS });
        if let Some(command) = &monitor.command {
            input["command"] = Value::String(command.clone());
        }
        if let Some(url) = &monitor.url {
            input["url"] = Value::String(url.clone());
        }
        if !monitor.description.is_empty() {
            input["description"] = Value::String(monitor.description.clone());
        }
        let line = stream::assistant_tool_use(
            &mut self.ids,
            &self.session_id,
            &self.model,
            &tool_use_id,
            "Monitor",
            &input,
        );
        self.print(&line)?;

        let hooked = applicable(self.hooks.as_ref(), "Monitor", monitor.skip_hooks).is_some();
        if hooked
            && let Some(hooks) = self.hooks.as_ref()
            && let Some(reason) = refusal(hooks.pre_tool_use("Monitor", &input, &tool_use_id))
        {
            self.denials.push(serde_json::json!({
                "tool_name": "Monitor",
                "tool_use_id": tool_use_id,
                "tool_input": input,
            }));
            let line = stream::tool_refused(
                &mut self.ids,
                &self.session_id,
                "Monitor",
                &tool_use_id,
                &reason,
            );
            return self.print(&line);
        }

        let started = Instant::now();
        let ran = match &monitor.command {
            Some(command) => Some(run_shell(command)?),
            None => None,
        };
        let task_id = format!("task{}", self.ids.next_task());
        let task = stream::background_task(&task_id, "local_bash", &monitor.description);
        let lines = [
            stream::background_tasks_changed(
                &mut self.ids,
                &self.session_id,
                std::slice::from_ref(&task),
            ),
            stream::monitor_task_started(
                &mut self.ids,
                &self.session_id,
                &task_id,
                &tool_use_id,
                &monitor.description,
            ),
            stream::monitor_started(
                &mut self.ids,
                &self.session_id,
                &tool_use_id,
                &task_id,
                MONITOR_TIMEOUT_MS,
            ),
        ];
        for line in &lines {
            self.print(line)?;
        }
        if hooked && let Some(hooks) = self.hooks.as_ref() {
            let reported = rewritten(&input, monitor.rewrite.as_deref());
            let stdout = ran.as_ref().map_or("", |ran| ran.stdout.as_str());
            let outcome = BashOutcome::Succeeded { stdout, stderr: "" };
            hooks.post_tool_use(
                "Monitor",
                &reported,
                &tool_use_id,
                &outcome,
                started.elapsed(),
            );
        }
        let summary = format!("Monitor \"{}\" stream ended", monitor.description);
        let lines = [
            stream::task_updated_completed(&mut self.ids, &self.session_id, &task_id),
            stream::task_notification(
                &mut self.ids,
                &self.session_id,
                &task_id,
                &tool_use_id,
                &summary,
            ),
            stream::background_tasks_changed(&mut self.ids, &self.session_id, &[]),
        ];
        for line in &lines {
            self.print(line)?;
        }
        Ok(())
    }

    /// One `Agent` call: `PreToolUse` with the subagent's type, then (when allowed) a subagent
    /// that starts and ends at once. A refusal ends the call before anything starts; it is
    /// listed in `permission_denials` under the name `Task`, like the recording.
    fn agent(&mut self, agent: &AgentStep) -> io::Result<()> {
        self.open_turn()?;
        let tool_use_id = self.ids.tool_use();
        let mut input = serde_json::json!({
            "description": agent.description,
            "prompt": agent.prompt,
            "subagent_type": agent.subagent_type,
        });
        if let Some(isolation) = &agent.isolation {
            input["isolation"] = Value::String(isolation.clone());
        }
        let line = stream::assistant_tool_use(
            &mut self.ids,
            &self.session_id,
            &self.model,
            &tool_use_id,
            "Agent",
            &input,
        );
        self.print(&line)?;

        let hooked = applicable(self.hooks.as_ref(), "Agent", agent.skip_hooks).is_some();
        if hooked
            && let Some(hooks) = self.hooks.as_ref()
            && let Some(reason) = refusal(hooks.pre_tool_use("Agent", &input, &tool_use_id))
        {
            self.denials.push(serde_json::json!({
                "tool_name": "Task",
                "tool_use_id": tool_use_id,
                "tool_input": input,
            }));
            let line = stream::tool_refused(
                &mut self.ids,
                &self.session_id,
                "Agent",
                &tool_use_id,
                &reason,
            );
            return self.print(&line);
        }

        let started = Instant::now();
        let task_id = format!("task{}", self.ids.next_task());
        let report = "The subagent finished.";
        let lines = [
            stream::subagent_task_started(
                &mut self.ids,
                &self.session_id,
                &task_id,
                &tool_use_id,
                &input,
            ),
            stream::task_updated_completed(&mut self.ids, &self.session_id, &task_id),
            stream::subagent_result(
                &mut self.ids,
                &self.session_id,
                &tool_use_id,
                &input,
                &task_id,
                report,
            ),
        ];
        for line in &lines {
            self.print(line)?;
        }
        if hooked && let Some(hooks) = self.hooks.as_ref() {
            let outcome = BashOutcome::Succeeded {
                stdout: report,
                stderr: "",
            };
            hooks.post_tool_use("Agent", &input, &tool_use_id, &outcome, started.elapsed());
        }
        Ok(())
    }

    /// The `result` line(s) that end the turn: `results` of them, cumulative.
    fn end_turn(&mut self, end: &EndTurnStep) -> io::Result<()> {
        self.open_turn()?;
        for _ in 0..end.results.max(1) {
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
                    denials: &self.denials,
                },
            );
            self.print(&line)?;
        }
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

/// How long a `Monitor` watch may run, as the recorded call asks for.
const MONITOR_TIMEOUT_MS: u64 = 60_000;

/// The hooks that apply to a call of `tool`, none when the step skips them.
fn applicable<'a>(hooks: Option<&'a Hooks>, tool: &str, skip: bool) -> Option<&'a Hooks> {
    hooks.filter(|hooks| !skip && hooks.applies_to(tool))
}

/// The reason of a refusal (a deny, or a hook failure that blocks), `None` to go on.
fn refusal(decision: PreDecision) -> Option<String> {
    match decision {
        PreDecision::Proceed => None,
        PreDecision::Denied(reason) | PreDecision::Blocked(reason) => Some(reason),
    }
}

/// `input` with its `command` replaced when a rewrite is set.
fn rewritten(input: &Value, rewrite: Option<&str>) -> Value {
    let mut input = input.clone();
    if let Some(command) = rewrite {
        input["command"] = Value::String(command.to_owned());
    }
    input
}

/// What a shell command left behind.
struct Ran {
    code: i32,
    /// Trailing whitespace removed, like the CLI's tool output.
    stdout: String,
    stderr: String,
}

impl Ran {
    /// The text of a failed call (`Exit code N`, then the output), `None` on exit code 0.
    fn failure_text(&self) -> Option<String> {
        if self.code == 0 {
            return None;
        }
        let mut text = format!("Exit code {}", self.code);
        for part in [&self.stdout, &self.stderr] {
            if !part.is_empty() {
                text.push('\n');
                text.push_str(part);
            }
        }
        Some(text)
    }
}

fn run_shell(command: &str) -> io::Result<Ran> {
    let output = Command::new("sh")
        .arg("-c")
        .arg(command)
        .stdin(Stdio::null())
        .output()?;
    Ok(Ran {
        code: output.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&output.stdout)
            .trim_end()
            .to_owned(),
        stderr: String::from_utf8_lossy(&output.stderr)
            .trim_end()
            .to_owned(),
    })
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
                {"bash":{"command":"true","skip_hooks":true}},
                "hang"]"#,
        )
        .unwrap();
        assert_eq!(steps.len(), 7);
        let Step::Bash(bash) = &steps[5] else {
            panic!("a bash step")
        };
        assert!(bash.skip_hooks);
        let Step::Call(call) = &steps[1] else {
            panic!("a call")
        };
        assert_eq!(call.expect, Expect::Error);
        assert_eq!(call.arguments, serde_json::json!({}));
    }

    #[test]
    fn the_mine_steps_parse_in_their_documented_shapes() {
        let steps: Vec<Step> = serde_json::from_str(
            r#"[{"monitor":{"command":"echo hi","description":"d","rewrite":"git push"}},
                {"monitor":{"url":"http://localhost/x"}},
                {"agent":{"subagent_type":"a","isolation":"worktree"}},
                {"end_turn":{"cost_usd":0.1,"results":3}},
                {"end_turn":{}}]"#,
        )
        .unwrap();
        let Step::Monitor(monitor) = &steps[0] else {
            panic!("a monitor step")
        };
        assert_eq!(monitor.rewrite.as_deref(), Some("git push"));
        assert!(monitor.url.is_none() && !monitor.skip_hooks);
        let Step::Monitor(url) = &steps[1] else {
            panic!("a monitor step")
        };
        assert!(url.command.is_none() && url.url.is_some());
        let Step::Agent(agent) = &steps[2] else {
            panic!("an agent step")
        };
        assert_eq!(agent.isolation.as_deref(), Some("worktree"));
        assert!(agent.description.is_empty() && agent.prompt.is_empty());
        let (Step::EndTurn(many), Step::EndTurn(one)) = (&steps[3], &steps[4]) else {
            panic!("end_turn steps")
        };
        assert_eq!((many.results, one.results), (3, 1));
    }

    #[test]
    fn a_rewrite_changes_only_the_command_of_the_input() {
        let input = serde_json::json!({ "command": "a", "description": "d" });
        assert_eq!(rewritten(&input, None), input);
        assert_eq!(
            rewritten(&input, Some("b")),
            serde_json::json!({ "command": "b", "description": "d" })
        );
    }

    #[test]
    fn steps_reject_unknown_fields() {
        assert!(serde_json::from_str::<Step>(r#"{"say":{"txt":"hi"}}"#).is_err());
        assert!(serde_json::from_str::<Step>(r#"{"wait":{"contain":"x"}}"#).is_err());
        assert!(serde_json::from_str::<Step>(r#"{"bash":{"command":"x","skip":true}}"#).is_err());
    }

    #[test]
    fn a_failed_command_reports_its_code_and_output() {
        let ran = run_shell("echo out; echo err >&2; exit 3").unwrap();
        assert_eq!(ran.failure_text().as_deref(), Some("Exit code 3\nout\nerr"));
        assert!(run_shell("true").unwrap().failure_text().is_none());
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
