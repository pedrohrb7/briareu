//! The tools the server offers (spec 4): which role sees which, their input schemas, and the
//! validation of a call's arguments before anything reaches a conductor.
//!
//! Each tool has an argument struct deriving `serde::Deserialize` (the validation) and
//! `schemars::JsonSchema` (the `inputSchema` clients show the model). Unknown fields are
//! refused so a misspelled argument is reported to the model instead of being ignored. Plan
//! rules (cycles, titles, dependencies) are not checked here: `leader/plan.rs` owns them.

use std::sync::Arc;

use rmcp::handler::server::common::schema_for_type;
use rmcp::model::{CallToolResult, ContentBlock, JsonObject, Tool};
use rmcp::schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Map, Value};

use super::auth::CallerRole;
use crate::orchestrator::Limits;

/// The longest free text argument (a question, an answer, a reason, a summary), in characters.
/// The same limit as the user's messages (spec 7, `Limits`).
pub(crate) const TEXT_MAX: usize = 20_000;
/// The longest ref or subtask key.
const REF_MAX: usize = 40;

/// What the argument checks need to know about the sizes allowed.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ArgLimits {
    pub(crate) text_max: usize,
    /// The plan limits (subtask count, title, brief) and the check command limits.
    pub(crate) plan: Limits,
}

impl Default for ArgLimits {
    fn default() -> Self {
        Self {
            text_max: TEXT_MAX,
            plan: Limits::default(),
        }
    }
}

// ----- Argument types -----

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "rmcp::schemars")]
pub(crate) struct GetStatusArgs {
    /// Also include every subtask brief (long).
    #[serde(default)]
    pub(crate) include_briefs: bool,
}

/// One subtask of a proposed plan.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "rmcp::schemars")]
pub(crate) struct PlanSubtaskArgs {
    /// An existing subtask ref (s1, s2...) to keep or change it, or any other unique string for
    /// a new subtask.
    pub(crate) key: String,
    pub(crate) title: String,
    /// The worker's whole prompt.
    pub(crate) brief: String,
    /// The agent CLI; the default provider when absent.
    #[serde(default)]
    pub(crate) provider: Option<String>,
    /// The model; the CLI's default when absent.
    #[serde(default)]
    pub(crate) model: Option<String>,
    /// Keys of the subtasks that must be accepted first.
    #[serde(default)]
    pub(crate) depends_on: Vec<String>,
    /// Run an ended, unaccepted subtask again.
    #[serde(default)]
    pub(crate) rerun: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "rmcp::schemars")]
pub(crate) struct ProposePlanArgs {
    /// Why the plan is shaped this way.
    pub(crate) rationale: String,
    /// The full plan, in the order the subtasks should start.
    pub(crate) subtasks: Vec<PlanSubtaskArgs>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "rmcp::schemars")]
pub(crate) struct AskUserArgs {
    pub(crate) question: String,
    #[serde(default)]
    pub(crate) context: Option<String>,
    /// The ref of a worker question this one is about.
    #[serde(default)]
    pub(crate) about_question: Option<String>,
    /// An answer you suggest when you have a reasonable default; the user can use it as is.
    #[serde(default)]
    pub(crate) suggestion: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "rmcp::schemars")]
pub(crate) struct AnswerWorkerArgs {
    /// The ref of the worker's question.
    pub(crate) question: String,
    pub(crate) answer: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "rmcp::schemars")]
pub(crate) struct ReadResultArgs {
    /// The subtask ref.
    pub(crate) subtask: String,
    /// A file path: returns that file's diff instead of the summary.
    #[serde(default)]
    pub(crate) path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "rmcp::schemars")]
pub(crate) struct AcceptResultArgs {
    /// The subtask ref.
    pub(crate) subtask: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "rmcp::schemars")]
pub(crate) struct CancelWorkerArgs {
    /// The subtask ref.
    pub(crate) subtask: String,
    pub(crate) reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "rmcp::schemars")]
pub(crate) struct RunChecksArgs {
    /// Commands from the allowlist, without shell operators.
    pub(crate) commands: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "rmcp::schemars")]
pub(crate) struct SubtaskSummaryArgs {
    /// The subtask ref.
    pub(crate) subtask: String,
    pub(crate) summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "rmcp::schemars")]
pub(crate) struct SubmitSummaryArgs {
    pub(crate) subtasks: Vec<SubtaskSummaryArgs>,
    /// Refs of the checks that back the summary.
    #[serde(default)]
    pub(crate) checks: Vec<String>,
    pub(crate) known_issues: String,
    /// ready: done and backed by the checks; ready_with_issues: usable, the known issues say
    /// what is left; not_ready: should not be applied as it is.
    pub(crate) verdict: VerdictArg,
    /// What the user should do next. Briareu never merges: the user applies the result to their
    /// own folder.
    pub(crate) recommendation: String,
}

/// The leader's verdict in `submit_summary`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(crate = "rmcp::schemars")]
pub(crate) enum VerdictArg {
    Ready,
    ReadyWithIssues,
    NotReady,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "rmcp::schemars")]
pub(crate) struct AskLeaderArgs {
    pub(crate) question: String,
    #[serde(default)]
    pub(crate) context: Option<String>,
}

// ----- Requests -----

/// A validated tool call, ready for a conductor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ToolRequest {
    GetStatus(GetStatusArgs),
    ProposePlan(ProposePlanArgs),
    AskUser(AskUserArgs),
    AnswerWorker(AnswerWorkerArgs),
    ReadResult(ReadResultArgs),
    AcceptResult(AcceptResultArgs),
    CancelWorker(CancelWorkerArgs),
    RunChecks(RunChecksArgs),
    SubmitSummary(SubmitSummaryArgs),
    AskLeader(AskLeaderArgs),
}

impl ToolRequest {
    /// The tool's name as the model calls it.
    pub(crate) fn name(&self) -> &'static str {
        match self {
            Self::GetStatus(_) => "get_status",
            Self::ProposePlan(_) => "propose_plan",
            Self::AskUser(_) => "ask_user",
            Self::AnswerWorker(_) => "answer_worker",
            Self::ReadResult(_) => "read_result",
            Self::AcceptResult(_) => "accept_result",
            Self::CancelWorker(_) => "cancel_worker",
            Self::RunChecks(_) => "run_checks",
            Self::SubmitSummary(_) => "submit_summary",
            Self::AskLeader(_) => "ask_leader",
        }
    }
}

/// A tool call that cannot be forwarded, with a message the model can act on.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub(crate) struct ToolRefused(pub(crate) String);

impl ToolRefused {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

/// What a conductor answers: the JSON result, or a refusal.
pub(crate) type ToolReply = Result<Value, ToolRefused>;

// ----- Catalog -----

struct ToolDef {
    name: &'static str,
    role: CallerRole,
    description: &'static str,
    schema: fn() -> Arc<JsonObject>,
}

fn schema<T: JsonSchema + std::any::Any>() -> Arc<JsonObject> {
    schema_for_type::<T>()
}

const CATALOG: &[ToolDef] = &[
    ToolDef {
        name: "get_status",
        role: CallerRole::Leader,
        description: "Current phase, plan, subtask states, open questions, running checks, branch and concurrency. Returns immediately.",
        schema: schema::<GetStatusArgs>,
    },
    ToolDef {
        name: "propose_plan",
        role: CallerRole::Leader,
        description: "Propose the full plan (or a replan) for the user's approval. The decision arrives later as a message.",
        schema: schema::<ProposePlanArgs>,
    },
    ToolDef {
        name: "ask_user",
        role: CallerRole::Leader,
        description: "Ask the user a question. The answer arrives later as a message.",
        schema: schema::<AskUserArgs>,
    },
    ToolDef {
        name: "answer_worker",
        role: CallerRole::Leader,
        description: "Answer a question a worker asked you.",
        schema: schema::<AnswerWorkerArgs>,
    },
    ToolDef {
        name: "read_result",
        role: CallerRole::Leader,
        description: "Read what a finished worker did: final message, changed files, diff stats. With a path, that file's diff.",
        schema: schema::<ReadResultArgs>,
    },
    ToolDef {
        name: "accept_result",
        role: CallerRole::Leader,
        description: "Merge a succeeded worker's branch into the orchestration branch.",
        schema: schema::<AcceptResultArgs>,
    },
    ToolDef {
        name: "cancel_worker",
        role: CallerRole::Leader,
        description: "Cancel a running worker, with the reason.",
        schema: schema::<CancelWorkerArgs>,
    },
    ToolDef {
        name: "run_checks",
        role: CallerRole::Leader,
        description: "Run allowlisted commands (tests, lints) in the orchestration worktree. Results arrive later as a message.",
        schema: schema::<RunChecksArgs>,
    },
    ToolDef {
        name: "submit_summary",
        role: CallerRole::Leader,
        description: "Submit the final summary for the user's review. The decision arrives later as a message.",
        schema: schema::<SubmitSummaryArgs>,
    },
    ToolDef {
        name: "ask_leader",
        role: CallerRole::Worker,
        description: "Ask the leader a question when a decision affects other subtasks. Waits for the answer, which can take a long time.",
        schema: schema::<AskLeaderArgs>,
    },
];

/// The tool definitions a role sees in `tools/list`.
pub(crate) fn tools_for(role: CallerRole) -> Vec<Tool> {
    CATALOG
        .iter()
        .filter(|def| def.role == role)
        .map(|def| Tool::new(def.name, def.description, (def.schema)()))
        .collect()
}

/// Why a call was not turned into a [`ToolRequest`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum CallError {
    #[error("unknown tool `{0}`")]
    Unknown(String),
    #[error("the tool `{tool}` is not available to the {role}", role = .role.as_str())]
    WrongRole { tool: String, role: CallerRole },
    #[error("invalid arguments for `{tool}`: {message}")]
    Invalid { tool: String, message: String },
}

impl CallError {
    /// The message returned to the model as the tool result.
    pub(crate) fn message_for(&self, role: CallerRole) -> String {
        match self {
            Self::Unknown(_) | Self::WrongRole { .. } => {
                let names: Vec<&str> = CATALOG
                    .iter()
                    .filter(|def| def.role == role)
                    .map(|def| def.name)
                    .collect();
                format!("{self}. Available tools: {}.", names.join(", "))
            }
            Self::Invalid { .. } => self.to_string(),
        }
    }
}

/// Checks the role, deserializes and bounds the arguments of a `tools/call`.
pub(crate) fn parse_call(
    role: CallerRole,
    name: &str,
    arguments: Option<JsonObject>,
    limits: &ArgLimits,
) -> Result<ToolRequest, CallError> {
    let Some(def) = CATALOG.iter().find(|def| def.name == name) else {
        return Err(CallError::Unknown(name.to_owned()));
    };
    if def.role != role {
        return Err(CallError::WrongRole {
            tool: name.to_owned(),
            role,
        });
    }
    let invalid = |message: String| CallError::Invalid {
        tool: name.to_owned(),
        message,
    };
    let value = Value::Object(arguments.unwrap_or_default());
    let request = match name {
        "get_status" => ToolRequest::GetStatus(from_value(value).map_err(invalid)?),
        "propose_plan" => ToolRequest::ProposePlan(from_value(value).map_err(invalid)?),
        "ask_user" => ToolRequest::AskUser(from_value(value).map_err(invalid)?),
        "answer_worker" => ToolRequest::AnswerWorker(from_value(value).map_err(invalid)?),
        "read_result" => ToolRequest::ReadResult(from_value(value).map_err(invalid)?),
        "accept_result" => ToolRequest::AcceptResult(from_value(value).map_err(invalid)?),
        "cancel_worker" => ToolRequest::CancelWorker(from_value(value).map_err(invalid)?),
        "run_checks" => ToolRequest::RunChecks(from_value(value).map_err(invalid)?),
        "submit_summary" => ToolRequest::SubmitSummary(from_value(value).map_err(invalid)?),
        "ask_leader" => ToolRequest::AskLeader(from_value(value).map_err(invalid)?),
        // The catalog lookup above already matched `name`.
        _ => return Err(CallError::Unknown(name.to_owned())),
    };
    check_sizes(&request, limits).map_err(|errors| invalid(errors.join("; ")))?;
    Ok(request)
}

fn from_value<T: serde::de::DeserializeOwned>(value: Value) -> Result<T, String> {
    serde_json::from_value(value).map_err(|error| error.to_string())
}

/// Collects every size problem, with the field path, so the model can fix them in one go.
struct Problems(Vec<String>);

impl Problems {
    fn text(&mut self, field: &str, value: &str, max: usize) {
        if value.trim().is_empty() {
            self.0.push(format!("{field} must not be empty"));
        } else {
            self.bounded(field, value, max);
        }
    }

    fn optional_text(&mut self, field: &str, value: Option<&str>, max: usize) {
        if let Some(value) = value {
            self.bounded(field, value, max);
        }
    }

    fn bounded(&mut self, field: &str, value: &str, max: usize) {
        if value.chars().count() > max {
            self.0
                .push(format!("{field} must be at most {max} characters"));
        }
    }

    fn reference(&mut self, field: &str, value: &str) {
        self.text(field, value, REF_MAX);
    }
}

fn check_sizes(request: &ToolRequest, limits: &ArgLimits) -> Result<(), Vec<String>> {
    let text_max = limits.text_max;
    let mut p = Problems(Vec::new());
    match request {
        ToolRequest::GetStatus(_) => {}
        ToolRequest::ProposePlan(args) => {
            p.text("rationale", &args.rationale, 10_000);
            if args.subtasks.len() > limits.plan.tasks_max {
                p.0.push(format!(
                    "subtasks must have at most {} entries",
                    limits.plan.tasks_max
                ));
            }
            // Cap the work done on a huge list; the first problems are enough to report.
            for (index, subtask) in args.subtasks.iter().take(limits.plan.tasks_max).enumerate() {
                let at = |name: &str| format!("subtasks[{index}].{name}");
                p.text(&at("key"), &subtask.key, REF_MAX);
                p.text(&at("title"), &subtask.title, limits.plan.title_max);
                p.text(&at("brief"), &subtask.brief, limits.plan.brief_max);
                p.optional_text(&at("provider"), subtask.provider.as_deref(), 200);
                p.optional_text(&at("model"), subtask.model.as_deref(), 200);
                if subtask.depends_on.len() > limits.plan.tasks_max {
                    p.0.push(format!("{} is too long", at("depends_on")));
                }
                for (dep, key) in subtask.depends_on.iter().enumerate() {
                    p.text(&format!("{}[{dep}]", at("depends_on")), key, REF_MAX);
                }
            }
        }
        ToolRequest::AskUser(args) => {
            p.text("question", &args.question, text_max);
            p.optional_text("context", args.context.as_deref(), text_max);
            p.optional_text("suggestion", args.suggestion.as_deref(), text_max);
            if let Some(about) = &args.about_question {
                p.reference("about_question", about);
            }
        }
        ToolRequest::AnswerWorker(args) => {
            p.reference("question", &args.question);
            p.text("answer", &args.answer, text_max);
        }
        ToolRequest::ReadResult(args) => {
            p.reference("subtask", &args.subtask);
            p.optional_text("path", args.path.as_deref(), 4096);
        }
        ToolRequest::AcceptResult(args) => p.reference("subtask", &args.subtask),
        ToolRequest::CancelWorker(args) => {
            p.reference("subtask", &args.subtask);
            p.text("reason", &args.reason, text_max);
        }
        ToolRequest::RunChecks(args) => {
            if args.commands.is_empty() {
                p.0.push("commands must not be empty".to_owned());
            }
            if args.commands.len() > limits.plan.allowed_commands_max {
                p.0.push(format!(
                    "commands must have at most {} entries",
                    limits.plan.allowed_commands_max
                ));
            }
            for (index, command) in args
                .commands
                .iter()
                .take(limits.plan.allowed_commands_max)
                .enumerate()
            {
                p.text(
                    &format!("commands[{index}]"),
                    command,
                    limits.plan.allowed_command_max,
                );
            }
        }
        ToolRequest::SubmitSummary(args) => {
            if args.subtasks.len() > limits.plan.tasks_max {
                p.0.push(format!(
                    "subtasks must have at most {} entries",
                    limits.plan.tasks_max
                ));
            }
            for (index, entry) in args.subtasks.iter().take(limits.plan.tasks_max).enumerate() {
                p.reference(&format!("subtasks[{index}].subtask"), &entry.subtask);
                p.text(
                    &format!("subtasks[{index}].summary"),
                    &entry.summary,
                    text_max,
                );
            }
            if args.checks.len() > limits.plan.allowed_commands_max {
                p.0.push("checks has too many entries".to_owned());
            }
            for (index, check) in args
                .checks
                .iter()
                .take(limits.plan.allowed_commands_max)
                .enumerate()
            {
                p.reference(&format!("checks[{index}]"), check);
            }
            p.bounded("known_issues", &args.known_issues, text_max);
            p.text("recommendation", &args.recommendation, text_max);
        }
        ToolRequest::AskLeader(args) => {
            p.text("question", &args.question, text_max);
            p.optional_text("context", args.context.as_deref(), text_max);
        }
    }
    if p.0.is_empty() { Ok(()) } else { Err(p.0) }
}

// ----- Results -----

/// A successful result: one text block with the compact JSON, plus `structuredContent` (spec 4).
pub(crate) fn success_result(value: Value) -> CallToolResult {
    // `structuredContent` must be an object; every tool result is one, anything else is wrapped.
    let structured = match value {
        object @ Value::Object(_) => object,
        other => {
            let mut map = Map::new();
            map.insert("result".to_owned(), other);
            Value::Object(map)
        }
    };
    CallToolResult::structured(structured)
}

/// A refusal: `isError: true` with a message the model can act on.
pub(crate) fn error_result(message: &str) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(message)])
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn args(value: Value) -> Option<JsonObject> {
        value.as_object().cloned()
    }

    fn parse(role: CallerRole, name: &str, value: Value) -> Result<ToolRequest, CallError> {
        parse_call(role, name, args(value), &ArgLimits::default())
    }

    #[test]
    fn ask_user_takes_an_optional_suggestion_limited_like_other_free_text() {
        let ok = parse(
            CallerRole::Leader,
            "ask_user",
            json!({"question": "Which db?", "suggestion": "sqlite"}),
        )
        .expect("valid");
        assert!(
            matches!(&ok, ToolRequest::AskUser(a) if a.suggestion.as_deref() == Some("sqlite"))
        );
        let long = "x".repeat(TEXT_MAX + 1);
        let refused = parse(
            CallerRole::Leader,
            "ask_user",
            json!({"question": "Which db?", "suggestion": long}),
        );
        assert!(
            matches!(refused, Err(CallError::Invalid { message, .. }) if message.contains("suggestion"))
        );
    }

    #[test]
    fn the_leader_sees_the_nine_leader_tools_and_the_worker_only_ask_leader() {
        let leader: Vec<_> = tools_for(CallerRole::Leader)
            .into_iter()
            .map(|tool| tool.name.into_owned())
            .collect();
        assert_eq!(
            leader,
            [
                "get_status",
                "propose_plan",
                "ask_user",
                "answer_worker",
                "read_result",
                "accept_result",
                "cancel_worker",
                "run_checks",
                "submit_summary"
            ]
        );
        let worker = tools_for(CallerRole::Worker);
        assert_eq!(worker.len(), 1);
        assert_eq!(worker[0].name, "ask_leader");
    }

    #[test]
    fn every_input_schema_is_an_object_schema_with_its_required_fields() {
        for tool in tools_for(CallerRole::Leader)
            .into_iter()
            .chain(tools_for(CallerRole::Worker))
        {
            assert_eq!(tool.input_schema["type"], "object", "{}", tool.name);
        }
        let propose = tools_for(CallerRole::Leader)
            .into_iter()
            .find(|tool| tool.name == "propose_plan")
            .unwrap();
        assert_eq!(
            propose.input_schema["required"],
            json!(["rationale", "subtasks"])
        );
        let ask = &tools_for(CallerRole::Worker)[0];
        assert_eq!(ask.input_schema["required"], json!(["question"]));
    }

    #[test]
    fn a_summary_needs_one_of_the_three_verdicts() {
        let summary = |verdict: Value| {
            let mut args = json!({
                "subtasks": [{ "subtask": "s1", "summary": "done" }],
                "known_issues": "",
                "recommendation": "merge",
            });
            if !verdict.is_null() {
                args["verdict"] = verdict;
            }
            parse(CallerRole::Leader, "submit_summary", args)
        };
        for (text, verdict) in [
            ("ready", VerdictArg::Ready),
            ("ready_with_issues", VerdictArg::ReadyWithIssues),
            ("not_ready", VerdictArg::NotReady),
        ] {
            match summary(json!(text)) {
                Ok(ToolRequest::SubmitSummary(args)) => assert_eq!(args.verdict, verdict),
                other => panic!("{text}: {other:?}"),
            }
        }
        assert!(matches!(
            summary(Value::Null),
            Err(CallError::Invalid { .. })
        ));
        assert!(matches!(
            summary(json!("maybe")),
            Err(CallError::Invalid { .. })
        ));
        let schema = tools_for(CallerRole::Leader)
            .into_iter()
            .find(|tool| tool.name == "submit_summary")
            .unwrap()
            .input_schema;
        assert!(
            schema["required"]
                .as_array()
                .unwrap()
                .contains(&json!("verdict")),
            "{schema:?}"
        );
        let text = serde_json::Value::Object(schema.as_ref().clone()).to_string();
        assert!(text.contains("should not be applied as it is"), "{text}");
        assert!(text.contains("Briareu never merges"), "{text}");
        assert!(!text.contains("mergeable"), "{text}");
    }

    #[test]
    fn a_role_cannot_call_the_other_roles_tools() {
        let error = parse(
            CallerRole::Worker,
            "accept_result",
            json!({ "subtask": "s1" }),
        )
        .unwrap_err();
        assert!(matches!(error, CallError::WrongRole { .. }));
        assert!(error.message_for(CallerRole::Worker).contains("ask_leader"));
        let error =
            parse(CallerRole::Leader, "ask_leader", json!({ "question": "q" })).unwrap_err();
        assert!(matches!(error, CallError::WrongRole { .. }));
    }

    #[test]
    fn unknown_tools_list_the_available_ones() {
        let error = parse(CallerRole::Leader, "rm_rf", json!({})).unwrap_err();
        assert!(matches!(error, CallError::Unknown(_)));
        assert!(error.message_for(CallerRole::Leader).contains("get_status"));
    }

    #[test]
    fn valid_arguments_become_a_typed_request() {
        let request = parse(
            CallerRole::Leader,
            "propose_plan",
            json!({
                "rationale": "why",
                "subtasks": [{ "key": "a", "title": "A", "brief": "do A", "depends_on": [] },
                             { "key": "b", "title": "B", "brief": "do B", "depends_on": ["a"], "rerun": false }],
            }),
        )
        .unwrap();
        let ToolRequest::ProposePlan(plan) = &request else {
            panic!("wrong request: {request:?}");
        };
        assert_eq!(request.name(), "propose_plan");
        assert_eq!(plan.subtasks[1].depends_on, ["a"]);
        assert_eq!(plan.subtasks[0].provider, None);
        assert_eq!(
            parse(CallerRole::Leader, "get_status", json!({})).unwrap(),
            ToolRequest::GetStatus(GetStatusArgs {
                include_briefs: false
            })
        );
    }

    #[test]
    fn missing_calls_arguments_are_treated_as_an_empty_object() {
        let request = parse_call(
            CallerRole::Leader,
            "get_status",
            None,
            &ArgLimits::default(),
        );
        assert!(request.is_ok());
        let error = parse_call(
            CallerRole::Worker,
            "ask_leader",
            None,
            &ArgLimits::default(),
        )
        .unwrap_err();
        assert!(error.to_string().contains("question"), "{error}");
    }

    #[test]
    fn unknown_fields_wrong_types_and_missing_fields_are_reported() {
        for (tool, value) in [
            ("accept_result", json!({ "subtask": "s1", "force": true })),
            ("accept_result", json!({ "subtask": 3 })),
            ("accept_result", json!({})),
            ("run_checks", json!({ "commands": "npm test" })),
        ] {
            let error = parse(CallerRole::Leader, tool, value).unwrap_err();
            assert!(
                matches!(error, CallError::Invalid { .. }),
                "{tool}: {error}"
            );
        }
    }

    #[test]
    fn size_limits_report_every_field_at_once() {
        let limits = ArgLimits::default();
        let error = parse_call(
            CallerRole::Leader,
            "propose_plan",
            args(json!({
                "rationale": "x".repeat(10_001),
                "subtasks": [
                    { "key": "k".repeat(41), "title": " ", "brief": "ok" },
                    { "key": "b", "title": "t".repeat(limits.plan.title_max + 1), "brief": "ok" },
                ],
            })),
            &limits,
        )
        .unwrap_err();
        let message = error.to_string();
        for part in [
            "rationale must be at most 10000",
            "subtasks[0].key must be at most 40",
            "subtasks[0].title must not be empty",
            "subtasks[1].title must be at most 120",
        ] {
            assert!(message.contains(part), "{part} missing from {message}");
        }
    }

    #[test]
    fn free_text_is_bounded_and_blank_text_refused() {
        let at_limit = "x".repeat(TEXT_MAX);
        assert!(
            parse(
                CallerRole::Worker,
                "ask_leader",
                json!({ "question": at_limit })
            )
            .is_ok()
        );
        let over = "x".repeat(TEXT_MAX + 1);
        assert!(
            parse(
                CallerRole::Worker,
                "ask_leader",
                json!({ "question": over })
            )
            .is_err()
        );
        assert!(
            parse(
                CallerRole::Worker,
                "ask_leader",
                json!({ "question": "  " })
            )
            .is_err()
        );
        // Counted in characters, not bytes.
        let wide = "é".repeat(TEXT_MAX);
        assert!(
            parse(
                CallerRole::Worker,
                "ask_leader",
                json!({ "question": wide })
            )
            .is_ok()
        );
    }

    #[test]
    fn too_many_subtasks_and_commands_are_refused() {
        let limits = ArgLimits::default();
        let subtasks: Vec<Value> = (0..=limits.plan.tasks_max)
            .map(|i| json!({ "key": format!("k{i}"), "title": "t", "brief": "b" }))
            .collect();
        assert!(
            parse(
                CallerRole::Leader,
                "propose_plan",
                json!({ "rationale": "r", "subtasks": subtasks })
            )
            .is_err()
        );
        assert!(parse(CallerRole::Leader, "run_checks", json!({ "commands": [] })).is_err());
        let commands = vec!["npm test"; limits.plan.allowed_commands_max + 1];
        assert!(
            parse(
                CallerRole::Leader,
                "run_checks",
                json!({ "commands": commands })
            )
            .is_err()
        );
    }

    #[test]
    fn a_success_result_has_compact_json_text_and_structured_content() {
        let result = success_result(json!({ "merged": true, "commit": "abc" }));
        assert_eq!(result.is_error, Some(false));
        let structured = result.structured_content.clone().unwrap();
        assert_eq!(structured["commit"], "abc");
        let text = serde_json::to_value(&result.content[0]).unwrap();
        let body = text["text"].as_str().unwrap();
        assert!(
            !body.contains('\n') && !body.contains(": "),
            "not compact: {body}"
        );
        assert_eq!(serde_json::from_str::<Value>(body).unwrap(), structured);
    }

    #[test]
    fn a_refusal_is_an_error_result_with_the_message() {
        let result = error_result("not allowed");
        assert_eq!(result.is_error, Some(true));
        let text = serde_json::to_value(&result.content[0]).unwrap();
        assert_eq!(text["text"], "not allowed");
    }
}
