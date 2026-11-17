//! `briareu-fake-agent`: a stand-in for an agent CLI in tests.
//!
//! Tests point an adapter at this binary (`ClaudeCodeAdapter::with_program`) instead of the
//! real CLI. It accepts and ignores the real CLI's arguments, reads its whole stdin (where the
//! adapter writes the brief) and treats it as a JSON [`Scenario`]: which recorded stream to
//! replay and which failures to simulate. Runs cost nothing and are deterministic.
//!
//! Where the scenario comes from:
//!
//! - The whole of stdin as JSON (phase 1, unchanged).
//! - Otherwise, or when the arguments contain `--input-format=stream-json`, the first fenced
//!   block marked `fake-agent-scenario` in the first message (the whole stdin as text, or the
//!   text of the first stream-json user message). A `> ` quote prefix on the fence lines is
//!   accepted. Tests put the block in a goal or a subtask brief.
//!
//! With `--input-format=stream-json` stdin is read line by line: each line is a user message
//! (`{"type":"user","message":{"role":"user","content":[{"type":"text","text":...}]}}`) and
//! stdin closing ends the process (exit 0) once the steps are done. Without it the whole stdin
//! is one message, so a worker's one-shot brief works with `steps` too.
//!
//! Order of a run: invocation echo, signal setup, stderr lines, file writes and commit,
//! background child, extra stdout lines, the huge line, the fixture lines, the `steps`, then
//! hang or exit.
//!
//! Resume: with `--resume=<id>` and a state file `<state_dir>/<id>.json` (written by an earlier
//! run that had `session_id` and `state_dir`), the stored scenario is loaded and only its
//! `resume_steps` run, under the session id `<id>`. A resumed message has no scenario block, so
//! the state directory also comes from the environment variable `FAKE_AGENT_STATE_DIR` when the
//! message does not name one. Totals continue from the earlier runs (`<id>.totals.json`).
//!
//! Hooks: with `--settings=<file>` (or `--settings <file>`) the `hooks` entries of `type:
//! "http"` for `Bash`, `Monitor` and `Agent` are played around `bash`, `monitor` and `agent`
//! steps (`disableAllHooks: true` turns them
//! off); see `hooks.rs`. The payload's `permission_mode` is `--permission-mode` (default
//! `acceptEdits`).
//!
//! Mine: with `--setting-sources` naming `user` (the arguments of a launch that loads the
//! user's configuration) the `init` line carries empty `agents`, `skills`, `plugins` and
//! `slash_commands` lists, like `mine_worker_init.jsonl`; `init_override` sets any of them.
//! The arguments themselves are echoed by `echo_invocation`.
//!
//! Stderr echoes (all one line, prefix then JSON): `fake-agent-hook {"event","status","body"}`
//! per hook response, `fake-agent-invocation`,
//! `fake-agent-input {"text": ...}` per stdin message (`echo_input`), `fake-agent-mcp
//! {"method","status","body"}` per MCP response and `fake-agent-progress {"token","progress"}`
//! per progress notification.
//!
//! Exit codes: the scenario's `exit_code` (default 0) or the code of an `exit` step; 2 when
//! stdin is not a scenario; 3 when the scenario itself fails (missing fixture, git error,
//! closed stdout, MCP config unreadable, a `call` that did not come back as `expect` said).

mod hooks;
mod mcp;
mod replay;
mod steps;
mod stream;

use std::collections::VecDeque;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::mpsc;
use std::time::Duration;
use std::{fs, thread};

use serde::Deserialize;
use serde_json::Value;

use crate::hooks::Hooks;
use crate::mcp::McpClient;
use crate::steps::{Flow, Inbox, Session, StateFile, Step};
use crate::stream::Totals;

/// The stream-json input flag of the real CLI, which turns on line-by-line message reading.
const STREAM_INPUT_ARG: &str = "--input-format=stream-json";

/// Where a resumed run looks for state when its message does not name a `state_dir`.
const STATE_DIR_ENV: &str = "FAKE_AGENT_STATE_DIR";

/// Info string of the fenced block that carries a scenario inside a message.
const SCENARIO_FENCE: &str = "```fake-agent-scenario";

/// Internal argument that turns the process into the background child of
/// `spawn_background_child`: it only sleeps, holding the inherited stdout and stderr open.
const BACKGROUND_CHILD_ARG: &str = "--fake-agent-background-child";

/// What the fake agent does. Every field is optional; unknown fields are rejected so a typo
/// in a test fails loudly instead of being ignored.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Scenario {
    /// A recorded stream (`.jsonl`) replayed line by line on stdout, byte for byte.
    fixture: Option<PathBuf>,
    /// Pause between fixture lines, in milliseconds.
    delay_ms: u64,
    /// Raw stdout lines written before the fixture. `<bytes:ff fe>` writes those exact bytes.
    stdout_before: Vec<String>,
    /// When non-zero, one stdout line of exactly this many bytes, written before the fixture.
    /// It is a JSON object of an unknown type when long enough, so parsers ignore it.
    huge_line_bytes: usize,
    /// Lines written to stderr.
    stderr: Vec<String>,
    /// Files written in the working directory, with no trace on stdout (like a shell write).
    write_files: Vec<FileToWrite>,
    /// Commit everything in the working directory after writing the files.
    commit: bool,
    /// After the fixture, sleep until killed instead of exiting.
    hang: bool,
    /// Ignore SIGTERM, so only a forced kill stops the process (Unix only).
    ignore_term: bool,
    /// Leave a child process that keeps stdout and stderr open after this process exits. Its
    /// pid is printed on stderr as `fake-agent-background-child <pid>`.
    spawn_background_child: bool,
    /// Print `fake-agent-invocation {"args":[...],"stdin_bytes":N}` on stderr first.
    echo_invocation: bool,
    /// Exit code once the scenario is done.
    exit_code: u8,
    /// Print `fake-agent-input {"text": ...}` on stderr for each stdin message (the first
    /// one included), as it is read.
    echo_input: bool,
    /// A scripted session, run after the fixture lines. Each step is one of (`{...}` is the
    /// step's body):
    /// - `{"wait": {"contains": "text", "count": 1}}`: read messages until `count` contain the
    ///   text (the first message counts as already read), then start a turn (an `init` line).
    ///   Stdin closing first ends the process with exit 0 and the remaining steps are skipped.
    /// - `{"call": {"tool": "name", "arguments": {...}, "expect": "ok"}}`: print the
    ///   `tool_use` line (`mcp__<server>__<tool>`), call the MCP server, print the
    ///   `tool_result` line. `expect` is `ok` (default), `error` (a JSON-RPC error, an HTTP
    ///   error or `isError`) or `any`; a mismatch exits with 3 after printing the lines.
    /// - `{"say": {"text": "..."}}`: an assistant text line.
    /// - `{"end_turn": {"cost_usd": 0.01, "is_error": false, "results": 1}}`: the `result` line,
    ///   with a `total_cost_usd` and `modelUsage` that add up over turns. `results` prints that
    ///   many `result` lines (a run with a background task has several), each adding
    ///   `cost_usd`, so their totals are cumulative.
    /// - `{"bash": {"command": "git push", "description": "...", "skip_hooks": false}}`: a
    ///   `Bash` tool call. Prints the `tool_use` line, calls the `PreToolUse` HTTP hook of
    ///   `--settings=<file>` (a `deny` prints the hook-denial `tool_result` of the recording
    ///   and the command does not run; a hook failure with `onFailure: "block"` blocks the same
    ///   way), runs the command with `sh -c`, calls `PostToolUse` (exit code 0) or
    ///   `PostToolUseFailure` and prints the `tool_result`. `skip_hooks` runs the command
    ///   without calling any hook. A refused call is listed in the turn's `permission_denials`.
    ///   `"rewrite": "<command>"` makes `PostToolUse` report that command in `tool_input` where
    ///   `PreToolUse` saw `command` (a user hook's `updatedInput`); the command that runs stays
    ///   `command`.
    /// - `{"monitor": {"command": "echo hi", "description": "...", "skip_hooks": false,
    ///   "rewrite": null}}`: a `Monitor` call (`"url"` instead of `"command"` watches nothing).
    ///   The same hooks as `bash` (a settings matcher of `Bash|Monitor` selects it), then the
    ///   background task lines of `mine_monitor.jsonl`.
    /// - `{"agent": {"subagent_type": "name", "description": "...", "prompt": "...",
    ///   "isolation": "worktree", "skip_hooks": false}}`: an `Agent` call through the
    ///   `PreToolUse` hooks that select `Agent`. A `deny` prints the hook-denial `tool_result`
    ///   (`PreToolUse:Agent hook error: ...`, `permission_denials` names it `Task`) and nothing
    ///   starts; otherwise a foreground subagent starts and ends at once.
    /// - `{"exit": {"code": 1}}`: exit with that code at once.
    /// - `"hang"`: sleep until killed.
    ///
    /// A turn opens by itself (an `init` line first) when a `call`, `say` or `end_turn` comes
    /// with none open. Without `--input-format=stream-json` stdin is one message.
    steps: Vec<Step>,
    /// The `session_id` of the `init` and `result` lines (default `fake-session`). A
    /// `--resume=<id>` run uses `<id>` instead.
    session_id: Option<String>,
    /// The model name in `init` and `modelUsage` (default `claude-fake-1`).
    model: Option<String>,
    /// With `session_id`, the directory where this scenario is stored as `<session_id>.json`
    /// and the totals as `<session_id>.totals.json`, for a later `--resume=<session_id>` run.
    state_dir: Option<PathBuf>,
    /// Steps run instead of `steps` when this scenario is loaded by a `--resume` run. Only
    /// `resume_steps`, the echo options and the exit options of the stored scenario apply; the
    /// fixture, files, stderr lines and the like do not run twice.
    resume_steps: Vec<Step>,
    /// Send this token as the bearer token to the MCP server instead of the one in
    /// `--mcp-config` (authentication tests).
    mcp_token_override: Option<String>,
    /// Add this `Origin` header to every MCP request.
    mcp_origin: Option<String>,
    /// Keys set on every `init` line, replacing the fake's own: `{"mcp_servers": [...]}` lists
    /// servers (a name clash test), `tools`, `agents`, `skills`, `plugins` and
    /// `slash_commands` fill what a launch that loads the user's configuration reports.
    init_override: serde_json::Map<String, Value>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileToWrite {
    path: PathBuf,
    content: String,
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some(BACKGROUND_CHILD_ARG) {
        sleep_forever();
    }

    let stream_input = args.iter().any(|arg| arg == STREAM_INPUT_ARG);
    let mut stdin = BufReader::new(io::stdin());
    let (first_message, stdin_bytes) = match read_first_message(&mut stdin, stream_input) {
        Ok(first) => first,
        Err(error) => {
            eprintln!("briareu-fake-agent: cannot read stdin: {error}");
            return ExitCode::from(2);
        }
    };
    let resume_id = flag_value(&args, "--resume");
    let loaded = match load_scenario(&first_message, stream_input, resume_id.as_deref()) {
        Ok(loaded) => loaded,
        Err(error) => {
            eprintln!("briareu-fake-agent: the brief is not a scenario: {error}");
            return ExitCode::from(2);
        }
    };
    let scenario = &loaded.scenario;

    if scenario.echo_input {
        echo_input(&first_message);
    }
    let (sender, receiver) = mpsc::channel();
    if stream_input {
        // Detached on purpose: it ends when stdin closes, and the process exits without it
        // when a step ends the run first.
        let echo = scenario.echo_input;
        thread::spawn(move || read_messages(stdin, &sender, echo));
    } else {
        // One-shot input: nothing more will arrive, so the inbox ends after its first message.
        drop(sender);
    }
    let inbox = Inbox::new(VecDeque::from([loaded.rest.clone()]), receiver);

    match run(&loaded, &args, stdin_bytes, inbox, resume_id) {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            eprintln!("briareu-fake-agent: {error}");
            ExitCode::from(3)
        }
    }
}

/// The scenario to run and where it came from.
struct Loaded {
    scenario: Scenario,
    /// The scenario's JSON as received, stored for a later `--resume`.
    raw: String,
    /// The state directory a `--resume` run found its scenario in.
    resumed_from: Option<PathBuf>,
    /// The first message without the scenario it carried, for `wait` steps.
    rest: String,
}

/// The first message and its size in bytes. In stream-json mode the first line of stdin and
/// its text; otherwise the whole of stdin.
fn read_first_message(
    stdin: &mut BufReader<io::Stdin>,
    stream_input: bool,
) -> io::Result<(String, usize)> {
    let mut bytes = Vec::new();
    if stream_input {
        stdin.read_until(b'\n', &mut bytes)?;
        if bytes.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "stdin closed before the first message",
            ));
        }
        let text = String::from_utf8_lossy(&bytes);
        Ok((message_text(&text), bytes.len()))
    } else {
        stdin.read_to_end(&mut bytes)?;
        Ok((String::from_utf8_lossy(&bytes).into_owned(), bytes.len()))
    }
}

/// Forwards the remaining stdin lines as messages until stdin closes or nobody listens.
fn read_messages(mut stdin: BufReader<io::Stdin>, sender: &mpsc::Sender<String>, echo: bool) {
    let mut bytes = Vec::new();
    loop {
        bytes.clear();
        match stdin.read_until(b'\n', &mut bytes) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        let line = String::from_utf8_lossy(&bytes);
        if line.trim().is_empty() {
            continue;
        }
        let text = message_text(&line);
        if echo {
            echo_input(&text);
        }
        if sender.send(text).is_err() {
            return;
        }
    }
}

fn echo_input(text: &str) {
    let _ = writeln!(
        io::stderr().lock(),
        "fake-agent-input {}",
        serde_json::json!({ "text": text })
    );
}

/// The text of a stream-json user message; a line that is not one is its own text.
fn message_text(line: &str) -> String {
    let line = line.trim_end_matches(['\r', '\n']);
    let Ok(value) = serde_json::from_str::<Value>(line) else {
        return line.to_owned();
    };
    match value.pointer("/message/content") {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(blocks)) => blocks
            .iter()
            .filter(|block| block.get("type").and_then(Value::as_str) == Some("text"))
            .filter_map(|block| block.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => line.to_owned(),
    }
}

/// The body of the first fenced `fake-agent-scenario` block in `text`, and the text without
/// the block and its fences. A `> ` quote prefix on the fence lines (how Briareu quotes user
/// text) is looked through.
fn scenario_block(text: &str) -> Option<(String, String)> {
    let unquoted = |line: &str| -> String {
        let line = line.trim();
        let line = line.strip_prefix('>').unwrap_or(line);
        line.trim().to_owned()
    };
    let all: Vec<&str> = text.lines().collect();
    let open = all
        .iter()
        .position(|line| unquoted(line) == SCENARIO_FENCE)?;
    let close = open
        + 1
        + all[open + 1..]
            .iter()
            .position(|line| unquoted(line) == "```")?;
    let body: Vec<String> = all[open + 1..close]
        .iter()
        .map(|line| {
            let line = line.trim_start();
            let line = line.strip_prefix('>').unwrap_or(line);
            line.strip_prefix(' ').unwrap_or(line).to_owned()
        })
        .collect();
    let rest: Vec<&str> = all[..open]
        .iter()
        .chain(&all[close + 1..])
        .copied()
        .collect();
    Some((body.join("\n"), rest.join("\n")))
}

fn parse_scenario(text: &str) -> Result<Scenario, String> {
    serde_json::from_str(text).map_err(|error| error.to_string())
}

/// A scenario found in a message, the JSON it was parsed from, and the rest of the message.
struct Carried {
    scenario: Scenario,
    raw: String,
    /// The message without the scenario: what a `wait` step matches against, so that the
    /// scenario's own `contains` strings never satisfy it.
    rest: String,
}

/// The scenario the message itself carries: the whole text as JSON (not in stream-json mode),
/// or its fenced block.
fn own_scenario(text: &str, stream_input: bool) -> Result<Option<Carried>, String> {
    if !stream_input && serde_json::from_str::<Value>(text).is_ok() {
        return Ok(Some(Carried {
            scenario: parse_scenario(text)?,
            raw: text.to_owned(),
            rest: String::new(),
        }));
    }
    match scenario_block(text) {
        Some((block, rest)) => Ok(Some(Carried {
            scenario: parse_scenario(&block)?,
            raw: block,
            rest,
        })),
        None => Ok(None),
    }
}

fn load_scenario(
    text: &str,
    stream_input: bool,
    resume_id: Option<&str>,
) -> Result<Loaded, String> {
    let own = own_scenario(text, stream_input)?;

    if let Some(id) = resume_id {
        if id.is_empty() || id.contains(['/', '\\']) || id.starts_with('.') {
            return Err(format!("`{id}` cannot be a session id"));
        }
        let dir = own
            .as_ref()
            .and_then(|carried| carried.scenario.state_dir.clone())
            .or_else(|| std::env::var_os(STATE_DIR_ENV).map(PathBuf::from));
        if let Some(dir) = dir {
            let path = dir.join(format!("{id}.json"));
            if let Ok(raw) = fs::read_to_string(&path) {
                let stored = parse_scenario(&raw)
                    .map_err(|error| format!("{} is not a scenario: {error}", path.display()))?;
                return Ok(Loaded {
                    scenario: for_resume(stored),
                    raw,
                    resumed_from: Some(dir),
                    rest: own.map_or_else(|| text.to_owned(), |carried| carried.rest),
                });
            }
        }
    }

    match own {
        Some(carried) => Ok(Loaded {
            scenario: carried.scenario,
            raw: carried.raw,
            resumed_from: None,
            rest: carried.rest,
        }),
        None if resume_id.is_some() => Err(
            "no stored session for --resume (set `state_dir` in the message or FAKE_AGENT_STATE_DIR)"
                .to_owned(),
        ),
        None => Err("no scenario JSON and no ```fake-agent-scenario block".to_owned()),
    }
}

/// A stored scenario as a resumed run sees it: its `resume_steps` and nothing that already
/// happened in the first run.
fn for_resume(stored: Scenario) -> Scenario {
    Scenario {
        steps: stored.resume_steps,
        resume_steps: Vec::new(),
        echo_invocation: stored.echo_invocation,
        echo_input: stored.echo_input,
        ignore_term: stored.ignore_term,
        exit_code: stored.exit_code,
        session_id: stored.session_id,
        model: stored.model,
        state_dir: stored.state_dir,
        mcp_token_override: stored.mcp_token_override,
        mcp_origin: stored.mcp_origin,
        init_override: stored.init_override,
        ..Scenario::default()
    }
}

/// The value of `--name=value` or `--name value`.
fn flag_value(args: &[String], name: &str) -> Option<String> {
    let prefix = format!("{name}=");
    args.iter().enumerate().find_map(|(index, arg)| {
        if let Some(value) = arg.strip_prefix(&prefix) {
            Some(value.to_owned())
        } else if arg == name {
            args.get(index + 1).cloned()
        } else {
            None
        }
    })
}

/// Runs the scenario and returns the exit code.
fn run(
    loaded: &Loaded,
    args: &[String],
    stdin_bytes: usize,
    inbox: Inbox,
    resume_id: Option<String>,
) -> io::Result<u8> {
    let scenario = &loaded.scenario;
    let mut stderr = io::stderr().lock();
    if scenario.echo_invocation {
        let invocation = serde_json::json!({ "args": args, "stdin_bytes": stdin_bytes });
        writeln!(stderr, "fake-agent-invocation {invocation}")?;
    }
    if scenario.ignore_term {
        ignore_sigterm()?;
    }
    for line in &scenario.stderr {
        writeln!(stderr, "{line}")?;
    }
    for file in &scenario.write_files {
        if let Some(parent) = file.path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        fs::write(&file.path, &file.content)?;
    }
    if scenario.commit {
        git(&["add", "-A"])?;
        git(&[
            "-c",
            "user.name=briareu-fake-agent",
            "-c",
            "user.email=fake-agent@localhost",
            "commit",
            "--quiet",
            "--no-verify",
            "-m",
            "fake agent commit",
        ])?;
    }
    if scenario.spawn_background_child {
        // stdout and stderr are inherited, so the child keeps both pipes open.
        let child = Command::new(std::env::current_exe()?)
            .arg(BACKGROUND_CHILD_ARG)
            .stdin(Stdio::null())
            .spawn()?;
        writeln!(stderr, "fake-agent-background-child {}", child.id())?;
    }
    stderr.flush()?;
    drop(stderr);

    let mut stdout = io::stdout().lock();
    for line in &scenario.stdout_before {
        write_line(&mut stdout, &raw_line(line)?)?;
    }
    if scenario.huge_line_bytes > 0 {
        write_line(&mut stdout, &huge_line(scenario.huge_line_bytes))?;
    }
    if let Some(fixture) = &scenario.fixture {
        let content = fs::read(fixture).map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("cannot read fixture {}: {error}", fixture.display()),
            )
        })?;
        let mut replay = replay_hooks(args)?;
        let lines = content
            .split(|byte| *byte == b'\n')
            .filter(|line| !line.is_empty());
        for (index, line) in lines.enumerate() {
            if index > 0 && scenario.delay_ms > 0 {
                thread::sleep(Duration::from_millis(scenario.delay_ms));
            }
            match replay.as_mut() {
                Some(replay) => {
                    for out in replay.line(line) {
                        write_line(&mut stdout, &out)?;
                    }
                }
                None => write_line(&mut stdout, line)?,
            }
        }
    }
    drop(stdout);

    let mut exit_code = scenario.exit_code;
    if !scenario.steps.is_empty() {
        let mut session = build_session(loaded, args, inbox, resume_id)?;
        match session.run(&scenario.steps)? {
            Flow::Done => {
                if !scenario.hang {
                    // Stream-json: stay alive until stdin closes, like the CLI.
                    session.inbox.drain();
                }
            }
            Flow::InputEnded => {}
            Flow::Exit(code) => exit_code = code,
        }
    }

    if scenario.hang {
        sleep_forever();
    }
    Ok(exit_code)
}

/// The hooks of `--settings=<file>` to play around the `Bash` calls of a replayed fixture, when
/// the file has any (see [`replay`]).
fn replay_hooks(args: &[String]) -> io::Result<Option<replay::Replay>> {
    let Some(path) = flag_value(args, "--settings") else {
        return Ok(None);
    };
    let permission_mode =
        flag_value(args, "--permission-mode").unwrap_or_else(|| "acceptEdits".to_owned());
    let cwd = std::env::current_dir()?.display().to_string();
    let hooks =
        Hooks::from_settings_file(Path::new(&path), "fixture-session", &cwd, &permission_mode)
            .map_err(io::Error::other)?;
    Ok(replay::Replay::new(hooks, "fixture-session"))
}

/// Wires the session: ids, the MCP client and the stored state.
fn build_session(
    loaded: &Loaded,
    args: &[String],
    inbox: Inbox,
    resume_id: Option<String>,
) -> io::Result<Session> {
    let scenario = &loaded.scenario;
    let session_id = resume_id
        .filter(|_| loaded.resumed_from.is_some())
        .or_else(|| scenario.session_id.clone())
        .unwrap_or_else(|| "fake-session".to_owned());
    let model = scenario
        .model
        .clone()
        .unwrap_or_else(|| "claude-fake-1".to_owned());
    let cwd = std::env::current_dir()?.display().to_string();

    let mcp = match flag_value(args, "--mcp-config") {
        Some(path) => Some(
            McpClient::from_config_file(
                Path::new(&path),
                scenario.mcp_token_override.as_deref(),
                scenario.mcp_origin.as_deref(),
            )
            .map_err(io::Error::other)?,
        ),
        None => None,
    };

    let state_dir = loaded
        .resumed_from
        .clone()
        .or_else(|| scenario.state_dir.clone());
    let (totals, totals_file) = match state_dir {
        Some(dir) if loaded.resumed_from.is_some() || scenario.session_id.is_some() => {
            fs::create_dir_all(&dir)?;
            if loaded.resumed_from.is_none() {
                fs::write(dir.join(format!("{session_id}.json")), &loaded.raw)?;
            }
            let totals_path = dir.join(format!("{session_id}.totals.json"));
            let totals = fs::read_to_string(&totals_path)
                .ok()
                .and_then(|text| serde_json::from_str::<Totals>(&text).ok())
                .filter(|_| loaded.resumed_from.is_some())
                .unwrap_or_default();
            (totals, Some(StateFile { path: totals_path }))
        }
        _ => (Totals::default(), None),
    };

    let hooks = match flag_value(args, "--settings") {
        Some(path) => {
            let permission_mode =
                flag_value(args, "--permission-mode").unwrap_or_else(|| "acceptEdits".to_owned());
            Some(
                Hooks::from_settings_file(Path::new(&path), &session_id, &cwd, &permission_mode)
                    .map_err(io::Error::other)?,
            )
        }
        None => None,
    };

    let mut session = Session::new(session_id, model, cwd, inbox, mcp, totals, totals_file);
    session.hooks = hooks;
    session.mine = loads_user_configuration(args);
    session.init_override.clone_from(&scenario.init_override);
    Ok(session)
}

/// Whether the arguments are those of a launch that loads the user's configuration: its
/// `--setting-sources` names `user` (an Isolated launch passes `project` only).
fn loads_user_configuration(args: &[String]) -> bool {
    flag_value(args, "--setting-sources")
        .is_some_and(|sources| sources.split(',').any(|source| source == "user"))
}

fn write_line(out: &mut impl Write, line: &[u8]) -> io::Result<()> {
    out.write_all(line)?;
    out.write_all(b"\n")?;
    out.flush()
}

/// `<bytes:ff fe>` gives those bytes; anything else is written as is.
fn raw_line(line: &str) -> io::Result<Vec<u8>> {
    let Some(hex) = line
        .strip_prefix("<bytes:")
        .and_then(|rest| rest.strip_suffix('>'))
    else {
        return Ok(line.as_bytes().to_vec());
    };
    hex.split_whitespace()
        .map(|pair| {
            u8::from_str_radix(pair, 16).map_err(|_| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("`{pair}` in `{line}` is not a hex byte"),
                )
            })
        })
        .collect()
}

/// A line of exactly `len` bytes: a JSON object of an unknown type when there is room for
/// one, otherwise plain `x` characters.
fn huge_line(len: usize) -> Vec<u8> {
    const PREFIX: &[u8] = br#"{"type":"fake_padding","padding":""#;
    const SUFFIX: &[u8] = br#""}"#;
    let overhead = PREFIX.len() + SUFFIX.len();
    if len < overhead {
        return vec![b'x'; len];
    }
    let mut line = Vec::with_capacity(len);
    line.extend_from_slice(PREFIX);
    line.resize(len - SUFFIX.len(), b'x');
    line.extend_from_slice(SUFFIX);
    line
}

fn git(args: &[&str]) -> io::Result<()> {
    let status = Command::new("git").args(args).status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("git {args:?} failed: {status}")))
    }
}

#[cfg(unix)]
fn ignore_sigterm() -> io::Result<()> {
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    // Registering any handler replaces the default action, which is to terminate.
    signal_hook::flag::register(
        signal_hook::consts::SIGTERM,
        Arc::new(AtomicBool::new(false)),
    )?;
    Ok(())
}

#[cfg(not(unix))]
fn ignore_sigterm() -> io::Result<()> {
    Ok(())
}

fn sleep_forever() -> ! {
    loop {
        thread::sleep(Duration::from_secs(3600));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_line_decodes_byte_lists_and_keeps_text() {
        assert_eq!(raw_line("not json").unwrap(), b"not json");
        assert_eq!(raw_line("<bytes:ff fe 0a>").unwrap(), [0xff, 0xfe, 0x0a]);
        assert!(raw_line("<bytes:zz>").is_err());
    }

    #[test]
    fn huge_line_has_the_exact_length_and_is_json_when_it_fits() {
        for len in [1, 10, 36, 37, 1000, 10 * 1024 * 1024] {
            let line = huge_line(len);
            assert_eq!(line.len(), len);
            if len >= 36 {
                let value: serde_json::Value = serde_json::from_slice(&line).unwrap();
                assert_eq!(value["type"], "fake_padding");
            }
        }
    }

    #[test]
    fn scenario_block_is_found_in_plain_and_quoted_text() {
        let plain = "Goal.\n```fake-agent-scenario\n{\"hang\": true}\n```\nMore.";
        let (body, rest) = scenario_block(plain).unwrap();
        assert_eq!(body, "{\"hang\": true}");
        assert_eq!(rest, "Goal.\nMore.");

        let quoted = "> ```fake-agent-scenario\n> {\"hang\": true}\n> ```";
        assert_eq!(scenario_block(quoted).unwrap().0, "{\"hang\": true}");

        assert!(scenario_block("```json\n{}\n```").is_none());
        assert!(scenario_block("```fake-agent-scenario\n{} but never closed").is_none());
    }

    #[test]
    fn only_the_first_block_counts() {
        let text = "```fake-agent-scenario\n{\"exit_code\": 1}\n```\n```fake-agent-scenario\n{\"exit_code\": 2}\n```";
        let (body, _) = scenario_block(text).unwrap();
        assert_eq!(body, "{\"exit_code\": 1}");
    }

    #[test]
    fn message_text_reads_stream_json_and_falls_back_to_the_line() {
        let line = r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"a"},{"type":"text","text":"b"}]}}"#;
        assert_eq!(message_text(line), "a\nb");
        let string = r#"{"type":"user","message":{"role":"user","content":"plain"}}"#;
        assert_eq!(message_text(string), "plain");
        assert_eq!(message_text("not json\n"), "not json");
    }

    #[test]
    fn flag_value_reads_both_spellings() {
        let args: Vec<String> = ["--resume=abc", "--mcp-config", "f.json"]
            .iter()
            .map(|a| (*a).to_owned())
            .collect();
        assert_eq!(flag_value(&args, "--resume").as_deref(), Some("abc"));
        assert_eq!(flag_value(&args, "--mcp-config").as_deref(), Some("f.json"));
        assert_eq!(flag_value(&args, "--other"), None);
    }

    #[test]
    fn scenarios_reject_unknown_fields() {
        assert!(serde_json::from_str::<Scenario>(r#"{"exit_cod": 1}"#).is_err());
        let scenario: Scenario = serde_json::from_str("{}").unwrap();
        assert_eq!(scenario.exit_code, 0);
    }
}
