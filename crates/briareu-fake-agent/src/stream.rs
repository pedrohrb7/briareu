//! Line templates: the `stream-json` lines the fake agent prints for `steps`, in the shapes of
//! the real recordings (`crates/briareu-core/tests/fixtures/claude_code/leader_multi_turn.jsonl`
//! and `worker_ask_progress.jsonl`). Only keys that exist in the recordings are used, and a core
//! test (`tests/fake_agent_templates.rs`) checks that against the recordings.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Version printed in `init`, the one the recordings were made with.
const CLI_VERSION: &str = "2.1.319";

/// Per turn token counts: the totals are these times the number of turns, so they are
/// cumulative like the real CLI's `modelUsage`.
const TURN_INPUT: u64 = 10;
const TURN_OUTPUT: u64 = 20;
const TURN_CACHE_READ: u64 = 100;
const TURN_CACHE_WRITE: u64 = 5;

/// Deterministic ids: `uuid`, message and tool call ids come from one counter.
#[derive(Debug, Default)]
pub struct Ids {
    next: u64,
}

impl Ids {
    fn bump(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    pub fn uuid(&mut self) -> String {
        format!("00000000-0000-4000-8000-{:012x}", self.bump())
    }

    pub fn message(&mut self) -> String {
        format!("msg_fake{:08}", self.bump())
    }

    pub fn tool_use(&mut self) -> String {
        format!("toolu_fake{:08}", self.bump())
    }

    /// The id of a background task or subagent (`task_id`).
    pub fn next_task(&mut self) -> String {
        format!("{:08}", self.bump())
    }
}

/// Session totals, cumulative over turns (and over `--resume` when the state is stored).
#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize)]
#[serde(default)]
pub struct Totals {
    pub cost_usd: f64,
    pub turns: u64,
}

/// What `result` needs to know about the turn that just ended.
#[derive(Debug)]
pub struct TurnSummary<'a> {
    pub text: &'a str,
    pub is_error: bool,
    pub num_turns: u64,
    pub duration_ms: u64,
    /// The calls a hook refused this turn, as `permission_denials` lists them.
    pub denials: &'a [Value],
}

/// The `init` line. `mine` adds the lists a launch that loads the user's configuration reports
/// (`agents`, `skills`, `plugins`, `slash_commands`), empty: a scenario's `init_override` fills
/// them.
pub fn init(
    ids: &mut Ids,
    session_id: &str,
    cwd: &str,
    model: &str,
    tools: &[String],
    server: Option<(&str, bool)>,
    mine: bool,
) -> Value {
    let mcp_servers: Vec<Value> = server
        .map(|(name, connected)| {
            json!({
                "name": name,
                "status": if connected { "connected" } else { "failed" },
                "source": "dynamic",
            })
        })
        .into_iter()
        .collect();
    let mut line = json!({
        "type": "system",
        "subtype": "init",
        "cwd": cwd,
        "session_id": session_id,
        "tools": tools,
        "mcp_servers": mcp_servers,
        "model": model,
        "permissionMode": "acceptEdits",
        "apiKeySource": "none",
        "claude_code_version": CLI_VERSION,
        "output_style": "default",
        "uuid": ids.uuid(),
        "original_cwd": cwd,
    });
    if mine {
        for key in ["agents", "skills", "plugins", "slash_commands"] {
            line[key] = json!([]);
        }
    }
    line
}

fn assistant(ids: &mut Ids, session_id: &str, model: &str, block: Value) -> Value {
    json!({
        "type": "assistant",
        "message": {
            "model": model,
            "id": ids.message(),
            "type": "message",
            "role": "assistant",
            "content": [block],
            "container": null,
            "stop_reason": null,
            "stop_sequence": null,
            "usage": {
                "input_tokens": 2,
                "cache_creation_input_tokens": 0,
                "cache_read_input_tokens": 0,
                "output_tokens": 5,
                "service_tier": "standard",
            },
        },
        "parent_tool_use_id": null,
        "session_id": session_id,
        "uuid": ids.uuid(),
    })
}

pub fn assistant_text(ids: &mut Ids, session_id: &str, model: &str, text: &str) -> Value {
    assistant(
        ids,
        session_id,
        model,
        json!({ "type": "text", "text": text }),
    )
}

pub fn assistant_tool_use(
    ids: &mut Ids,
    session_id: &str,
    model: &str,
    tool_use_id: &str,
    name: &str,
    input: &Value,
) -> Value {
    assistant(
        ids,
        session_id,
        model,
        json!({
            "type": "tool_use",
            "id": tool_use_id,
            "name": name,
            "input": input,
            "caller": { "type": "direct" },
        }),
    )
}

/// The `user` line carrying a tool result; `content` is a list of content blocks.
pub fn tool_result(
    ids: &mut Ids,
    session_id: &str,
    tool_use_id: &str,
    content: &Value,
    is_error: bool,
) -> Value {
    let mut block = json!({
        "tool_use_id": tool_use_id,
        "type": "tool_result",
        "content": content,
    });
    if is_error {
        block["is_error"] = Value::Bool(true);
    }
    json!({
        "type": "user",
        "message": { "role": "user", "content": [block] },
        "parent_tool_use_id": null,
        "session_id": session_id,
        "uuid": ids.uuid(),
        "tool_use_result": content,
        "tool_result_meta": [{
            "id": tool_use_id,
            "permission_decision": {
                "decision": "accept",
                "source": "config",
                "reason_type": "rule",
            },
        }],
    })
}

/// Who decided a `Bash` call, as `tool_result_meta.permission_decision` records it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decider {
    /// A `PreToolUse` hook was called (`source: "hook"`).
    Hook,
    /// No hook was involved (`source: "config"`, like every other tool call of the fake).
    Config,
}

/// The `user` line of a `Bash` call that a `PreToolUse` hook refused (or that failed with
/// `onFailure: "block"`): no execution, `is_error`, and the content is a plain string
/// `PreToolUse:Bash hook error: <reason>`.
pub fn bash_refused(ids: &mut Ids, session_id: &str, tool_use_id: &str, reason: &str) -> Value {
    tool_refused(ids, session_id, "Bash", tool_use_id, reason)
}

/// The same for any tool: `PreToolUse:<tool> hook error: <reason>` (recorded for `Bash` in
/// `hook_denied.jsonl` and for `Agent` in `mine_agent_hook_deny.jsonl`).
pub fn tool_refused(
    ids: &mut Ids,
    session_id: &str,
    tool: &str,
    tool_use_id: &str,
    reason: &str,
) -> Value {
    let text = format!("PreToolUse:{tool} hook error: {reason}");
    json!({
        "type": "user",
        "message": { "role": "user", "content": [{
            "type": "tool_result",
            "content": text,
            "is_error": true,
            "tool_use_id": tool_use_id,
        }] },
        "parent_tool_use_id": null,
        "session_id": session_id,
        "uuid": ids.uuid(),
        "timestamp": timestamp(),
        "tool_use_result": format!("Error: {text}"),
        "tool_result_meta": [{
            "id": tool_use_id,
            "non_execution_kind": "permission-rule",
            "permission_decision": {
                "decision": "reject",
                "source": "hook",
                "reason_type": "hook",
            },
        }],
    })
}

/// The `user` line of a `Bash` call that ran. Success: the content is the output and
/// `tool_use_result` is `{stdout, stderr, interrupted, ...}`. Failure (`error` is the text
/// `Exit code N` and the output): `is_error`, and `tool_use_result` is `Error: <text>`.
pub fn bash_result(
    ids: &mut Ids,
    session_id: &str,
    tool_use_id: &str,
    outcome: &BashOutcome<'_>,
    decider: Decider,
) -> Value {
    let (content, is_error, detail) = match outcome {
        BashOutcome::Succeeded { stdout, stderr } => (
            join_output(stdout, stderr),
            false,
            json!({
                "stdout": stdout,
                "stderr": stderr,
                "interrupted": false,
                "isImage": false,
                "noOutputExpected": false,
            }),
        ),
        BashOutcome::Failed { error } => (
            (*error).to_owned(),
            true,
            Value::String(format!("Error: {error}")),
        ),
    };
    let block = json!({
        "tool_use_id": tool_use_id,
        "type": "tool_result",
        "content": content,
        "is_error": is_error,
    });
    let (source, reason_type) = match decider {
        Decider::Hook => ("hook", "hook"),
        Decider::Config => ("config", "rule"),
    };
    json!({
        "type": "user",
        "message": { "role": "user", "content": [block] },
        "parent_tool_use_id": null,
        "session_id": session_id,
        "uuid": ids.uuid(),
        "timestamp": timestamp(),
        "tool_use_result": detail,
        "tool_result_meta": [{
            "id": tool_use_id,
            "permission_decision": {
                "decision": "accept",
                "source": source,
                "reason_type": reason_type,
            },
        }],
    })
}

/// A `system` line of a background task or its list, in the shapes recorded in
/// `mine_monitor.jsonl` and `mine_worker_subagent_foreground.jsonl`.
fn system(ids: &mut Ids, session_id: &str, subtype: &str, mut fields: Value) -> Value {
    fields["type"] = json!("system");
    fields["subtype"] = json!(subtype);
    fields["uuid"] = json!(ids.uuid());
    fields["session_id"] = json!(session_id);
    fields
}

/// The task a `Monitor` call or a subagent starts, as `background_tasks_changed` lists it.
pub fn background_task(task_id: &str, task_type: &str, description: &str) -> Value {
    json!({
        "task_id": task_id,
        "run_id": format!("run-{task_id}"),
        "task_type": task_type,
        "description": description,
    })
}

pub fn background_tasks_changed(ids: &mut Ids, session_id: &str, tasks: &[Value]) -> Value {
    system(
        ids,
        session_id,
        "background_tasks_changed",
        json!({ "tasks": tasks }),
    )
}

/// `task_started` of a `Monitor`'s `local_bash` task.
pub fn monitor_task_started(
    ids: &mut Ids,
    session_id: &str,
    task_id: &str,
    tool_use_id: &str,
    description: &str,
) -> Value {
    system(
        ids,
        session_id,
        "task_started",
        json!({
            "task_id": task_id,
            "run_id": format!("run-{task_id}"),
            "tool_use_id": tool_use_id,
            "description": description,
            "is_backgrounded": true,
            "task_type": "local_bash",
        }),
    )
}

/// `task_started` of a subagent (`local_agent`), in the foreground.
pub fn subagent_task_started(
    ids: &mut Ids,
    session_id: &str,
    task_id: &str,
    tool_use_id: &str,
    input: &Value,
) -> Value {
    system(
        ids,
        session_id,
        "task_started",
        json!({
            "task_id": task_id,
            "run_id": format!("run-{task_id}"),
            "tool_use_id": tool_use_id,
            "description": input["description"],
            "subagent_type": input["subagent_type"],
            "is_backgrounded": false,
            "spawn_depth": 1,
            "task_type": "local_agent",
            "prompt": input["prompt"],
        }),
    )
}

pub fn task_updated_completed(ids: &mut Ids, session_id: &str, task_id: &str) -> Value {
    system(
        ids,
        session_id,
        "task_updated",
        json!({
            "task_id": task_id,
            "run_id": format!("run-{task_id}"),
            "patch": { "status": "completed", "end_time": 1_794_870_000_000_u64 },
        }),
    )
}

pub fn task_notification(
    ids: &mut Ids,
    session_id: &str,
    task_id: &str,
    tool_use_id: &str,
    summary: &str,
) -> Value {
    system(
        ids,
        session_id,
        "task_notification",
        json!({
            "task_id": task_id,
            "run_id": format!("run-{task_id}"),
            "tool_use_id": tool_use_id,
            "status": "completed",
            "output_file": format!("/tmp/fake-agent/tasks/{task_id}.output"),
            "summary": summary,
        }),
    )
}

/// The `user` line that answers a started `Monitor`: the watch runs in the background.
pub fn monitor_started(
    ids: &mut Ids,
    session_id: &str,
    tool_use_id: &str,
    task_id: &str,
    timeout_ms: u64,
) -> Value {
    let text = format!(
        "Monitor started (task {task_id}, expires in 1m unless the source ends first). You \
         will be notified on each event."
    );
    json!({
        "type": "user",
        "message": { "role": "user", "content": [{
            "tool_use_id": tool_use_id,
            "type": "tool_result",
            "content": text,
        }] },
        "parent_tool_use_id": null,
        "session_id": session_id,
        "uuid": ids.uuid(),
        "timestamp": timestamp(),
        "tool_use_result": { "taskId": task_id, "timeoutMs": timeout_ms, "persistent": false },
        "tool_result_meta": [{
            "id": tool_use_id,
            "permission_decision": {
                "decision": "accept",
                "source": "config",
                "reason_type": "mode",
            },
        }],
    })
}

/// The `user` line that ends a foreground subagent call: the subagent's report as the call's
/// result.
pub fn subagent_result(
    ids: &mut Ids,
    session_id: &str,
    tool_use_id: &str,
    input: &Value,
    task_id: &str,
    report: &str,
) -> Value {
    let content = json!([{ "type": "text", "text": report }]);
    json!({
        "type": "user",
        "message": { "role": "user", "content": [{
            "tool_use_id": tool_use_id,
            "type": "tool_result",
            "content": content,
        }] },
        "parent_tool_use_id": null,
        "session_id": session_id,
        "uuid": ids.uuid(),
        "timestamp": timestamp(),
        "tool_use_result": {
            "status": "completed",
            "prompt": input["prompt"],
            "agentId": task_id,
            "agentType": input["subagent_type"],
            "toolsUsed": [],
            "content": content,
        },
    })
}

/// How a `Bash` command ended, for `bash_result`.
#[derive(Debug)]
pub enum BashOutcome<'a> {
    Succeeded { stdout: &'a str, stderr: &'a str },
    Failed { error: &'a str },
}

/// The tool result text of a successful command: stdout, then stderr when there is any.
fn join_output(stdout: &str, stderr: &str) -> String {
    match (stdout.is_empty(), stderr.is_empty()) {
        (_, true) => stdout.to_owned(),
        (true, false) => stderr.to_owned(),
        (false, false) => format!("{stdout}\n{stderr}"),
    }
}

/// An RFC 3339 UTC time with milliseconds, like the `timestamp` of recorded `user` lines.
fn timestamp() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let secs = now.as_secs();
    let (days, rem) = (secs / 86_400, secs % 86_400);
    // Civil date from a day count (Howard Hinnant's algorithm).
    let z = i64::try_from(days).unwrap_or(0) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60,
        now.subsec_millis()
    )
}

/// `modelUsage` for the session so far: one entry for `model`, cumulative.
fn model_usage(model: &str, totals: &Totals) -> Value {
    json!({
        model: {
            "inputTokens": TURN_INPUT * totals.turns,
            "outputTokens": TURN_OUTPUT * totals.turns,
            "cacheReadInputTokens": TURN_CACHE_READ * totals.turns,
            "cacheCreationInputTokens": TURN_CACHE_WRITE * totals.turns,
            "webSearchRequests": 0,
            "costUSD": totals.cost_usd,
            "contextWindow": 200_000,
            "maxOutputTokens": 64_000,
            "thinkingTokens": 0,
            "canonicalModel": model,
            "provider": "firstParty",
            "costBasis": "list",
        }
    })
}

/// The `result` line of a turn. `totals` already includes this turn.
pub fn result(
    ids: &mut Ids,
    session_id: &str,
    model: &str,
    totals: &Totals,
    turn: &TurnSummary<'_>,
) -> Value {
    json!({
        "type": "result",
        "subtype": "success",
        "is_error": turn.is_error,
        "api_error_status": null,
        "duration_ms": turn.duration_ms,
        "duration_api_ms": turn.duration_ms,
        "num_turns": turn.num_turns,
        "result": turn.text,
        "stop_reason": "end_turn",
        "session_id": session_id,
        "total_cost_usd": totals.cost_usd,
        "usage": {
            "input_tokens": TURN_INPUT,
            "cache_creation_input_tokens": TURN_CACHE_WRITE,
            "cache_read_input_tokens": TURN_CACHE_READ,
            "output_tokens": TURN_OUTPUT,
            "service_tier": "standard",
        },
        "modelUsage": model_usage(model, totals),
        "permission_denials": turn.denials,
        "terminal_reason": if turn.is_error { "api_error" } else { "completed" },
        "uuid": ids.uuid(),
        "result_index": totals.turns.saturating_sub(1),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_deterministic() {
        let mut ids = Ids::default();
        assert_eq!(ids.uuid(), "00000000-0000-4000-8000-000000000001");
        assert_eq!(ids.tool_use(), "toolu_fake00000002");
        assert_eq!(ids.message(), "msg_fake00000003");
    }

    #[test]
    fn result_totals_are_cumulative_in_model_usage() {
        let mut ids = Ids::default();
        let totals = Totals {
            cost_usd: 0.5,
            turns: 2,
        };
        let turn = TurnSummary {
            text: "done",
            is_error: false,
            num_turns: 1,
            duration_ms: 3,
            denials: &[],
        };
        let line = result(&mut ids, "s", "m", &totals, &turn);
        assert_eq!(line["total_cost_usd"], 0.5);
        assert_eq!(line["modelUsage"]["m"]["costUSD"], 0.5);
        assert_eq!(line["modelUsage"]["m"]["outputTokens"], 2 * TURN_OUTPUT);
        assert_eq!(line["usage"]["output_tokens"], TURN_OUTPUT);
    }

    #[test]
    fn bash_lines_have_the_shapes_the_cli_records() {
        let mut ids = Ids::default();
        let refused = bash_refused(&mut ids, "s", "t", "no push");
        assert_eq!(
            refused["message"]["content"][0]["content"],
            "PreToolUse:Bash hook error: no push"
        );
        assert_eq!(refused["message"]["content"][0]["is_error"], true);
        assert_eq!(
            refused["tool_result_meta"][0]["permission_decision"]["source"],
            "hook"
        );

        let ok = BashOutcome::Succeeded {
            stdout: "out",
            stderr: "err",
        };
        let line = bash_result(&mut ids, "s", "t", &ok, Decider::Hook);
        assert_eq!(line["message"]["content"][0]["content"], "out\nerr");
        assert_eq!(line["message"]["content"][0]["is_error"], false);
        assert_eq!(line["tool_use_result"]["interrupted"], false);

        let failed = BashOutcome::Failed {
            error: "Exit code 3\nout",
        };
        let line = bash_result(&mut ids, "s", "t", &failed, Decider::Config);
        assert_eq!(line["message"]["content"][0]["is_error"], true);
        assert_eq!(line["tool_use_result"], "Error: Exit code 3\nout");
        assert_eq!(
            line["tool_result_meta"][0]["permission_decision"]["source"],
            "config"
        );
    }

    #[test]
    fn the_timestamp_is_rfc_3339_with_milliseconds() {
        let text = timestamp();
        assert_eq!(text.len(), 24, "{text}");
        assert!(text.ends_with('Z') && text.as_bytes()[10] == b'T', "{text}");
    }

    #[test]
    fn tool_result_marks_errors_only_when_there_is_one() {
        let mut ids = Ids::default();
        let content = json!([{ "type": "text", "text": "x" }]);
        let ok = tool_result(&mut ids, "s", "t", &content, false);
        let bad = tool_result(&mut ids, "s", "t", &content, true);
        assert!(ok["message"]["content"][0].get("is_error").is_none());
        assert_eq!(bad["message"]["content"][0]["is_error"], true);
    }
}
