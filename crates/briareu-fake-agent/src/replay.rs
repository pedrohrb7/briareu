//! Hooks around the `Bash`, `Monitor` and `Agent` calls of a replayed fixture.
//!
//! A recorded stream replayed with `--settings=<file>` behaves like the real CLI would with that
//! file: after the `assistant` line that holds a `tool_use` of a tool some hook selects, the
//! `PreToolUse` hooks are called with its input; a refusal (or a blocking hook failure) replaces
//! the recorded `tool_result` with the denial of `hook_denied.jsonl` (the command is not run, it
//! was never going to be: the result is a recording); otherwise the recorded `tool_result` is
//! printed and
//! `PostToolUse` (or `PostToolUseFailure` for an error result) follows. Without `--settings`, or
//! with hooks disabled, the stream passes through untouched.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::hooks::{Hooks, PreDecision};
use crate::stream::{self, BashOutcome, Ids};

/// What the fixture said about one hooked call.
struct Call {
    tool: String,
    input: Value,
    /// The reason the hooks gave for refusing it, when they did.
    refused: Option<String>,
    seen_at: Instant,
}

/// Plays the hooks of a settings file around a replayed stream.
pub struct Replay {
    hooks: Hooks,
    calls: HashMap<String, Call>,
    ids: Ids,
    session_id: String,
}

impl Replay {
    /// `None` when the settings file has no hook for a played tool.
    pub fn new(hooks: Hooks, session_id: &str) -> Option<Self> {
        (!hooks.is_empty()).then(|| Self {
            hooks,
            calls: HashMap::new(),
            ids: Ids::default(),
            session_id: session_id.to_owned(),
        })
    }

    /// The lines to print for one recorded line, in order. A line that is not JSON, or has
    /// nothing to do with a `Bash` call, comes back as it is.
    pub fn line(&mut self, line: &[u8]) -> Vec<Vec<u8>> {
        let Ok(value) = serde_json::from_slice::<Value>(line) else {
            return vec![line.to_vec()];
        };
        match value.get("type").and_then(Value::as_str) {
            Some("assistant") => {
                self.tool_uses(&value);
                vec![line.to_vec()]
            }
            Some("user") => self.results(&value, line),
            _ => vec![line.to_vec()],
        }
    }

    /// `PreToolUse` for every hooked call of an assistant line.
    fn tool_uses(&mut self, value: &Value) {
        let blocks = value
            .pointer("/message/content")
            .and_then(Value::as_array)
            .into_iter()
            .flatten();
        for block in blocks {
            if block.get("type").and_then(Value::as_str) != Some("tool_use") {
                continue;
            }
            let (Some(id), Some(tool), Some(input)) = (
                block.get("id").and_then(Value::as_str),
                block.get("name").and_then(Value::as_str),
                block.get("input"),
            ) else {
                continue;
            };
            if !self.hooks.applies_to(tool) {
                continue;
            }
            let refused = match self.hooks.pre_tool_use(tool, input, id) {
                PreDecision::Proceed => None,
                PreDecision::Denied(reason) | PreDecision::Blocked(reason) => Some(reason),
            };
            self.calls.insert(
                id.to_owned(),
                Call {
                    tool: tool.to_owned(),
                    input: input.clone(),
                    refused,
                    seen_at: Instant::now(),
                },
            );
        }
    }

    /// The recorded result of a hooked call, or its denial.
    fn results(&mut self, value: &Value, line: &[u8]) -> Vec<Vec<u8>> {
        let blocks: Vec<&Value> = value
            .pointer("/message/content")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|block| block.get("type").and_then(Value::as_str) == Some("tool_result"))
            .collect();
        let tracked: Vec<(&str, &Value)> = blocks
            .iter()
            .filter_map(|block| {
                let id = block.get("tool_use_id").and_then(Value::as_str)?;
                self.calls.contains_key(id).then_some((id, *block))
            })
            .collect();
        if tracked.is_empty() {
            return vec![line.to_vec()];
        }
        let mut out = Vec::new();
        let all_refused = tracked.len() == blocks.len()
            && tracked
                .iter()
                .all(|(id, _)| self.calls[*id].refused.is_some());
        if all_refused {
            for (id, _) in &tracked {
                let call = &self.calls[*id];
                let reason = call.refused.clone().unwrap_or_default();
                let refusal =
                    stream::tool_refused(&mut self.ids, &self.session_id, &call.tool, id, &reason);
                out.push(refusal.to_string().into_bytes());
            }
            return out;
        }
        out.push(line.to_vec());
        for (id, block) in tracked {
            let Some(call) = self.calls.get(id) else {
                continue;
            };
            if call.refused.is_some() {
                continue;
            }
            let text = result_text(block);
            let is_error = block
                .get("is_error")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let outcome = if is_error {
                BashOutcome::Failed { error: &text }
            } else {
                BashOutcome::Succeeded {
                    stdout: &text,
                    stderr: "",
                }
            };
            self.hooks.post_tool_use(
                &call.tool,
                &call.input,
                id,
                &outcome,
                call.seen_at.elapsed().max(Duration::ZERO),
            );
        }
        out
    }
}

/// The text of a `tool_result` block: a string, or the `text` of its parts.
fn result_text(block: &Value) -> String {
    match block.get("content") {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(parts)) => parts
            .iter()
            .filter_map(|part| part.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}
