//! Line templates: the `stream-json` lines the fake agent prints for `steps`, in the shapes of
//! the real recordings (`crates/orquestra-core/tests/fixtures/claude_code/leader_multi_turn.jsonl`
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
}

pub fn init(
    ids: &mut Ids,
    session_id: &str,
    cwd: &str,
    model: &str,
    tools: &[String],
    server: Option<(&str, bool)>,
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
    json!({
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
    })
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
        "permission_denials": [],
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
        };
        let line = result(&mut ids, "s", "m", &totals, &turn);
        assert_eq!(line["total_cost_usd"], 0.5);
        assert_eq!(line["modelUsage"]["m"]["costUSD"], 0.5);
        assert_eq!(line["modelUsage"]["m"]["outputTokens"], 2 * TURN_OUTPUT);
        assert_eq!(line["usage"]["output_tokens"], TURN_OUTPUT);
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
