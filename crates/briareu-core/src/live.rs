//! Live state of one running worker (spec 4.3 step 7, 4.6, rule 13).
//!
//! [`LiveState`] reads the canonical events of each stdout line and returns a [`WorkerPatch`]
//! with only the columns that changed: model and session from `SessionStarted`, token usage,
//! the cost estimate, the last step and the denials. When `Completed` arrives, the provider's
//! totals replace the estimates and the `*_final` flags are set.
//!
//! A worker run can print several `result` lines (a `Monitor` call or any background task the
//! launch does not cover keeps the session going after the first). The totals of each are
//! cumulative, so the **last** one replaces the earlier ones: it decides the cost, the usage and
//! the classification of the run, and usage seen after a `result` is an estimate on top of it
//! until the next one. A run that loads the user's configuration ([`ConfigSource::Mine`]) takes
//! its final usage from the cumulative `session_usage` (`modelUsage`, subagents included) when
//! the result has one, an Isolated run from `usage`.
//!
//! A leader process is different: it lives across many turns and its `result` lines carry
//! session totals. [`LiveState::session`] keeps those as base totals (never summed across
//! results or runs: the provider's totals are cumulative) and adds a live estimate for the turn
//! in progress; the `*_final` flags are true only between turns (spec 2, `live.rs`).
//!
//! The store drops the patch of a line that produced no events, so the runner only asks for a
//! patch when the adapter yielded events; [`LiveState::apply`] on an empty slice returns an
//! empty patch anyway.

use std::collections::HashMap;

use serde_json::Value;

use crate::adapter::ConfigSource;
use crate::event::{
    AgentEvent, ErrorCategory, LoadedConfig, PermissionDenial, RunResult, TokenUsage,
};
use crate::log::LastStep;
use crate::pricing::{self, PriceTable};
use crate::store::rows::WorkerPatch;

/// Longest text kept in a [`LastStep`], in characters.
pub(crate) const LAST_STEP_MAX_CHARS: usize = 200;

/// Tool input fields that name what the tool works on, most telling first.
const TARGET_FIELDS: [&str; 8] = [
    "file_path",
    "path",
    "notebook_path",
    "pattern",
    "url",
    "query",
    "command",
    "description",
];

/// What the worker row shows, as far as the stream told us.
#[derive(Debug, Clone, PartialEq)]
struct View {
    usage: TokenUsage,
    cost_usd: Option<f64>,
    session_id: Option<String>,
    denials: Vec<PermissionDenial>,
    usage_final: bool,
    cost_final: bool,
}

/// Session totals a resumed leader run starts from: what the row already holds.
///
/// The provider's totals of a resumed session include the earlier runs, so these are only the
/// base the live estimate of the first turn is added to; the first `result` replaces them.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct SessionTotals {
    pub(crate) usage: TokenUsage,
    pub(crate) cost_usd: Option<f64>,
}

/// What a leader session knows between turns (see [`LiveState::session`]).
#[derive(Debug)]
struct Session {
    /// Totals after the latest `result` (or the resumed run's starting point).
    usage: TokenUsage,
    /// `usage` came from the provider's session totals, not from summing per-result usage.
    usage_exact: bool,
    cost_usd: Option<f64>,
    /// `cost_usd` is the provider's `total_cost_usd`.
    cost_exact: bool,
    /// A turn is running: the first one from the spawn, later ones from the line the runner
    /// writes. Between turns the totals are final.
    in_turn: bool,
    /// Denials before this index were settled by an earlier `result`.
    denials_settled: usize,
}

/// Per-worker state turning events into row patches.
#[derive(Debug)]
pub(crate) struct LiveState {
    prices: &'static PriceTable,
    /// The model the cost is priced with: the requested one until `SessionStarted` names it.
    model: Option<String>,
    session_id: Option<String>,
    session_started: bool,
    /// The provider reported an authentication failure (not logged in).
    auth_failed: bool,
    /// The newest usage of each model call, by message id. Claude repeats the usage of one call
    /// while it streams, each time with larger numbers, so the calls are summed, not the lines.
    usage_by_message: HashMap<String, TokenUsage>,
    /// Usage events without a message id; each counts as a call of its own.
    usage_unidentified: TokenUsage,
    denials: Vec<PermissionDenial>,
    completed: Option<RunResult>,
    /// `Some` for a leader (multi-turn) session.
    session: Option<Session>,
    /// The run loads the user's configuration: its final usage is the result's `session_usage`.
    mine: bool,
    /// The newest `ConfigLoaded` report.
    loaded: Option<LoadedConfig>,
    sent: Sent,
}

/// What the previous patches already told the store.
#[derive(Debug, Default)]
struct Sent {
    model: Option<String>,
    view: Option<View>,
    last_step: Option<LastStep>,
    loaded: Option<LoadedConfig>,
}

impl LiveState {
    /// A fresh state. `requested_model` is only used for pricing until the CLI reports its own.
    pub(crate) fn new(requested_model: Option<String>) -> Self {
        Self::with_prices(requested_model, pricing::DEFAULT_PRICES)
    }

    /// [`LiveState::new`] with an explicit price table.
    pub(crate) fn with_prices(
        requested_model: Option<String>,
        prices: &'static PriceTable,
    ) -> Self {
        Self {
            prices,
            model: requested_model,
            session_id: None,
            session_started: false,
            auth_failed: false,
            usage_by_message: HashMap::new(),
            usage_unidentified: TokenUsage::default(),
            denials: Vec::new(),
            completed: None,
            session: None,
            mine: false,
            loaded: None,
            sent: Sent::default(),
        }
    }

    /// Which configuration the run loads decides where the final usage of a worker comes from
    /// (see the module docs).
    #[must_use]
    pub(crate) fn with_config_source(mut self, source: ConfigSource) -> Self {
        self.mine = source == ConfigSource::Mine;
        self
    }

    /// The usage a `result` stands for: the cumulative `session_usage` for a Mine run, else its
    /// own `usage`.
    fn final_usage(&self, result: &RunResult) -> TokenUsage {
        if self.mine {
            result.session_usage.unwrap_or(result.usage)
        } else {
            result.usage
        }
    }

    /// A state for a leader session. `prior` is what the row holds when the run resumes an
    /// earlier session. The first turn is in progress from the start.
    pub(crate) fn session(requested_model: Option<String>, prior: Option<SessionTotals>) -> Self {
        Self::session_with_prices(requested_model, prior, pricing::DEFAULT_PRICES)
    }

    /// [`LiveState::session`] with an explicit price table.
    pub(crate) fn session_with_prices(
        requested_model: Option<String>,
        prior: Option<SessionTotals>,
        prices: &'static PriceTable,
    ) -> Self {
        let prior = prior.unwrap_or_default();
        let mut live = Self::with_prices(requested_model, prices);
        live.session = Some(Session {
            usage: prior.usage,
            usage_exact: false,
            cost_usd: prior.cost_usd,
            cost_exact: false,
            in_turn: true,
            denials_settled: 0,
        });
        live
    }

    /// A new turn starts (the runner wrote a line to an idle leader): the totals are estimates
    /// again until its `result`. Returns the row columns that change; empty when a turn was
    /// already in progress or this is not a session.
    pub(crate) fn begin_turn(&mut self) -> WorkerPatch {
        match self.session.as_mut() {
            Some(session) if !session.in_turn => session.in_turn = true,
            _ => return WorkerPatch::default(),
        }
        self.patch_for_view(None)
    }

    /// Whether a `SessionStarted` event was seen.
    #[cfg(test)]
    pub(crate) fn session_started(&self) -> bool {
        self.session_started
    }

    /// Whether the agent got a working session: it started one and the provider did not report
    /// an authentication failure. A failure without one suggests the CLI needs a login.
    pub(crate) fn session_usable(&self) -> bool {
        self.session_started && !self.auth_failed
    }

    /// The provider's final result, once a `Completed` event was seen.
    pub(crate) fn completed(&self) -> Option<&RunResult> {
        self.completed.as_ref()
    }

    /// Takes in the events of one line and returns what changed since the last call.
    pub(crate) fn apply(&mut self, events: &[AgentEvent]) -> WorkerPatch {
        let mut step = None;
        for event in events {
            match event {
                AgentEvent::SessionStarted {
                    session_id, model, ..
                } => {
                    self.session_started = true;
                    if let Some(session) = self.session.as_mut() {
                        // Every turn of a multi-turn run opens with its own `init` line.
                        session.in_turn = true;
                    }
                    self.session_id = Some(session_id.clone());
                    if model.is_some() {
                        self.model.clone_from(model);
                    }
                }
                AgentEvent::Usage { message_id, usage } => self.record_usage(message_id, *usage),
                AgentEvent::PermissionDenied {
                    call_id,
                    tool,
                    summary,
                } => self.denials.push(PermissionDenial {
                    call_id: call_id.clone(),
                    tool: tool.clone(),
                    summary: summary.clone(),
                    // The live signal carries no input; the final list has it.
                    input: Value::Null,
                }),
                AgentEvent::Completed(result) => self.complete(result),
                AgentEvent::Message { .. }
                | AgentEvent::Command { .. }
                | AgentEvent::ToolCall { .. } => step = last_step_of(event).or(step),
                AgentEvent::Error { category, .. } => {
                    self.auth_failed |= *category == ErrorCategory::Authentication;
                }
                // The subagent tags are wired by the frontend tasks; the row has no column.
                AgentEvent::ToolResult { .. }
                | AgentEvent::FileChanged { .. }
                | AgentEvent::Subagent { .. } => {}
                // A later report of the same run replaces the earlier one.
                AgentEvent::ConfigLoaded { config } => self.loaded = Some(config.clone()),
            }
        }

        self.patch_for_view(step)
    }

    /// The columns of the current view that differ from what the previous patches told the
    /// store.
    fn patch_for_view(&mut self, step: Option<LastStep>) -> WorkerPatch {
        let mut patch = WorkerPatch::default();
        if self.model != self.sent.model {
            patch.model.clone_from(&self.model);
            self.sent.model.clone_from(&self.model);
        }
        if self.loaded != self.sent.loaded {
            patch.loaded.clone_from(&self.loaded);
            self.sent.loaded.clone_from(&self.loaded);
        }
        let view = self.view();
        let before = self.sent.view.as_ref();
        if before.is_none_or(|before| before.usage != view.usage) {
            patch.usage = Some(view.usage);
        }
        if let Some(cost) = view.cost_usd
            && before.is_none_or(|before| before.cost_usd != view.cost_usd)
        {
            patch.cost_usd = Some(cost);
        }
        if view.session_id.is_some() && before.is_none_or(|b| b.session_id != view.session_id) {
            patch.session_id.clone_from(&view.session_id);
        }
        if before.is_none_or(|before| before.denials != view.denials) {
            patch.denials = Some(view.denials.clone());
        }
        // The flags only ever go back to false in a session, when a new turn begins.
        if view.usage_final != before.is_some_and(|before| before.usage_final) {
            patch.usage_final = Some(view.usage_final);
        }
        if view.cost_final != before.is_some_and(|before| before.cost_final) {
            patch.cost_final = Some(view.cost_final);
        }
        if let Some(step) = step
            && self.sent.last_step.as_ref() != Some(&step)
        {
            self.sent.last_step = Some(step.clone());
            patch.last_step = Some(step);
        }
        // Nothing the store does not already hold is worth a column write: a first patch that
        // only repeats the all-zero defaults is dropped.
        if patch.usage == Some(TokenUsage::default()) && self.sent.view.is_none() {
            patch.usage = None;
        }
        if patch.denials.as_ref().is_some_and(Vec::is_empty) && self.sent.view.is_none() {
            patch.denials = None;
        }
        self.sent.view = Some(view);
        patch
    }

    /// The row columns the provider's final result decides, or an empty patch when no
    /// `Completed` was seen (the estimates then stay, still labeled as estimates). Applied again
    /// with the final transition so the last row always holds the provider's totals.
    pub(crate) fn final_patch(&self) -> WorkerPatch {
        if self.completed.is_none() && self.session.is_none() {
            return WorkerPatch::default();
        }
        let view = self.view();
        WorkerPatch {
            usage: Some(view.usage),
            usage_final: Some(view.usage_final),
            cost_usd: view.cost_usd,
            cost_final: Some(view.cost_final),
            session_id: view.session_id,
            denials: Some(view.denials),
            ..WorkerPatch::default()
        }
    }

    /// A `result` line. For a one-shot run it ends the run; for a session it settles the turn:
    /// the totals become the new base and the per-message estimates start over.
    fn complete(&mut self, result: &RunResult) {
        self.completed = Some(result.clone());
        // The result's totals are cumulative: what was estimated before it is inside them, and
        // what comes after starts a new estimate.
        self.usage_by_message.clear();
        self.usage_unidentified = TokenUsage::default();
        let Some(session) = self.session.as_mut() else {
            return;
        };
        match result.session_usage {
            Some(total) => {
                session.usage = total;
                session.usage_exact = true;
            }
            // The provider reports no session totals: the turns add up, and the sum stays an
            // estimate (it is only as good as the per-result numbers).
            None => {
                session.usage = add_usage(session.usage, result.usage);
                session.usage_exact = false;
            }
        }
        // `total_cost_usd` is cumulative: the latest one is the session total, never a part.
        session.cost_usd = result.cost_usd;
        session.cost_exact = result.cost_usd.is_some();
        session.in_turn = false;
        // The result lists this turn's denials with their input; the live ones were only hints.
        self.denials.truncate(session.denials_settled);
        self.denials
            .extend(result.permission_denials.iter().cloned());
        session.denials_settled = self.denials.len();
    }

    fn record_usage(&mut self, message_id: &Option<String>, usage: TokenUsage) {
        if let Some(session) = self.session.as_mut() {
            session.in_turn = true;
        }
        match message_id {
            Some(id) => {
                self.usage_by_message.insert(id.clone(), usage);
            }
            None => {
                let total = &mut self.usage_unidentified;
                total.input += usage.input;
                total.output += usage.output;
                total.cache_read += usage.cache_read;
                total.cache_write += usage.cache_write;
            }
        }
    }

    fn summed_usage(&self) -> TokenUsage {
        self.usage_by_message
            .values()
            .fold(self.usage_unidentified, |total, usage| TokenUsage {
                input: total.input + usage.input,
                output: total.output + usage.output,
                cache_read: total.cache_read + usage.cache_read,
                cache_write: total.cache_write + usage.cache_write,
            })
    }

    fn estimate(&self, usage: &TokenUsage) -> Option<f64> {
        let model = self.model.as_deref()?;
        pricing::estimate_with(self.prices, model, usage)
    }

    fn session_view(&self, session: &Session) -> View {
        // Empty between turns, so the base totals show unchanged.
        let turn = self.summed_usage();
        let usage = add_usage(session.usage, turn);
        let cost_usd = match session.cost_usd {
            Some(base) if turn == TokenUsage::default() => Some(base),
            Some(base) => Some(base + self.estimate(&turn).unwrap_or(0.0)),
            None => self.estimate(&usage),
        };
        let between_turns = !session.in_turn;
        View {
            usage,
            cost_usd,
            session_id: self
                .completed
                .as_ref()
                .and_then(|result| result.session_id.clone())
                .or_else(|| self.session_id.clone()),
            denials: self.denials.clone(),
            usage_final: between_turns && session.usage_exact,
            cost_final: between_turns && session.cost_exact,
        }
    }

    fn view(&self) -> View {
        if let Some(session) = &self.session {
            return self.session_view(session);
        }
        match &self.completed {
            Some(result) => {
                let base = self.final_usage(result);
                // Model calls after the last `result` (a background task kept the run going):
                // an estimate on top of its totals until the next `result` replaces them.
                let after = self.summed_usage();
                let later = after != TokenUsage::default();
                let usage = add_usage(base, after);
                // The provider's cost when it reports one; otherwise the estimate from the
                // final usage, which stays labeled as an estimate.
                let cost_usd = match result.cost_usd {
                    Some(cost) if later => Some(cost + self.estimate(&after).unwrap_or(0.0)),
                    Some(cost) => Some(cost),
                    None => self.estimate(&usage),
                };
                View {
                    usage,
                    cost_usd,
                    session_id: result
                        .session_id
                        .clone()
                        .or_else(|| self.session_id.clone()),
                    denials: result.permission_denials.clone(),
                    usage_final: !later,
                    cost_final: result.cost_usd.is_some() && !later,
                }
            }
            None => {
                let usage = self.summed_usage();
                View {
                    usage,
                    cost_usd: self.estimate(&usage),
                    session_id: self.session_id.clone(),
                    denials: self.denials.clone(),
                    usage_final: false,
                    cost_final: false,
                }
            }
        }
    }
}

/// The board-card step an event stands for, if it is one.
fn add_usage(a: TokenUsage, b: TokenUsage) -> TokenUsage {
    TokenUsage {
        input: a.input + b.input,
        output: a.output + b.output,
        cache_read: a.cache_read + b.cache_read,
        cache_write: a.cache_write + b.cache_write,
    }
}

fn last_step_of(event: &AgentEvent) -> Option<LastStep> {
    match event {
        AgentEvent::Message { text, .. } => Some(LastStep::Message {
            text: cut(text, LAST_STEP_MAX_CHARS),
        }),
        AgentEvent::Command { command, .. } => Some(LastStep::Command {
            command: cut(command, LAST_STEP_MAX_CHARS),
        }),
        AgentEvent::ToolCall { tool, input, .. } => Some(LastStep::ToolCall {
            tool: cut(tool, LAST_STEP_MAX_CHARS),
            target: cut(&tool_target(input), LAST_STEP_MAX_CHARS),
        }),
        _ => None,
    }
}

/// What a tool call works on: the first of [`TARGET_FIELDS`] that holds a string, else empty.
fn tool_target(input: &Value) -> String {
    TARGET_FIELDS
        .iter()
        .find_map(|field| input.get(field).and_then(Value::as_str))
        .unwrap_or_default()
        .to_owned()
}

/// The first `max` characters of `text`.
fn cut(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((end, _)) => text[..end].to_owned(),
        None => text.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::adapter::AgentAdapter;
    use crate::adapter::claude_code::ClaudeCodeAdapter;
    use crate::pricing::ModelPrice;
    use crate::support::fake_agent::claude_fixture;

    const PRICES: &PriceTable = &[(
        "claude-test",
        ModelPrice {
            input: 1.0,
            output: 2.0,
            cache_read: 0.5,
            cache_write: 4.0,
        },
    )];

    fn usage(input: u64, output: u64) -> TokenUsage {
        TokenUsage {
            input,
            output,
            cache_read: 0,
            cache_write: 0,
        }
    }

    fn usage_event(id: Option<&str>, usage: TokenUsage) -> AgentEvent {
        AgentEvent::Usage {
            message_id: id.map(str::to_owned),
            usage,
        }
    }

    fn started(model: Option<&str>) -> AgentEvent {
        AgentEvent::SessionStarted {
            session_id: "s1".into(),
            model: model.map(str::to_owned),
            tools: Vec::new(),
            cli_version: None,
        }
    }

    fn result(cost: Option<f64>) -> RunResult {
        RunResult {
            is_error: false,
            text: Some("done".into()),
            session_id: Some("s-final".into()),
            cost_usd: cost,
            usage: usage(100, 50),
            num_turns: Some(1),
            duration_ms: Some(10),
            permission_denials: vec![PermissionDenial {
                call_id: Some("t1".into()),
                tool: "Bash".into(),
                summary: "perl -e 1".into(),
                input: json!({ "command": "perl -e 1" }),
            }],
            session_usage: None,
        }
    }

    #[test]
    fn session_started_sets_model_and_session() {
        let mut live = LiveState::new(Some("haiku".into()));

        let patch = live.apply(&[started(Some("claude-haiku-5-5"))]);

        assert_eq!(patch.model.as_deref(), Some("claude-haiku-5-5"));
        assert_eq!(patch.session_id.as_deref(), Some("s1"));
        assert_eq!(patch.usage, None);
        assert!(live.session_started());
    }

    fn loaded(skill: &str) -> LoadedConfig {
        LoadedConfig {
            skills: vec![skill.into()],
            ..LoadedConfig::default()
        }
    }

    #[test]
    fn config_loaded_patches_loaded_and_a_newer_report_replaces_it() {
        let mut live = LiveState::new(None);
        let report = |config: &LoadedConfig| AgentEvent::ConfigLoaded {
            config: config.clone(),
        };

        let first = live.apply(&[started(None), report(&loaded("pdf"))]);
        assert_eq!(first.loaded, Some(loaded("pdf")));

        // The same report again tells the store nothing new.
        assert_eq!(live.apply(&[report(&loaded("pdf"))]).loaded, None);

        // A newer one replaces the whole value, also when it is empty.
        let second = live.apply(&[report(&loaded("xlsx"))]);
        assert_eq!(second.loaded, Some(loaded("xlsx")));
        let empty = live.apply(&[report(&LoadedConfig::default())]);
        assert_eq!(empty.loaded, Some(LoadedConfig::default()));
    }

    #[test]
    fn only_what_changed_is_in_the_patch() {
        let mut live = LiveState::with_prices(None, PRICES);

        let first = live.apply(&[
            started(Some("claude-test")),
            usage_event(Some("m1"), usage(10, 1)),
        ]);
        let again = live.apply(&[usage_event(Some("m1"), usage(10, 1))]);
        let grown = live.apply(&[usage_event(Some("m1"), usage(10, 5))]);

        assert_eq!(first.usage, Some(usage(10, 1)));
        assert!(first.cost_usd.is_some());
        assert!(again.is_empty(), "{again:?}");
        assert_eq!(grown.usage, Some(usage(10, 5)));
        assert_eq!(grown.model, None);
        assert_eq!(grown.session_id, None);
    }

    #[test]
    fn the_latest_usage_per_message_is_summed() {
        let mut live = LiveState::new(None);

        live.apply(&[usage_event(Some("m1"), usage(2, 1))]);
        live.apply(&[usage_event(Some("m1"), usage(2, 16))]);
        live.apply(&[usage_event(Some("m2"), usage(3, 4))]);
        let patch = live.apply(&[usage_event(Some("m2"), usage(3, 9))]);

        assert_eq!(patch.usage, Some(usage(5, 25)));
    }

    #[test]
    fn usage_without_a_message_id_counts_each_time() {
        let mut live = LiveState::new(None);

        live.apply(&[usage_event(None, usage(1, 1))]);
        let patch = live.apply(&[usage_event(None, usage(1, 1))]);

        assert_eq!(patch.usage, Some(usage(2, 2)));
    }

    #[test]
    fn the_cost_estimate_follows_the_model_in_the_table() {
        let mut live = LiveState::with_prices(None, PRICES);
        let events = [usage_event(
            Some("m1"),
            TokenUsage {
                input: 1_000_000,
                output: 1_000_000,
                cache_read: 2_000_000,
                cache_write: 1_000_000,
            },
        )];

        let unknown = live.apply(&events);
        let known = live.apply(&[started(Some("claude-test"))]);

        assert_eq!(unknown.cost_usd, None);
        // 1 + 2 + 2 x 0.5 + 4
        assert_eq!(known.cost_usd, Some(8.0));
    }

    #[test]
    fn an_authentication_error_makes_the_session_unusable() {
        let mut live = LiveState::new(None);
        live.apply(&[AgentEvent::SessionStarted {
            session_id: "s1".into(),
            model: Some("claude-haiku-5-5".into()),
            tools: Vec::new(),
            cli_version: None,
        }]);
        assert!(live.session_usable());

        live.apply(&[AgentEvent::Error {
            message: "Not logged in".into(),
            category: ErrorCategory::Authentication,
        }]);
        assert!(live.session_started());
        assert!(!live.session_usable());

        let mut other = LiveState::new(None);
        other.apply(&[AgentEvent::SessionStarted {
            session_id: "s2".into(),
            model: None,
            tools: Vec::new(),
            cli_version: None,
        }]);
        other.apply(&[AgentEvent::Error {
            message: "overloaded".into(),
            category: ErrorCategory::Other,
        }]);
        assert!(other.session_usable(), "only authentication errors count");
    }

    #[test]
    fn a_model_missing_from_the_default_table_gives_no_estimate() {
        let mut live = LiveState::new(Some("claude-test".into()));

        let patch = live.apply(&[usage_event(Some("m1"), usage(5, 5))]);

        assert_eq!(patch.usage, Some(usage(5, 5)));
        assert_eq!(patch.cost_usd, None);
    }

    #[test]
    fn last_step_is_the_newest_message_command_or_tool_call() {
        let mut live = LiveState::new(None);

        let message = live.apply(&[AgentEvent::Message {
            parent_call_id: None,
            text: "hello".into(),
        }]);
        let command = live.apply(&[AgentEvent::Command {
            parent_call_id: None,
            call_id: "c".into(),
            command: "cargo test".into(),
        }]);
        let tool = live.apply(&[AgentEvent::ToolCall {
            parent_call_id: None,
            call_id: "t".into(),
            tool: "Write".into(),
            input: json!({ "file_path": "src/a.rs", "content": "x" }),
        }]);

        assert_eq!(
            message.last_step,
            Some(LastStep::Message {
                text: "hello".into()
            })
        );
        assert_eq!(
            command.last_step,
            Some(LastStep::Command {
                command: "cargo test".into()
            })
        );
        assert_eq!(
            tool.last_step,
            Some(LastStep::ToolCall {
                tool: "Write".into(),
                target: "src/a.rs".into()
            })
        );
    }

    #[test]
    fn the_last_event_of_a_line_wins_and_results_are_not_steps() {
        let mut live = LiveState::new(None);

        let patch = live.apply(&[
            AgentEvent::Message {
                parent_call_id: None,
                text: "first".into(),
            },
            AgentEvent::ToolResult {
                parent_call_id: None,
                call_id: "t".into(),
                is_error: false,
                output: "ok".into(),
            },
            AgentEvent::Message {
                parent_call_id: None,
                text: "second".into(),
            },
        ]);
        let result_only = live.apply(&[AgentEvent::ToolResult {
            parent_call_id: None,
            call_id: "t".into(),
            is_error: false,
            output: "ok".into(),
        }]);

        assert_eq!(
            patch.last_step,
            Some(LastStep::Message {
                text: "second".into()
            })
        );
        assert!(result_only.is_empty());
    }

    #[test]
    fn tool_targets_fall_back_through_known_fields() {
        let target = |input: Value| {
            let mut live = LiveState::new(None);
            let patch = live.apply(&[AgentEvent::ToolCall {
                parent_call_id: None,
                call_id: "t".into(),
                tool: "Tool".into(),
                input,
            }]);
            match patch.last_step {
                Some(LastStep::ToolCall { target, .. }) => target,
                other => panic!("not a tool call step: {other:?}"),
            }
        };

        assert_eq!(target(json!({ "pattern": "TODO", "path": "src" })), "src");
        assert_eq!(target(json!({ "pattern": "TODO" })), "TODO");
        assert_eq!(
            target(json!({ "file_path": 5, "url": "https://x" })),
            "https://x"
        );
        assert_eq!(target(json!({ "other": "x" })), "");
        assert_eq!(target(Value::Null), "");
    }

    #[test]
    fn step_text_is_cut_to_200_characters_not_bytes() {
        let mut live = LiveState::new(None);
        let long = "é".repeat(300);
        let exact = "x".repeat(200);

        let cut_message = live.apply(&[AgentEvent::Message {
            parent_call_id: None,
            text: long,
        }]);
        let kept = live.apply(&[AgentEvent::Command {
            parent_call_id: None,
            call_id: "c".into(),
            command: exact.clone(),
        }]);
        let cut_target = live.apply(&[AgentEvent::ToolCall {
            parent_call_id: None,
            call_id: "t".into(),
            tool: "Read".into(),
            input: json!({ "file_path": "p".repeat(500) }),
        }]);

        assert_eq!(
            cut_message.last_step,
            Some(LastStep::Message {
                text: "é".repeat(200)
            })
        );
        assert_eq!(kept.last_step, Some(LastStep::Command { command: exact }));
        assert_eq!(
            cut_target.last_step,
            Some(LastStep::ToolCall {
                tool: "Read".into(),
                target: "p".repeat(200)
            })
        );
    }

    #[test]
    fn denials_are_appended_with_a_null_input() {
        let mut live = LiveState::new(None);
        let denied = |summary: &str| AgentEvent::PermissionDenied {
            call_id: Some("t".into()),
            tool: "Bash".into(),
            summary: summary.into(),
        };

        live.apply(&[denied("perl -e 1")]);
        let patch = live.apply(&[denied("ruby -e 1")]);

        let denials = patch.denials.expect("denials changed");
        assert_eq!(denials.len(), 2);
        assert_eq!(denials[0].summary, "perl -e 1");
        assert_eq!(denials[1].summary, "ruby -e 1");
        assert!(denials.iter().all(|denial| denial.input.is_null()));
    }

    #[test]
    fn completed_replaces_the_estimates_with_the_providers_totals() {
        let mut live = LiveState::with_prices(None, PRICES);
        live.apply(&[
            started(Some("claude-test")),
            usage_event(Some("m1"), usage(7, 7)),
            AgentEvent::PermissionDenied {
                call_id: None,
                tool: "Bash".into(),
                summary: "live".into(),
            },
        ]);

        let patch = live.apply(&[AgentEvent::Completed(result(Some(0.25)))]);

        assert_eq!(patch.usage, Some(usage(100, 50)));
        assert_eq!(patch.usage_final, Some(true));
        assert_eq!(patch.cost_usd, Some(0.25));
        assert_eq!(patch.cost_final, Some(true));
        assert_eq!(patch.session_id.as_deref(), Some("s-final"));
        let denials = patch.denials.expect("denials replaced");
        assert_eq!(denials.len(), 1);
        assert_eq!(denials[0].input, json!({ "command": "perl -e 1" }));
        assert!(live.completed().is_some());
        assert_eq!(live.final_patch().usage, Some(usage(100, 50)));
        // A line after the result (a background task kept the run going) is an estimate on top of
        // the totals, never a step back from them.
        let late = live.apply(&[usage_event(Some("m9"), usage(1, 1))]);
        assert_eq!(late.usage, Some(usage(101, 51)));
        assert_eq!(late.usage_final, Some(false));
        assert_eq!(late.cost_final, Some(false));
    }

    fn cumulative(cost: f64, usage_now: TokenUsage, session: Option<TokenUsage>) -> RunResult {
        RunResult {
            cost_usd: Some(cost),
            usage: usage_now,
            session_usage: session,
            permission_denials: Vec::new(),
            ..result(Some(cost))
        }
    }

    #[test]
    fn the_last_of_several_results_replaces_the_earlier_one() {
        let mut live = LiveState::with_prices(None, PRICES);
        live.apply(&[started(Some("claude-test"))]);
        live.apply(&[AgentEvent::Completed(cumulative(0.10, usage(10, 5), None))]);

        let patch = live.apply(&[AgentEvent::Completed(cumulative(0.30, usage(40, 20), None))]);

        assert_eq!(patch.usage, Some(usage(40, 20)));
        assert_eq!(patch.cost_usd, Some(0.30));
        assert_eq!(live.completed().and_then(|r| r.cost_usd), Some(0.30));
        let last = live.final_patch();
        assert_eq!(last.usage, Some(usage(40, 20)));
        assert_eq!(last.usage_final, Some(true));
        assert_eq!(last.cost_final, Some(true));
    }

    #[test]
    fn usage_after_a_result_is_an_estimate_until_the_next_result() {
        let mut live = LiveState::with_prices(None, PRICES);
        live.apply(&[started(Some("claude-test"))]);
        live.apply(&[AgentEvent::Completed(cumulative(0.10, usage(10, 5), None))]);

        let after = live.apply(&[usage_event(Some("m2"), usage(1_000_000, 0))]);

        assert_eq!(after.usage, Some(usage(1_000_010, 5)));
        assert_eq!(after.usage_final, Some(false));
        assert_eq!(after.cost_final, Some(false));
        // The result's cost plus the estimate of the new call (1.0 USD per million input).
        assert_eq!(after.cost_usd, Some(1.10));
        let settled = live.apply(&[AgentEvent::Completed(cumulative(
            1.20,
            usage(1_000_020, 9),
            None,
        ))]);
        assert_eq!(settled.usage, Some(usage(1_000_020, 9)));
        assert_eq!(settled.usage_final, Some(true));
        assert_eq!(settled.cost_usd, Some(1.20));
        assert_eq!(settled.cost_final, Some(true));
    }

    #[test]
    fn a_mine_run_takes_its_final_usage_from_the_session_usage_and_an_isolated_run_from_usage() {
        let with_session =
            || AgentEvent::Completed(cumulative(0.5, usage(10, 5), Some(usage(300, 90))));
        let mut mine = LiveState::with_prices(None, PRICES).with_config_source(ConfigSource::Mine);
        let mut isolated =
            LiveState::with_prices(None, PRICES).with_config_source(ConfigSource::Isolated);

        let mine_patch = mine.apply(&[with_session()]);
        let isolated_patch = isolated.apply(&[with_session()]);

        assert_eq!(mine_patch.usage, Some(usage(300, 90)));
        assert_eq!(mine.final_patch().usage, Some(usage(300, 90)));
        assert_eq!(isolated_patch.usage, Some(usage(10, 5)));
        assert_eq!(isolated.final_patch().usage, Some(usage(10, 5)));
        // Without a `session_usage` a Mine run falls back to the result's `usage`.
        let mut bare = LiveState::with_prices(None, PRICES).with_config_source(ConfigSource::Mine);
        let patch = bare.apply(&[AgentEvent::Completed(cumulative(0.5, usage(10, 5), None))]);
        assert_eq!(patch.usage, Some(usage(10, 5)));
    }

    #[test]
    fn the_estimate_after_a_mine_result_starts_from_its_session_usage() {
        let mut live = LiveState::with_prices(None, PRICES).with_config_source(ConfigSource::Mine);
        live.apply(&[started(Some("claude-test"))]);
        live.apply(&[AgentEvent::Completed(cumulative(
            0.5,
            usage(10, 5),
            Some(usage(300, 90)),
        ))]);

        let after = live.apply(&[usage_event(Some("m3"), usage(7, 1))]);

        assert_eq!(after.usage, Some(usage(307, 91)));
        assert_eq!(after.usage_final, Some(false));
    }

    #[test]
    fn a_result_without_cost_keeps_an_estimate_flagged_as_one() {
        let mut live = LiveState::with_prices(None, PRICES);
        live.apply(&[started(Some("claude-test"))]);

        let patch = live.apply(&[AgentEvent::Completed(result(None))]);

        assert_eq!(patch.usage_final, Some(true));
        // 100 x 1.0 + 50 x 2.0 per million.
        assert_eq!(patch.cost_usd, Some(200.0 / 1e6));
        assert_eq!(patch.cost_final, None);
        assert_eq!(live.final_patch().cost_final, Some(false));
    }

    #[test]
    fn without_a_result_there_is_no_final_patch() {
        let mut live = LiveState::new(None);
        live.apply(&[usage_event(Some("m1"), usage(1, 1))]);

        assert!(live.final_patch().is_empty());
        assert!(live.completed().is_none());
    }

    #[test]
    fn no_events_no_patch() {
        let mut live = LiveState::new(None);

        assert!(live.apply(&[]).is_empty());
    }

    // --- session mode (a leader process across turns) -----------------------------------------

    /// A `result` line of turn `n` of a session: cumulative cost, and cumulative tokens when
    /// `session` is given. `usage` is the turn's own usage.
    fn turn_result(cost: Option<f64>, session: Option<TokenUsage>) -> RunResult {
        RunResult {
            usage: usage(10, 5),
            session_usage: session,
            permission_denials: Vec::new(),
            ..result(cost)
        }
    }

    fn completed(cost: Option<f64>, session: Option<TokenUsage>) -> AgentEvent {
        AgentEvent::Completed(turn_result(cost, session))
    }

    #[test]
    fn a_session_shows_the_latest_totals_never_a_sum() {
        let mut live = LiveState::session_with_prices(None, None, PRICES);
        live.apply(&[started(Some("claude-test"))]);

        let first = live.apply(&[completed(Some(0.10), Some(usage(100, 10)))]);
        live.begin_turn();
        live.apply(&[started(None)]);
        let second = live.apply(&[completed(Some(0.25), Some(usage(250, 30)))]);
        live.begin_turn();
        let third = live.apply(&[completed(Some(0.30), Some(usage(300, 40)))]);

        assert_eq!(first.cost_usd, Some(0.10));
        assert_eq!(second.cost_usd, Some(0.25));
        assert_eq!(second.usage, Some(usage(250, 30)));
        assert_eq!(third.cost_usd, Some(0.30));
        assert_eq!(third.usage, Some(usage(300, 40)));
        assert_eq!(live.final_patch().cost_usd, Some(0.30));
    }

    #[test]
    fn a_resumed_session_replaces_the_prior_totals_instead_of_adding_to_them() {
        let prior = SessionTotals {
            usage: usage(1_000, 100),
            cost_usd: Some(0.50),
        };
        let mut live = LiveState::session_with_prices(None, Some(prior), PRICES);

        // The first turn of the resumed run shows the prior totals plus its own estimate.
        let live_turn = live.apply(&[
            started(Some("claude-test")),
            usage_event(Some("m1"), usage(10, 5)),
        ]);
        // The provider's total already includes the earlier runs.
        let done = live.apply(&[completed(Some(0.60), Some(usage(1_020, 110)))]);

        assert_eq!(live_turn.usage, Some(usage(1_010, 105)));
        let estimate = live_turn.cost_usd.expect("a live cost");
        assert!((estimate - (0.50 + 20.0 / 1e6)).abs() < 1e-12, "{estimate}");
        assert_eq!(done.cost_usd, Some(0.60));
        assert_eq!(done.usage, Some(usage(1_020, 110)));
    }

    #[test]
    fn the_totals_are_final_between_turns_and_estimates_during_one() {
        let mut live = LiveState::session_with_prices(None, None, PRICES);

        let first_turn =
            live.apply(&[started(Some("claude-test")), usage_event(None, usage(7, 7))]);
        let idle = live.apply(&[completed(Some(0.10), Some(usage(100, 10)))]);
        let next = live.begin_turn();
        let mid = live.apply(&[usage_event(Some("m2"), usage(20, 4))]);
        let again = live.begin_turn();
        let idle_again = live.apply(&[completed(Some(0.12), Some(usage(125, 15)))]);

        assert_eq!(
            first_turn.usage_final, None,
            "the first turn is in progress"
        );
        assert_eq!(first_turn.cost_final, None);
        assert_eq!(idle.usage_final, Some(true));
        assert_eq!(idle.cost_final, Some(true));
        // A new turn takes the flags back.
        assert_eq!(next.usage_final, Some(false));
        assert_eq!(next.cost_final, Some(false));
        // The live estimate rides on the base totals.
        assert_eq!(mid.usage, Some(usage(120, 14)));
        let cost = mid.cost_usd.expect("a live cost");
        assert!((cost - (0.10 + 28.0 / 1e6)).abs() < 1e-12, "{cost}");
        assert!(
            again.is_empty(),
            "a turn already in progress changes nothing"
        );
        assert_eq!(idle_again.usage, Some(usage(125, 15)));
        assert_eq!(idle_again.cost_usd, Some(0.12));
        assert_eq!(idle_again.usage_final, Some(true));
        assert_eq!(idle_again.cost_final, Some(true));
    }

    #[test]
    fn without_session_usage_the_per_result_usage_is_summed_and_flagged_as_an_estimate() {
        let mut live = LiveState::session_with_prices(None, None, PRICES);
        live.apply(&[started(Some("claude-test"))]);

        let first = live.apply(&[completed(Some(0.10), None)]);
        live.begin_turn();
        let second = live.apply(&[completed(Some(0.20), None)]);

        assert_eq!(first.usage, Some(usage(10, 5)));
        assert_eq!(second.usage, Some(usage(20, 10)));
        // The cost is the provider's and final; the tokens are a sum, so they stay estimates.
        assert_eq!(second.cost_usd, Some(0.20));
        assert_eq!(second.cost_final, Some(true));
        assert_eq!(second.usage_final, None, "never final");
        assert_eq!(live.final_patch().usage_final, Some(false));
        assert_eq!(live.final_patch().cost_final, Some(true));
    }

    #[test]
    fn a_session_result_without_cost_is_priced_from_the_tokens_and_not_final() {
        let mut live = LiveState::session_with_prices(None, None, PRICES);
        live.apply(&[started(Some("claude-test"))]);

        let patch = live.apply(&[completed(None, Some(usage(100, 50)))]);

        assert_eq!(patch.cost_usd, Some(200.0 / 1e6));
        assert_eq!(patch.usage_final, Some(true));
        assert_eq!(patch.cost_final, None);
    }

    #[test]
    fn session_denials_accumulate_over_turns() {
        let denied = |summary: &str| AgentEvent::PermissionDenied {
            call_id: None,
            tool: "Bash".into(),
            summary: summary.into(),
        };
        let with_denial = |summary: &str| {
            let mut result = turn_result(Some(0.1), Some(usage(1, 1)));
            result.permission_denials = vec![PermissionDenial {
                call_id: None,
                tool: "Bash".into(),
                summary: summary.into(),
                input: json!({ "command": summary }),
            }];
            AgentEvent::Completed(result)
        };
        let mut live = LiveState::session_with_prices(None, None, PRICES);

        live.apply(&[started(None), denied("one")]);
        live.apply(&[with_denial("one")]);
        live.begin_turn();
        live.apply(&[denied("two")]);
        let patch = live.apply(&[with_denial("two")]);

        let denials = patch.denials.expect("denials");
        let summaries: Vec<&str> = denials.iter().map(|d| d.summary.as_str()).collect();
        assert_eq!(summaries, ["one", "two"]);
        assert!(denials.iter().all(|denial| !denial.input.is_null()));
    }

    #[test]
    fn begin_turn_means_nothing_to_a_one_shot_run() {
        let mut live = LiveState::new(None);
        live.apply(&[started(None), AgentEvent::Completed(result(Some(0.1)))]);

        assert!(live.begin_turn().is_empty());
    }

    /// Feeds a recorded stream line by line and returns the state and every patch.
    fn replay(fixture: &str) -> (LiveState, Vec<WorkerPatch>) {
        let adapter = ClaudeCodeAdapter::new();
        let mut parser = adapter.parser();
        let mut live = LiveState::new(None);
        let mut patches = Vec::new();
        let text = std::fs::read_to_string(claude_fixture(fixture)).expect("fixture");
        for line in text.lines().filter(|line| !line.is_empty()) {
            let events = parser.parse_line(line).expect("line parses");
            if !events.is_empty() {
                patches.push(live.apply(&events));
            }
        }
        (live, patches)
    }

    #[test]
    fn the_write_edit_stream_sums_usage_per_message() {
        let (live, patches) = replay("write_edit.jsonl");

        // The three assistant lines (each its own message id) as the stream showed them.
        let live_usage: Vec<TokenUsage> = patches.iter().filter_map(|p| p.usage).collect();
        assert_eq!(
            live_usage[..3],
            [
                TokenUsage {
                    input: 2,
                    output: 16,
                    cache_read: 5148,
                    cache_write: 3463
                },
                TokenUsage {
                    input: 4,
                    output: 32,
                    cache_read: 13759,
                    cache_write: 3766
                },
                TokenUsage {
                    input: 6,
                    output: 35,
                    cache_read: 22673,
                    cache_write: 4093
                },
            ]
        );
        // The result replaces them with the provider's totals.
        let completed = live.completed().expect("the stream ends with a result");
        assert_eq!(completed.usage.output, 316);
        let last = patches.last().expect("patches");
        assert_eq!(last.usage, Some(completed.usage));
        assert_eq!(last.usage_final, Some(true));
        assert_eq!(last.cost_usd, completed.cost_usd);
        assert_eq!(last.cost_final, Some(true));
        assert!(
            patches
                .iter()
                .any(|p| matches!(p.last_step, Some(LastStep::ToolCall { .. })))
        );
    }

    #[test]
    fn the_denied_stream_counts_the_denial_live_and_in_the_end() {
        let (live, patches) = replay("permission_denied.jsonl");

        let first_denials = patches
            .iter()
            .find_map(|p| p.denials.as_ref().filter(|d| !d.is_empty()))
            .expect("a live denial");
        assert!(first_denials[0].input.is_null());
        let final_denials = live.final_patch().denials.expect("final denials");
        assert_eq!(final_denials.len(), 1);
        assert!(!final_denials[0].input.is_null());
    }
}
