//! The fake agent's HTTP hooks: what Claude Code does around a `Bash`, `Monitor` or `Agent` tool
//! call when `--settings=<file>` holds `hooks` entries of `type: "http"` whose matcher selects
//! the tool.
//!
//! Behavior reproduced (recorded on Claude Code 2.1.323, `docs/concepts/agent-cli-contracts.md`):
//!
//! - `PreToolUse` runs before the command. An empty 2xx lets it run; a body with
//!   `hookSpecificOutput.permissionDecision: "deny"` refuses it with the reason. A connection
//!   error, a timeout, a non-2xx status or an unparseable body is a hook failure: with
//!   `onFailure: "block"` the call does not run, otherwise it goes on.
//! - `PostToolUse` runs after a command that exited 0 (payload has `tool_response` with
//!   `stdout`, `stderr`, `interrupted`, no exit code). A command that failed runs
//!   `PostToolUseFailure` instead (payload has `error`, no `tool_response`). Their answers do
//!   not change the call.
//!
//! A `Monitor` call carries its `command` (or `url`) in `tool_input` like a `Bash` one; an
//! `Agent` call carries `subagent_type`, `description`, `prompt` and, when the call has it,
//! `isolation`, and no `agent_id` (the fake plays the main agent only), as recorded in
//! `mine_agent_hook_deny.jsonl`.
//!
//! Every response is echoed on stderr as `fake-agent-hook {"event","status","body"}` (`status`
//! is `null` when there was no response, `body` then holds the failure text).

use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};

use crate::stream::BashOutcome;

/// The tools the fake plays hooks for; an entry whose matcher selects none of them is left out.
pub const PLAYED_TOOLS: [&str; 3] = ["Bash", "Monitor", "Agent"];

/// Timeout of a hook that sets none; Claude Code's own default is far longer, this only has
/// to be bounded for a test that points a hook at a silent server.
const DEFAULT_TIMEOUT_SECS: u64 = 10;

/// One `type: "http"` hook entry.
#[derive(Debug)]
struct HttpHook {
    url: String,
    headers: Vec<(String, String)>,
    /// `onFailure: "block"`.
    block_on_failure: bool,
    agent: ureq::Agent,
}

/// A hook entry and the matcher of the group it came from.
#[derive(Debug)]
struct Entry {
    matcher: String,
    hook: HttpHook,
}

/// What the `PreToolUse` hooks decided about a call.
#[derive(Debug, PartialEq, Eq)]
pub enum PreDecision {
    /// Run the command.
    Proceed,
    /// A hook answered `deny`. The text is the hook's reason.
    Denied(String),
    /// A hook failed with `onFailure: "block"`. The text says how.
    Blocked(String),
}

/// The hooks of a settings file that apply to a played tool, plus the session facts their
/// payloads carry.
#[derive(Debug)]
pub struct Hooks {
    pre: Vec<Entry>,
    post: Vec<Entry>,
    post_failure: Vec<Entry>,
    session_id: String,
    cwd: String,
    permission_mode: String,
}

impl Hooks {
    /// Reads `hooks` from a settings file. `disableAllHooks: true` leaves none. Entries that
    /// are not HTTP hooks (`command` and so on) are ignored: the fake agent plays HTTP only.
    pub fn from_settings_file(
        path: &Path,
        session_id: &str,
        cwd: &str,
        permission_mode: &str,
    ) -> Result<Self, String> {
        let text = fs::read_to_string(path)
            .map_err(|error| format!("cannot read settings {}: {error}", path.display()))?;
        let settings: Value = serde_json::from_str(&text)
            .map_err(|error| format!("settings {} is not JSON: {error}", path.display()))?;
        let disabled = settings
            .get("disableAllHooks")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let collect = |event: &str| -> Result<Vec<Entry>, String> {
            if disabled {
                return Ok(Vec::new());
            }
            let Some(groups) = settings.pointer(&format!("/hooks/{event}")) else {
                return Ok(Vec::new());
            };
            let groups = groups
                .as_array()
                .ok_or_else(|| format!("`hooks.{event}` is not a list"))?;
            let mut found = Vec::new();
            for group in groups {
                let matcher = group.get("matcher").and_then(Value::as_str).unwrap_or("");
                if !PLAYED_TOOLS.iter().any(|tool| matches_tool(matcher, tool)) {
                    continue;
                }
                let entries = group
                    .get("hooks")
                    .and_then(Value::as_array)
                    .ok_or_else(|| format!("a `hooks.{event}` group has no `hooks` list"))?;
                for entry in entries {
                    if entry.get("type").and_then(Value::as_str) == Some("http") {
                        found.push(Entry {
                            matcher: matcher.to_owned(),
                            hook: HttpHook::from_entry(entry, event)?,
                        });
                    }
                }
            }
            Ok(found)
        };
        Ok(Self {
            pre: collect("PreToolUse")?,
            post: collect("PostToolUse")?,
            post_failure: collect("PostToolUseFailure")?,
            session_id: session_id.to_owned(),
            cwd: cwd.to_owned(),
            permission_mode: permission_mode.to_owned(),
        })
    }

    /// Calls every `PreToolUse` hook that selects `tool`, in order, until one refuses or
    /// blocks. `input` is the call's `tool_input`.
    pub fn pre_tool_use(&self, tool: &str, input: &Value, tool_use_id: &str) -> PreDecision {
        let payload = self.payload("PreToolUse", tool, tool_use_id, input.clone());
        for entry in selecting(&self.pre, tool) {
            let hook = &entry.hook;
            match hook.send("PreToolUse", &payload) {
                Ok(body) => {
                    if let Some(reason) = denial(&body) {
                        return PreDecision::Denied(reason);
                    }
                }
                Err(failure) if hook.block_on_failure => return PreDecision::Blocked(failure),
                Err(_) => {}
            }
        }
        PreDecision::Proceed
    }

    /// Calls the `PostToolUse` hooks that select `tool` after a success, or
    /// `PostToolUseFailure` after a failure. `input` is the `tool_input` the call ended with
    /// (a hook that rewrote it makes it differ from the one `PreToolUse` saw). Their answers
    /// and failures never change the call.
    pub fn post_tool_use(
        &self,
        tool: &str,
        input: &Value,
        tool_use_id: &str,
        outcome: &BashOutcome<'_>,
        duration: Duration,
    ) {
        let input = input.clone();
        let (event, hooks, mut payload) = match outcome {
            BashOutcome::Succeeded { stdout, stderr } => {
                let mut payload = self.payload("PostToolUse", tool, tool_use_id, input);
                payload["tool_response"] = json!({
                    "stdout": stdout,
                    "stderr": stderr,
                    "interrupted": false,
                    "isImage": false,
                    "noOutputExpected": false,
                });
                ("PostToolUse", &self.post, payload)
            }
            BashOutcome::Failed { error } => {
                let mut payload = self.payload("PostToolUseFailure", tool, tool_use_id, input);
                payload["error"] = json!(error);
                payload["is_interrupt"] = json!(false);
                ("PostToolUseFailure", &self.post_failure, payload)
            }
        };
        payload["duration_ms"] = json!(u64::try_from(duration.as_millis()).unwrap_or(0));
        for entry in selecting(hooks, tool) {
            // Failures are echoed by `send`; a post hook cannot stop anything.
            let _ = entry.hook.send(event, &payload);
        }
    }

    /// Whether no hook applies to any played tool.
    pub fn is_empty(&self) -> bool {
        self.pre.is_empty() && self.post.is_empty() && self.post_failure.is_empty()
    }

    /// Whether some hook (of any event) selects `tool`.
    pub fn applies_to(&self, tool: &str) -> bool {
        [&self.pre, &self.post, &self.post_failure]
            .into_iter()
            .any(|entries| selecting(entries, tool).next().is_some())
    }

    fn payload(&self, event: &str, tool: &str, tool_use_id: &str, tool_input: Value) -> Value {
        json!({
            "session_id": self.session_id,
            "transcript_path": format!("{}/.fake-agent-transcript.jsonl", self.cwd),
            "cwd": self.cwd,
            "permission_mode": self.permission_mode,
            "hook_event_name": event,
            "tool_name": tool,
            "tool_input": tool_input,
            "tool_use_id": tool_use_id,
        })
    }
}

impl HttpHook {
    fn from_entry(entry: &Value, event: &str) -> Result<Self, String> {
        let url = entry
            .get("url")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("an HTTP hook of `{event}` has no `url`"))?
            .to_owned();
        let headers = entry
            .get("headers")
            .and_then(Value::as_object)
            .map(|map| {
                map.iter()
                    .filter_map(|(key, value)| Some((key.clone(), value.as_str()?.to_owned())))
                    .collect()
            })
            .unwrap_or_default();
        let timeout = Duration::from_secs(
            entry
                .get("timeout")
                .and_then(Value::as_u64)
                .unwrap_or(DEFAULT_TIMEOUT_SECS),
        );
        let block_on_failure = entry.get("onFailure").and_then(Value::as_str) == Some("block");
        // A non-2xx status is an answer to judge, not a transport error.
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(timeout))
            .user_agent("briareu-fake-agent")
            .build()
            .into();
        Ok(Self {
            url,
            headers,
            block_on_failure,
            agent,
        })
    }

    /// Posts the payload. `Ok` is the 2xx body; `Err` is the failure, already echoed.
    fn send(&self, event: &str, payload: &Value) -> Result<String, String> {
        let mut request = self
            .agent
            .post(&self.url)
            .header("Content-Type", "application/json");
        for (key, value) in &self.headers {
            request = request.header(key.as_str(), value.as_str());
        }
        let outcome = request
            .send(payload.to_string().as_str())
            .map_err(|error| (None, format!("request failed: {error}")))
            .and_then(|response| {
                let status = response.status().as_u16();
                let body = response
                    .into_body()
                    .read_to_string()
                    .map_err(|error| (Some(status), format!("unreadable response: {error}")))?;
                if status / 100 != 2 {
                    return Err((Some(status), format!("HTTP {status}")));
                }
                // A body that is not JSON (and not empty) is invalid hook output.
                if !body.trim().is_empty() && serde_json::from_str::<Value>(&body).is_err() {
                    return Err((Some(status), "invalid hook output".to_owned()));
                }
                echo(event, Some(status), &body);
                Ok(body)
            });
        outcome.map_err(|(status, failure)| {
            echo(event, status, &failure);
            failure
        })
    }
}

/// The entries whose matcher selects `tool`.
fn selecting<'a>(entries: &'a [Entry], tool: &'a str) -> impl Iterator<Item = &'a Entry> {
    entries
        .iter()
        .filter(move |entry| matches_tool(&entry.matcher, tool))
}

/// Whether a settings `matcher` selects `tool`: empty or `*` selects every tool, otherwise a
/// `|` list of names (the regex subset the settings written by Briareu use).
fn matches_tool(matcher: &str, tool: &str) -> bool {
    matcher.is_empty() || matcher == "*" || matcher.split('|').any(|name| name == tool)
}

/// The reason of a `deny` decision in a hook's answer, when it is one.
fn denial(body: &str) -> Option<String> {
    let value: Value = serde_json::from_str(body.trim()).ok()?;
    let output = value.get("hookSpecificOutput")?;
    if output.get("permissionDecision").and_then(Value::as_str) != Some("deny") {
        return None;
    }
    Some(
        output
            .get("permissionDecisionReason")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
    )
}

fn echo(event: &str, status: Option<u16>, body: &str) {
    let body = serde_json::from_str::<Value>(body.trim()).unwrap_or_else(|_| json!(body));
    let line = json!({ "event": event, "status": status, "body": body });
    let _ = writeln!(io::stderr().lock(), "fake-agent-hook {line}");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(dir: &Path, value: &Value) -> std::path::PathBuf {
        let path = dir.join("settings.json");
        fs::write(&path, value.to_string()).unwrap();
        path
    }

    fn hooks_of(value: &Value) -> Result<Hooks, String> {
        let dir = tempfile::tempdir().unwrap();
        Hooks::from_settings_file(&settings(dir.path(), value), "s", "/w", "acceptEdits")
    }

    #[test]
    fn reads_the_http_hooks_of_the_settings_briareu_writes() {
        let hooks = hooks_of(&json!({
            "disableAllHooks": false,
            "hooks": {
                "PreToolUse": [{ "matcher": "Bash", "hooks": [{
                    "type": "http", "url": "http://127.0.0.1:1/pre",
                    "headers": { "Authorization": "Bearer t" }, "timeout": 7, "onFailure": "block"
                }] }],
                "PostToolUse": [{ "matcher": "Bash", "hooks": [{
                    "type": "http", "url": "http://127.0.0.1:1/post", "onFailure": "continue"
                }] }],
                "PostToolUseFailure": [{ "matcher": "Bash", "hooks": [{
                    "type": "http", "url": "http://127.0.0.1:1/post"
                }] }],
            }
        }))
        .unwrap();
        assert_eq!(hooks.pre.len(), 1);
        assert!(hooks.pre[0].hook.block_on_failure);
        assert_eq!(
            hooks.pre[0].hook.headers,
            [("Authorization".to_owned(), "Bearer t".to_owned())]
        );
        assert!(!hooks.post[0].hook.block_on_failure);
        assert_eq!(hooks.post_failure.len(), 1);
    }

    #[test]
    fn other_tools_command_hooks_and_disabled_hooks_are_left_out() {
        let other = hooks_of(&json!({ "hooks": { "PreToolUse": [
            { "matcher": "Write", "hooks": [{ "type": "http", "url": "http://x/" }] },
            { "matcher": "Bash", "hooks": [{ "type": "command", "command": "true" }] },
        ] } }))
        .unwrap();
        assert!(other.is_empty());

        let disabled = hooks_of(&json!({ "disableAllHooks": true, "hooks": { "PreToolUse": [
            { "matcher": "Bash", "hooks": [{ "type": "http", "url": "http://x/" }] },
        ] } }))
        .unwrap();
        assert!(disabled.is_empty());
    }

    #[test]
    fn matchers_select_tools_by_name_list_or_wildcard() {
        assert!(matches_tool("Bash", "Bash"));
        assert!(matches_tool("Write|Bash", "Bash"));
        assert!(matches_tool("Bash|Monitor", "Monitor"));
        assert!(matches_tool("", "Agent"));
        assert!(matches_tool("*", "Monitor"));
        assert!(!matches_tool("Write", "Bash"));
        assert!(!matches_tool("BashOutput", "Bash"));
        assert!(!matches_tool("Bash", "Monitor"));
    }

    #[test]
    fn a_group_applies_to_the_played_tools_its_matcher_selects() {
        let hooks = hooks_of(&json!({ "hooks": { "PreToolUse": [
            { "matcher": "Bash|Monitor", "hooks": [{ "type": "http", "url": "http://x/" }] },
            { "matcher": "Agent", "hooks": [{ "type": "http", "url": "http://y/" }] },
        ] } }))
        .unwrap();
        assert!(hooks.applies_to("Bash") && hooks.applies_to("Monitor"));
        assert!(hooks.applies_to("Agent"));
        assert!(!hooks.applies_to("Write"));
        let bash_only = hooks_of(&json!({ "hooks": { "PreToolUse": [
            { "matcher": "Bash", "hooks": [{ "type": "http", "url": "http://x/" }] },
        ] } }))
        .unwrap();
        assert!(bash_only.applies_to("Bash"));
        assert!(!bash_only.applies_to("Monitor") && !bash_only.applies_to("Agent"));
    }

    #[test]
    fn a_malformed_settings_file_is_an_error() {
        assert!(hooks_of(&json!({ "hooks": { "PreToolUse": {} } })).is_err());
        assert!(hooks_of(&json!({ "hooks": { "PreToolUse": [{ "matcher": "Bash" }] } })).is_err());
        assert!(
            hooks_of(&json!({ "hooks": { "PreToolUse": [{ "hooks": [{ "type": "http" }] }] } }))
                .is_err()
        );
    }

    #[test]
    fn only_a_deny_decision_is_a_denial() {
        let deny = r#"{"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"deny","permissionDecisionReason":"no push"}}"#;
        assert_eq!(denial(deny).as_deref(), Some("no push"));
        assert_eq!(denial(""), None);
        assert_eq!(denial("{}"), None);
        let allow = r#"{"hookSpecificOutput":{"permissionDecision":"allow"}}"#;
        assert_eq!(denial(allow), None);
    }
}
