//! The HTTP hook endpoints of Claude Code's `PreToolUse`, `PostToolUse` and `PostToolUseFailure`
//! events for the command tools (`Bash`, `Monitor`, `PowerShell`) and, on the pre route, the
//! `Agent` tool (spec 7.2). They sit on the MCP server, behind the same per-run bearer token
//! and the same `Origin` refusal (see [`super::auth`]), at `/hooks/pre-tool-use` and
//! `/hooks/post-tool-use`.
//!
//! The endpoint knows no git: it parses the payload, hands it to a [`HookSink`] together with the
//! [`Caller`] its token resolved to, and answers what the sink says. Only two answers exist
//! (task 2: an `allow` approves a call even when nothing else would, so it is never sent):
//!
//! - `deny` with a reason, as `{"hookSpecificOutput": {"hookEventName": "PreToolUse",
//!   "permissionDecision": "deny", "permissionDecisionReason": ...}}`;
//! - an empty `200`, after which the normal permission flow continues.
//!
//! A `PreToolUse` payload the endpoint cannot read is a `400`, which the settings turn into a
//! block (`onFailure: "block"`): the guard fails closed. The post route never blocks anything and
//! always answers an empty `200` for a payload it could read. Commands and tokens are never
//! logged here.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use axum::Extension;
use axum::Router;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use serde::Deserialize;
use serde_json::{Value, json};

use super::auth::{AuthContext, Caller};

/// The path of the `PreToolUse` route.
pub(crate) const PRE_TOOL_USE_PATH: &str = "/hooks/pre-tool-use";
/// The path of the `PostToolUse` and `PostToolUseFailure` route.
pub(crate) const POST_TOOL_USE_PATH: &str = "/hooks/post-tool-use";

/// Which hook event a call is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HookKind {
    /// Before the call; the answer can refuse it.
    Pre,
    /// After a call that succeeded.
    Post,
    /// After a call that failed (`PostToolUseFailure`).
    PostFailure,
}

/// The tool a hook call is about. The hooks of one settings file share the two routes, so the
/// payload's `tool_name` tells them apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HookTool {
    /// `Bash`: a shell command.
    Bash,
    /// `Monitor`: a command whose output is watched, or a URL (no command then).
    Monitor,
    /// `PowerShell`: judged with the text mode of a `Bash` command.
    PowerShell,
    /// `Agent`: a subagent call. Not a command: the guard answers it on its own terms.
    Agent,
}

/// A tool call as a hook reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HookCall {
    pub(crate) kind: HookKind,
    pub(crate) tool: HookTool,
    /// Claude Code's id of the `tool_use`.
    pub(crate) tool_use_id: String,
    pub(crate) session_id: Option<String>,
    /// The directory the command runs in.
    pub(crate) cwd: Option<String>,
    /// The command, for the command tools. `None` for a `Monitor` call that watches a URL and
    /// for an `Agent` call.
    pub(crate) command: Option<String>,
    /// What an `Agent` call asks for; `None` for every other tool.
    pub(crate) agent: Option<AgentCall>,
}

/// The parts of an `Agent` call's `tool_input` the subagent gate reads.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct AgentCall {
    /// The agent the call names; `None` when the call leaves it out (the CLI then runs its
    /// general-purpose agent).
    pub(crate) subagent_type: Option<String>,
    /// `isolation`, present only when the call itself passes it.
    pub(crate) isolation: Option<String>,
}

/// The future of [`HookSink::handle`]: the reason to refuse the call, or `None` to let it go on.
pub(crate) type HookDelivery<'a> = Pin<Box<dyn Future<Output = Option<String>> + Send + 'a>>;

/// Where hook calls go: implemented by the guard in `orchestrator/guard.rs`. Only a
/// [`HookKind::Pre`] answer can refuse; the others are observation.
pub(crate) trait HookSink: Send + Sync + 'static {
    fn handle(&self, caller: Caller, call: HookCall) -> HookDelivery<'_>;
}

/// The routes, with the sink as their state and `max_body_bytes` as the largest payload (a
/// command and, for the post events, its captured output). The auth layer is added by the server
/// around them.
pub(crate) fn routes(sink: Arc<dyn HookSink>, max_body_bytes: usize) -> Router {
    Router::new()
        .route(PRE_TOOL_USE_PATH, post(pre_tool_use))
        .route(POST_TOOL_USE_PATH, post(post_tool_use))
        .layer(DefaultBodyLimit::max(max_body_bytes))
        .with_state(sink)
}

#[derive(Deserialize)]
struct Payload {
    session_id: Option<String>,
    cwd: Option<String>,
    hook_event_name: Option<String>,
    tool_name: Option<String>,
    tool_input: Option<Value>,
    tool_use_id: Option<String>,
}

/// Why a payload is not a call to judge.
enum Unusable {
    /// Not JSON, or fields of the wrong type: refuse (the hook fails closed).
    Malformed,
    /// A tool no hook entry selects (the matcher should not send it): nothing to do.
    OtherTool,
}

fn parse(kind: HookKind, body: &[u8]) -> Result<HookCall, Unusable> {
    let payload: Payload = serde_json::from_slice(body).map_err(|_| Unusable::Malformed)?;
    let tool = match payload.tool_name.as_deref() {
        Some("Bash") | None => HookTool::Bash,
        Some("Monitor") => HookTool::Monitor,
        Some("PowerShell") => HookTool::PowerShell,
        // Only the pre route is configured for `Agent` (task 4); on the post route it is not a
        // call to observe.
        // Older Claude Code versions call the same tool `Task`.
        Some("Agent" | "Task") if kind == HookKind::Pre => HookTool::Agent,
        // Fail closed: an unrecognized name whose input looks like a subagent call is judged as
        // one instead of being let through.
        Some(_)
            if kind == HookKind::Pre
                && payload
                    .tool_input
                    .as_ref()
                    .is_some_and(|input| input.get("subagent_type").is_some()) =>
        {
            HookTool::Agent
        }
        Some(_) => return Err(Unusable::OtherTool),
    };
    // The route and the event name must agree: a post payload on the pre route would otherwise
    // be judged as a call that has not run.
    let kind = match (kind, payload.hook_event_name.as_deref()) {
        (HookKind::Pre, Some("PreToolUse") | None) => HookKind::Pre,
        (HookKind::Post | HookKind::PostFailure, Some("PostToolUse")) => HookKind::Post,
        (HookKind::Post | HookKind::PostFailure, Some("PostToolUseFailure")) => {
            HookKind::PostFailure
        }
        (HookKind::Post | HookKind::PostFailure, None) => HookKind::Post,
        _ => return Err(Unusable::Malformed),
    };
    let command = payload
        .tool_input
        .as_ref()
        .and_then(|input| input.get("command"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    // A shell call without a command cannot be judged. A `Monitor` call has none when it
    // watches a URL, and an `Agent` call never has one.
    if command.is_none() && matches!(tool, HookTool::Bash | HookTool::PowerShell) {
        return Err(Unusable::Malformed);
    }
    let text = |field: &str| {
        payload
            .tool_input
            .as_ref()
            .and_then(|input| input.get(field))
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    // A `subagent_type` or `isolation` that is not a string cannot be judged: refuse the call.
    if tool == HookTool::Agent
        && ["subagent_type", "isolation"].iter().any(|field| {
            payload
                .tool_input
                .as_ref()
                .and_then(|input| input.get(*field))
                .is_some_and(|value| !value.is_string() && !value.is_null())
        })
    {
        return Err(Unusable::Malformed);
    }
    let agent = (tool == HookTool::Agent).then(|| AgentCall {
        subagent_type: text("subagent_type"),
        isolation: text("isolation"),
    });
    let tool_use_id = payload
        .tool_use_id
        .filter(|id| !id.is_empty())
        .ok_or(Unusable::Malformed)?;
    Ok(HookCall {
        kind,
        tool,
        tool_use_id,
        session_id: payload.session_id,
        cwd: payload.cwd,
        command,
        agent,
    })
}

fn empty() -> Response {
    StatusCode::OK.into_response()
}

fn bad_request() -> Response {
    (StatusCode::BAD_REQUEST, "Bad Request").into_response()
}

fn deny(reason: &str) -> Response {
    let body = json!({
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "deny",
            "permissionDecisionReason": reason,
        }
    });
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/json")],
        body.to_string(),
    )
        .into_response()
}

async fn pre_tool_use(
    State(sink): State<Arc<dyn HookSink>>,
    Extension(auth): Extension<AuthContext>,
    body: Bytes,
) -> Response {
    let call = match parse(HookKind::Pre, &body) {
        Ok(call) => call,
        Err(Unusable::OtherTool) => return empty(),
        Err(Unusable::Malformed) => {
            tracing::warn!(
                worker_id = %auth.caller.worker_id(),
                "refusing a PreToolUse hook payload that cannot be read"
            );
            return bad_request();
        }
    };
    match sink.handle(auth.caller, call).await {
        Some(reason) => deny(&reason),
        None => empty(),
    }
}

async fn post_tool_use(
    State(sink): State<Arc<dyn HookSink>>,
    Extension(auth): Extension<AuthContext>,
    body: Bytes,
) -> Response {
    match parse(HookKind::Post, &body) {
        Ok(call) => {
            // The answer of an observation hook is never used.
            let _ = sink.handle(auth.caller, call).await;
            empty()
        }
        Err(Unusable::OtherTool) => empty(),
        Err(Unusable::Malformed) => bad_request(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pre(value: &Value) -> Result<HookCall, Unusable> {
        parse(HookKind::Pre, value.to_string().as_bytes())
    }

    #[test]
    fn a_pre_payload_yields_the_call() {
        let call = pre(&json!({
            "session_id": "s", "cwd": "/w", "hook_event_name": "PreToolUse",
            "tool_name": "Bash", "tool_input": { "command": "git status" },
            "tool_use_id": "toolu_1",
        }))
        .ok()
        .expect("a call");

        assert_eq!(call.kind, HookKind::Pre);
        assert_eq!(call.tool, HookTool::Bash);
        assert_eq!(call.command.as_deref(), Some("git status"));
        assert_eq!(call.tool_use_id, "toolu_1");
        assert_eq!(call.cwd.as_deref(), Some("/w"));
    }

    #[test]
    fn a_payload_without_a_command_or_an_id_is_malformed() {
        for value in [
            json!({ "tool_name": "Bash", "tool_input": {}, "tool_use_id": "t" }),
            json!({ "tool_name": "Bash", "tool_input": { "command": "ls" } }),
            json!({ "tool_name": "Bash", "tool_input": { "command": "ls" }, "tool_use_id": "" }),
            json!({ "hook_event_name": "PostToolUse", "tool_input": { "command": "ls" },
                    "tool_use_id": "t" }),
        ] {
            assert!(matches!(pre(&value), Err(Unusable::Malformed)), "{value}");
        }
        assert!(matches!(
            parse(HookKind::Pre, b"not json"),
            Err(Unusable::Malformed)
        ));
    }

    #[test]
    fn another_tool_is_not_judged() {
        let value = json!({ "tool_name": "Write", "tool_input": { "file_path": "a" },
                            "tool_use_id": "t" });

        assert!(matches!(pre(&value), Err(Unusable::OtherTool)));
    }

    #[test]
    fn the_command_tools_yield_their_command() {
        for (name, tool) in [
            ("Monitor", HookTool::Monitor),
            ("PowerShell", HookTool::PowerShell),
        ] {
            let call = pre(&json!({ "tool_name": name, "hook_event_name": "PreToolUse",
                "tool_input": { "command": "git status" }, "tool_use_id": "t" }))
            .ok()
            .expect("a call");

            assert_eq!(call.tool, tool, "{name}");
            assert_eq!(call.command.as_deref(), Some("git status"), "{name}");
        }
    }

    #[test]
    fn a_monitor_payload_without_a_command_is_a_call_without_one() {
        let call = pre(&json!({ "tool_name": "Monitor",
            "tool_input": { "url": "http://localhost:3000" }, "tool_use_id": "t" }))
        .ok()
        .expect("a call");

        assert_eq!((call.tool, call.command), (HookTool::Monitor, None));
        // Only a call that has a command to judge needs one.
        for name in ["Bash", "PowerShell"] {
            let value = json!({ "tool_name": name, "tool_input": { "url": "u" },
                                "tool_use_id": "t" });
            assert!(matches!(pre(&value), Err(Unusable::Malformed)), "{name}");
        }
    }

    #[test]
    fn an_agent_payload_is_not_a_command_and_only_the_pre_route_takes_it() {
        let value = json!({ "tool_name": "Agent", "hook_event_name": "PreToolUse",
            "tool_input": { "subagent_type": "reviewer", "prompt": "p", "description": "d" },
            "tool_use_id": "toolu_a" });

        let call = pre(&value).ok().expect("a call");
        assert_eq!((call.tool, call.command.clone()), (HookTool::Agent, None));
        assert_eq!(
            call.agent,
            Some(AgentCall {
                subagent_type: Some("reviewer".into()),
                isolation: None
            })
        );
        assert_eq!(call.tool_use_id, "toolu_a");
        let isolated = json!({ "tool_name": "Agent", "hook_event_name": "PreToolUse",
            "tool_input": { "isolation": "worktree", "agent_id": 3 }, "tool_use_id": "t" });
        let call = pre(&isolated).ok().expect("a call");
        assert_eq!(
            call.agent,
            Some(AgentCall {
                subagent_type: None,
                isolation: Some("worktree".into())
            })
        );
        let post = json!({ "tool_name": "Agent", "hook_event_name": "PostToolUse",
            "tool_input": {}, "tool_use_id": "toolu_a" });
        assert!(matches!(
            parse(HookKind::Post, post.to_string().as_bytes()),
            Err(Unusable::OtherTool)
        ));
    }

    #[test]
    fn a_task_payload_is_judged_as_an_agent_call_and_a_subagent_shape_fails_closed() {
        for name in ["Task", "SomethingNew"] {
            let value = json!({ "tool_name": name, "hook_event_name": "PreToolUse",
                "tool_input": { "subagent_type": "reviewer", "prompt": "p" },
                "tool_use_id": "toolu_t" });
            let call = pre(&value).ok().expect("a call");
            assert_eq!(call.tool, HookTool::Agent, "{name}");
            assert_eq!(
                call.agent.unwrap().subagent_type.as_deref(),
                Some("reviewer")
            );
        }
        let other = json!({ "tool_name": "Read", "hook_event_name": "PreToolUse",
            "tool_input": { "file_path": "/x" }, "tool_use_id": "t" });
        assert!(matches!(
            parse(HookKind::Pre, other.to_string().as_bytes()),
            Err(Unusable::OtherTool)
        ));
    }

    #[test]
    fn a_subagent_type_that_is_not_a_string_is_malformed() {
        for bad in [json!(7), json!({"a": 1}), json!(["x"])] {
            let value = json!({ "tool_name": "Agent", "hook_event_name": "PreToolUse",
                "tool_input": { "subagent_type": bad }, "tool_use_id": "t" });
            assert!(matches!(
                parse(HookKind::Pre, value.to_string().as_bytes()),
                Err(Unusable::Malformed)
            ));
        }
    }

    #[test]
    fn the_post_route_tells_success_from_failure_by_the_event_name() {
        let body = |event: &str| {
            json!({ "hook_event_name": event, "tool_name": "Bash",
                    "tool_input": { "command": "ls" }, "tool_use_id": "t" })
            .to_string()
        };

        let ok = parse(HookKind::Post, body("PostToolUse").as_bytes()).ok();
        let failed = parse(HookKind::Post, body("PostToolUseFailure").as_bytes()).ok();

        assert_eq!(ok.map(|call| call.kind), Some(HookKind::Post));
        assert_eq!(failed.map(|call| call.kind), Some(HookKind::PostFailure));
        assert!(matches!(
            parse(HookKind::Post, body("PreToolUse").as_bytes()),
            Err(Unusable::Malformed)
        ));
    }
}
