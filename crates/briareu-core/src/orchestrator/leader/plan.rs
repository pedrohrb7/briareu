//! Plans: the types the leader and the user send, the validation both go through, the stored
//! plan body, the diff against the plan it changes and the assignment of subtask refs
//! (spec 5.3). Everything here is pure: no git, no store, no clock.
//!
//! # Keys and refs
//!
//! A [`PlanSubtaskInput`] names its subtask by a `key`. A key that is the ref of a subtask the
//! caller may keep (`s3`) means that subtask; any other key is new and gets the next free ref
//! when the plan is stored. Dependencies list keys. Keys shaped like a ref (`s` and digits) that
//! are not such a ref are refused, so a new key can never be mistaken for a ref, and a ref of a
//! removed subtask is never reused.
//!
//! The flow is [`validate`] (all errors at once, field paths like
//! `subtasks[2].depends_on[0]`), then [`assign_refs`] to get the [`PlanBody`] that is stored as
//! JSON in `plan_versions.plan`, then [`diff`] against `based_on` when a client asks to see it.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::orchestrator::{FieldError, Limits};

/// The longest subtask key.
pub(crate) const KEY_MAX: usize = 40;
/// The longest model name.
pub(crate) const MODEL_MAX: usize = 200;
/// The longest leader rationale, in characters.
pub(crate) const RATIONALE_MAX: usize = 10_000;
/// The provider of a subtask that names none.
pub(crate) const DEFAULT_PROVIDER: &str = "claude_code";

/// One subtask as the leader (`propose_plan`) or the user (an edited plan) writes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export)]
pub struct PlanSubtaskInput {
    /// An existing ref to keep or change that subtask, or any other unique string for a new one.
    pub key: String,
    pub title: String,
    pub brief: String,
    /// The default provider when absent or blank.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub provider: Option<String>,
    /// The CLI's default model when absent or blank.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub model: Option<String>,
    /// Keys of the subtasks that must be accepted first.
    #[serde(default)]
    pub depends_on: Vec<String>,
    /// Run the subtask again (rule 23). Only for an ended, unaccepted subtask of the current plan.
    #[serde(default)]
    pub rerun: bool,
}

/// A whole plan as written: the full list of subtasks, in the order they should start.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export)]
pub struct PlanInput {
    pub subtasks: Vec<PlanSubtaskInput>,
}

/// One subtask of a stored plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PlanSubtask {
    #[serde(rename = "ref")]
    pub(crate) reference: String,
    pub(crate) title: String,
    pub(crate) brief: String,
    pub(crate) provider: String,
    /// `None` = the CLI's default model.
    pub(crate) model: Option<String>,
    /// Refs of the subtasks that must be accepted first.
    pub(crate) depends_on: Vec<String>,
    /// This version asks to run the subtask again.
    #[serde(default)]
    pub(crate) rerun: bool,
}

/// A stored plan (`plan_versions.plan`): subtasks in plan order, which is their start priority.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PlanBody {
    pub(crate) subtasks: Vec<PlanSubtask>,
}

impl PlanBody {
    /// Parse the JSON column.
    pub(crate) fn from_json(value: &serde_json::Value) -> Result<Self, serde_json::Error> {
        serde_json::from_value(value.clone())
    }

    /// The JSON column.
    pub(crate) fn to_json(&self) -> serde_json::Value {
        // Plain strings and numbers cannot fail to serialize.
        serde_json::to_value(self).expect("a plan body is always serializable")
    }

    fn get(&self, reference: &str) -> Option<&PlanSubtask> {
        self.subtasks.iter().find(|s| s.reference == reference)
    }
}

/// How far a subtask of the current plan has got, as far as a replan cares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Progress {
    /// Not started, or its worker is still active.
    NotEnded,
    /// Its latest worker ended (succeeded, failed, was cancelled or interrupted) and the result
    /// was not accepted.
    EndedUnaccepted,
    /// The result is in the orchestration branch.
    Accepted,
}

/// The approved plan a new proposal changes, with the progress of each subtask.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CurrentPlan {
    pub(crate) plan: PlanBody,
    /// Progress by ref. A ref missing here counts as [`Progress::NotEnded`].
    pub(crate) progress: HashMap<String, Progress>,
}

impl CurrentPlan {
    fn progress_of(&self, reference: &str) -> Progress {
        self.progress
            .get(reference)
            .copied()
            .unwrap_or(Progress::NotEnded)
    }
}

/// What [`validate`] needs to know besides the plan.
pub(crate) struct PlanContext<'a> {
    pub(crate) limits: &'a Limits,
    /// Whether a provider is known and installed.
    pub(crate) provider_available: &'a dyn Fn(&str) -> bool,
    /// The approved plan this one replaces; `None` for the first plan.
    pub(crate) current: Option<&'a CurrentPlan>,
    /// The refs a key may name: those of the current plan, plus those of the pending proposal
    /// when the user edits it (its new subtasks already have refs).
    pub(crate) known_refs: &'a [String],
}

/// A plan that passed [`validate`], normalized: keys and titles trimmed, defaults filled in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ValidPlan {
    /// The trimmed rationale; `None` when the caller gave none (a user edit).
    pub(crate) rationale: Option<String>,
    pub(crate) subtasks: Vec<ValidSubtask>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ValidSubtask {
    pub(crate) key: String,
    /// `Some` when the key is a ref the caller may keep.
    pub(crate) existing_ref: Option<String>,
    pub(crate) title: String,
    pub(crate) brief: String,
    pub(crate) provider: String,
    pub(crate) model: Option<String>,
    /// Keys, all of other subtasks of this plan.
    pub(crate) depends_on: Vec<String>,
    pub(crate) rerun: bool,
}

/// Whether `text` is shaped like a ref: `s` and at least one digit.
fn is_ref_shaped(text: &str) -> bool {
    text.strip_prefix('s')
        .is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
}

/// Check a plan (rules 9 to 11, 23, 25 and spec 5.3). `rationale` is `Some` for the leader, who
/// must give one, and `None` for the user's edits.
///
/// Every problem is reported, in field order, so the leader can fix its plan in one go and the
/// editor can mark every field. A plan with no subtask is valid here (the leader may propose
/// one, rule 10's edge case); [`ensure_approvable`] refuses it for approval.
pub(crate) fn validate(
    input: &PlanInput,
    rationale: Option<&str>,
    context: &PlanContext<'_>,
) -> Result<ValidPlan, Vec<FieldError>> {
    let mut errors = Vec::new();
    let mut add = |field: String, message: String| errors.push(FieldError { field, message });
    let limits = context.limits;

    if let Some(rationale) = rationale {
        check_text(&mut add, "rationale", rationale, RATIONALE_MAX);
    }
    if input.subtasks.len() > limits.tasks_max {
        add(
            "subtasks".to_owned(),
            format!(
                "has {} subtasks, at most {} are allowed",
                input.subtasks.len(),
                limits.tasks_max
            ),
        );
    }

    // Pass 1: the keys, because dependencies point at them.
    let known: HashSet<&str> = context.known_refs.iter().map(String::as_str).collect();
    let mut first_with_key: HashMap<&str, usize> = HashMap::new();
    for (index, subtask) in input.subtasks.iter().enumerate() {
        let field = format!("subtasks[{index}].key");
        let key = subtask.key.trim();
        if key.is_empty() {
            add(field, "must not be empty".to_owned());
            continue;
        }
        if key.chars().count() > KEY_MAX {
            add(
                field.clone(),
                format!("must be at most {KEY_MAX} characters"),
            );
        }
        if let Some(first) = first_with_key.get(key) {
            add(
                field,
                format!("is the same as the key of subtasks[{first}]; keys must be unique"),
            );
            continue;
        }
        first_with_key.insert(key, index);
        if is_ref_shaped(key) && !known.contains(key) {
            add(
                field,
                format!(
                    "`{key}` looks like a subtask ref but names no subtask of the plan; \
                     use a different key for a new subtask"
                ),
            );
        }
    }

    // Pass 2: each subtask on its own.
    let mut first_with_title: HashMap<&str, usize> = HashMap::new();
    let mut valid = Vec::with_capacity(input.subtasks.len());
    for (index, subtask) in input.subtasks.iter().enumerate() {
        let title = subtask.title.trim();
        let title_field = format!("subtasks[{index}].title");
        check_text(&mut add, &title_field, title, limits.title_max);
        if !title.is_empty() {
            match first_with_title.get(title) {
                Some(first) => add(
                    title_field,
                    format!("is the same as the title of subtasks[{first}]; titles must be unique"),
                ),
                None => {
                    first_with_title.insert(title, index);
                }
            }
        }
        check_text(
            &mut add,
            &format!("subtasks[{index}].brief"),
            &subtask.brief,
            limits.brief_max,
        );

        let provider = subtask
            .provider
            .as_deref()
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .unwrap_or(DEFAULT_PROVIDER);
        if !(context.provider_available)(provider) {
            add(
                format!("subtasks[{index}].provider"),
                format!("unavailable provider `{provider}`"),
            );
        }

        let model = subtask
            .model
            .as_deref()
            .map(str::trim)
            .filter(|m| !m.is_empty());
        if model.is_some_and(|m| m.chars().count() > MODEL_MAX) {
            add(
                format!("subtasks[{index}].model"),
                format!("must be at most {MODEL_MAX} characters"),
            );
        }

        let key = subtask.key.trim();
        let mut depends_on: Vec<String> = Vec::with_capacity(subtask.depends_on.len());
        for (dep_index, dep) in subtask.depends_on.iter().enumerate() {
            let field = format!("subtasks[{index}].depends_on[{dep_index}]");
            let dep = dep.trim();
            if dep == key {
                add(field, "a subtask cannot depend on itself".to_owned());
            } else if !first_with_key.contains_key(dep) {
                add(
                    field,
                    format!("`{dep}` is not the key of a subtask of this plan"),
                );
            } else if depends_on.iter().any(|d| d == dep) {
                add(field, format!("`{dep}` is listed twice"));
            } else {
                depends_on.push(dep.to_owned());
            }
        }

        valid.push(ValidSubtask {
            key: key.to_owned(),
            existing_ref: known.contains(key).then(|| key.to_owned()),
            title: title.to_owned(),
            brief: subtask.brief.clone(),
            provider: provider.to_owned(),
            model: model.map(str::to_owned),
            depends_on,
            rerun: subtask.rerun,
        });

        if subtask.rerun {
            check_rerun(&mut add, index, key, context.current);
        }
    }

    report_cycles(&mut add, &valid);
    if let Some(current) = context.current {
        check_accepted_kept(&mut add, &valid, current);
    }

    if errors.is_empty() {
        Ok(ValidPlan {
            rationale: rationale.map(|r| r.trim().to_owned()),
            subtasks: valid,
        })
    } else {
        Err(errors)
    }
}

/// A plan needs at least one subtask to be approved (the edge case "empty plan": the user
/// rejects or cancels instead).
pub(crate) fn ensure_approvable(plan: &PlanBody) -> Result<(), Vec<FieldError>> {
    if plan.subtasks.is_empty() {
        Err(vec![FieldError {
            field: "subtasks".to_owned(),
            message: "a plan needs at least one subtask to be approved".to_owned(),
        }])
    } else {
        Ok(())
    }
}

/// Non-empty after trimming and at most `max` characters.
fn check_text(add: &mut impl FnMut(String, String), field: &str, text: &str, max: usize) {
    if text.trim().is_empty() {
        add(field.to_owned(), "must not be empty".to_owned());
    } else if text.chars().count() > max {
        add(
            field.to_owned(),
            format!("must be at most {max} characters"),
        );
    }
}

/// `rerun` is only for a subtask of the current plan whose worker ended without acceptance.
fn check_rerun(
    add: &mut impl FnMut(String, String),
    index: usize,
    key: &str,
    current: Option<&CurrentPlan>,
) {
    let field = format!("subtasks[{index}].rerun");
    let Some(current) = current.filter(|c| c.plan.get(key).is_some()) else {
        add(
            field,
            "only a subtask of the current plan that ended without being accepted can run again"
                .to_owned(),
        );
        return;
    };
    match current.progress_of(key) {
        Progress::EndedUnaccepted => {}
        Progress::Accepted => add(
            field,
            format!("`{key}` is already accepted; it cannot run again"),
        ),
        Progress::NotEnded => add(
            field,
            format!("`{key}` has not ended; only an ended, unaccepted subtask can run again"),
        ),
    }
}

/// In a replan, every accepted subtask stays, unchanged: its code is already in the
/// orchestration branch. Moving it in the order is allowed.
fn check_accepted_kept(
    add: &mut impl FnMut(String, String),
    valid: &[ValidSubtask],
    current: &CurrentPlan,
) {
    for old in &current.plan.subtasks {
        if current.progress_of(&old.reference) != Progress::Accepted {
            continue;
        }
        let Some((index, new)) = valid
            .iter()
            .enumerate()
            .find(|(_, s)| s.key == old.reference)
        else {
            add(
                "subtasks".to_owned(),
                format!(
                    "the accepted subtask {} \"{}\" must stay in the plan, unchanged",
                    old.reference, old.title
                ),
            );
            continue;
        };
        // The message says what to keep, so a leader that did not see the user's edit can repeat
        // the stored value (the brief is too long for a message: get_status has it).
        let mut changed = |field: &str, differs: bool, keep: String| {
            if differs {
                add(
                    format!("subtasks[{index}].{field}"),
                    format!(
                        "{} is accepted and cannot be changed; keep its {field} {keep}",
                        old.reference
                    ),
                );
            }
        };
        changed(
            "title",
            new.title != old.title,
            format!("\"{}\"", old.title),
        );
        changed(
            "brief",
            new.brief != old.brief,
            "as get_status with include_briefs shows it".to_owned(),
        );
        changed(
            "provider",
            new.provider != old.provider,
            format!("`{}`", old.provider),
        );
        changed(
            "model",
            new.model != old.model,
            old.model.as_ref().map_or_else(
                || "empty (the CLI's default)".to_owned(),
                |model| format!("`{model}`"),
            ),
        );
        let old_deps: HashSet<&str> = old.depends_on.iter().map(String::as_str).collect();
        let new_deps: HashSet<&str> = new.depends_on.iter().map(String::as_str).collect();
        changed(
            "depends_on",
            old_deps != new_deps,
            format!("[{}]", old.depends_on.join(", ")),
        );
    }
}

/// Kahn's algorithm over the valid dependency edges; every subtask on a cycle gets an error at
/// the first of its dependencies that leads back to it. Subtasks that merely depend on a cycle
/// are not reported.
fn report_cycles(add: &mut impl FnMut(String, String), valid: &[ValidSubtask]) {
    let index_of: HashMap<&str, usize> = valid
        .iter()
        .enumerate()
        .map(|(i, s)| (s.key.as_str(), i))
        .collect();
    let deps: Vec<Vec<usize>> = valid
        .iter()
        .map(|s| {
            s.depends_on
                .iter()
                .filter_map(|d| index_of.get(d.as_str()).copied())
                .collect()
        })
        .collect();

    // Kahn: repeatedly remove subtasks whose dependencies are all removed.
    let mut unmet: Vec<usize> = deps.iter().map(Vec::len).collect();
    let mut dependents: Vec<Vec<usize>> = vec![Vec::new(); valid.len()];
    for (node, list) in deps.iter().enumerate() {
        for &dep in list {
            dependents[dep].push(node);
        }
    }
    let mut ready: Vec<usize> = (0..valid.len()).filter(|&n| unmet[n] == 0).collect();
    let mut removed = 0;
    while let Some(node) = ready.pop() {
        removed += 1;
        for &next in &dependents[node] {
            unmet[next] -= 1;
            if unmet[next] == 0 {
                ready.push(next);
            }
        }
    }
    if removed == valid.len() {
        return;
    }

    // What is left is on a cycle or hangs off one. A node is on a cycle exactly when it can
    // reach itself through its dependencies.
    let stuck: Vec<usize> = (0..valid.len()).filter(|&n| unmet[n] > 0).collect();
    for &node in &stuck {
        let reaches_node = |start: usize| -> bool {
            let mut seen = HashSet::new();
            let mut stack = vec![start];
            while let Some(current) = stack.pop() {
                if current == node {
                    return true;
                }
                if seen.insert(current) {
                    stack.extend(deps[current].iter().copied().filter(|&d| unmet[d] > 0));
                }
            }
            false
        };
        if let Some(position) = deps[node].iter().position(|&dep| reaches_node(dep)) {
            let dep_key = &valid[deps[node][position]].key;
            let dep_field = valid[node]
                .depends_on
                .iter()
                .position(|d| d == dep_key)
                .unwrap_or(position);
            add(
                format!("subtasks[{node}].depends_on[{dep_field}]"),
                format!(
                    "`{}` and `{dep_key}` depend on each other, directly or through other \
                     subtasks: dependency cycle",
                    valid[node].key
                ),
            );
        }
    }
}

/// The result of [`assign_refs`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AssignedPlan {
    pub(crate) body: PlanBody,
    /// The ref of every key, for `propose_plan`'s result.
    pub(crate) refs: BTreeMap<String, String>,
}

/// Turn a valid plan into the stored body. A key that is an existing ref keeps it; every other
/// key gets the next number after the highest ref in `used_refs`, in plan order. `used_refs`
/// must list every ref the orchestration ever assigned (current and earlier plan versions, task
/// rows, removed subtasks), so a ref is never reused.
pub(crate) fn assign_refs(plan: &ValidPlan, used_refs: &[String]) -> AssignedPlan {
    let mut next = used_refs
        .iter()
        .filter_map(|r| r.strip_prefix('s')?.parse::<u64>().ok())
        .max()
        .unwrap_or(0);
    let mut refs: BTreeMap<String, String> = BTreeMap::new();
    for subtask in &plan.subtasks {
        let reference = match &subtask.existing_ref {
            Some(existing) => existing.clone(),
            None => {
                next += 1;
                format!("s{next}")
            }
        };
        refs.insert(subtask.key.clone(), reference);
    }
    let subtasks = plan
        .subtasks
        .iter()
        .map(|s| PlanSubtask {
            reference: refs[&s.key].clone(),
            title: s.title.clone(),
            brief: s.brief.clone(),
            provider: s.provider.clone(),
            model: s.model.clone(),
            depends_on: s.depends_on.iter().map(|d| refs[d].clone()).collect(),
            rerun: s.rerun,
        })
        .collect();
    AssignedPlan {
        body: PlanBody { subtasks },
        refs,
    }
}

/// A subtask named in a diff.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export)]
pub struct DiffSubtask {
    #[serde(rename = "ref")]
    pub reference: String,
    pub title: String,
}

/// The fields of a subtask a replan can change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum PlanField {
    Title,
    Brief,
    Provider,
    Model,
    DependsOn,
    Position,
}

impl PlanField {
    /// The words used in notices and the UI.
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Title => "title",
            Self::Brief => "brief",
            Self::Provider => "provider",
            Self::Model => "model",
            Self::DependsOn => "dependencies",
            Self::Position => "position",
        }
    }
}

/// A subtask of both plans that differs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export)]
pub struct DiffChange {
    #[serde(rename = "ref")]
    pub reference: String,
    /// The title in the new plan.
    pub title: String,
    pub fields: Vec<PlanField>,
}

/// What a plan changes against the plan it is based on (rule 24). Computed on read, never stored.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export)]
pub struct PlanDiff {
    pub added: Vec<DiffSubtask>,
    pub removed: Vec<DiffSubtask>,
    pub changed: Vec<DiffChange>,
    /// Subtasks the new plan runs again.
    pub rerun: Vec<DiffSubtask>,
}

/// The subtasks a pending plan touches (rule 25): removed, changed besides moving, or run
/// again. They do not start and their results are not accepted until the user decides.
pub(crate) fn held_refs(
    current: &PlanBody,
    proposed: &PlanBody,
) -> std::collections::HashSet<String> {
    let diff = diff(current, proposed);
    let mut held: std::collections::HashSet<String> =
        diff.removed.into_iter().map(|s| s.reference).collect();
    held.extend(
        diff.changed
            .into_iter()
            .filter(|change| change.fields.iter().any(|f| *f != PlanField::Position))
            .map(|change| change.reference),
    );
    held.extend(diff.rerun.into_iter().map(|s| s.reference));
    held
}

impl PlanDiff {
    /// Nothing differs.
    pub(crate) fn is_empty(&self) -> bool {
        self.added.is_empty()
            && self.removed.is_empty()
            && self.changed.is_empty()
            && self.rerun.is_empty()
    }
}

/// The differences of `new` against `base`, matching subtasks by ref. `added` and `changed`
/// follow the new plan's order, `removed` the base plan's. A subtask counts as moved
/// (`position`) only when its order among the subtasks both plans share changed, so adding or
/// removing others does not mark everything after them.
pub(crate) fn diff(base: &PlanBody, new: &PlanBody) -> PlanDiff {
    let shared_rank = |plan: &PlanBody, other: &PlanBody| -> HashMap<String, usize> {
        plan.subtasks
            .iter()
            .filter(|s| other.get(&s.reference).is_some())
            .enumerate()
            .map(|(rank, s)| (s.reference.clone(), rank))
            .collect()
    };
    let base_rank = shared_rank(base, new);
    let new_rank = shared_rank(new, base);

    let named = |s: &PlanSubtask| DiffSubtask {
        reference: s.reference.clone(),
        title: s.title.clone(),
    };
    let mut result = PlanDiff::default();
    for subtask in &new.subtasks {
        match base.get(&subtask.reference) {
            None => result.added.push(named(subtask)),
            Some(old) => {
                let mut fields = Vec::new();
                if old.title != subtask.title {
                    fields.push(PlanField::Title);
                }
                if old.brief != subtask.brief {
                    fields.push(PlanField::Brief);
                }
                if old.provider != subtask.provider {
                    fields.push(PlanField::Provider);
                }
                if old.model != subtask.model {
                    fields.push(PlanField::Model);
                }
                let old_deps: HashSet<&String> = old.depends_on.iter().collect();
                let new_deps: HashSet<&String> = subtask.depends_on.iter().collect();
                if old_deps != new_deps {
                    fields.push(PlanField::DependsOn);
                }
                if base_rank.get(&subtask.reference) != new_rank.get(&subtask.reference) {
                    fields.push(PlanField::Position);
                }
                if !fields.is_empty() {
                    result.changed.push(DiffChange {
                        reference: subtask.reference.clone(),
                        title: subtask.title.clone(),
                        fields,
                    });
                }
            }
        }
        if subtask.rerun {
            result.rerun.push(named(subtask));
        }
    }
    for old in &base.subtasks {
        if new.get(&old.reference).is_none() {
            result.removed.push(named(old));
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limits() -> Limits {
        Limits::default()
    }

    fn input(key: &str, title: &str) -> PlanSubtaskInput {
        PlanSubtaskInput {
            key: key.to_owned(),
            title: title.to_owned(),
            brief: format!("Do {title}."),
            provider: None,
            model: None,
            depends_on: Vec::new(),
            rerun: false,
        }
    }

    fn depends(mut subtask: PlanSubtaskInput, on: &[&str]) -> PlanSubtaskInput {
        subtask.depends_on = on.iter().map(|d| (*d).to_owned()).collect();
        subtask
    }

    fn plan(subtasks: Vec<PlanSubtaskInput>) -> PlanInput {
        PlanInput { subtasks }
    }

    fn installed(provider: &str) -> bool {
        provider == "claude_code"
    }

    fn first_plan(input: &PlanInput) -> Result<ValidPlan, Vec<FieldError>> {
        let limits = limits();
        validate(
            input,
            Some("Because."),
            &PlanContext {
                limits: &limits,
                provider_available: &installed,
                current: None,
                known_refs: &[],
            },
        )
    }

    fn fields(result: Result<ValidPlan, Vec<FieldError>>) -> Vec<String> {
        result
            .expect_err("the plan must be refused")
            .into_iter()
            .map(|e| e.field)
            .collect()
    }

    fn message_for(result: Result<ValidPlan, Vec<FieldError>>, field: &str) -> String {
        result
            .expect_err("the plan must be refused")
            .into_iter()
            .find(|e| e.field == field)
            .unwrap_or_else(|| panic!("no error at {field}"))
            .message
    }

    #[test]
    fn a_valid_plan_is_normalized() {
        let mut a = input(" a ", "  Add API  ");
        a.model = Some("  ".to_owned());
        a.provider = Some(" ".to_owned());
        let mut b = depends(input("b", "Add UI"), &[" a "]);
        b.model = Some(" opus ".to_owned());
        let valid = first_plan(&plan(vec![a, b])).expect("valid");
        assert_eq!(valid.rationale.as_deref(), Some("Because."));
        assert_eq!(valid.subtasks[0].key, "a");
        assert_eq!(valid.subtasks[0].title, "Add API");
        assert_eq!(valid.subtasks[0].provider, DEFAULT_PROVIDER);
        assert_eq!(valid.subtasks[0].model, None);
        assert_eq!(valid.subtasks[1].model.as_deref(), Some("opus"));
        assert_eq!(valid.subtasks[1].depends_on, ["a"]);
    }

    #[test]
    fn an_empty_plan_is_valid_to_propose_and_refused_for_approval() {
        let valid = first_plan(&plan(Vec::new())).expect("valid");
        assert!(valid.subtasks.is_empty());
        let assigned = assign_refs(&valid, &[]);
        let errors = ensure_approvable(&assigned.body).expect_err("empty");
        assert_eq!(errors[0].field, "subtasks");
        let one = assign_refs(
            &first_plan(&plan(vec![input("a", "A")])).expect("valid"),
            &[],
        );
        assert!(ensure_approvable(&one.body).is_ok());
    }

    #[test]
    fn too_many_subtasks() {
        let many: Vec<_> = (0..51)
            .map(|i| input(&format!("k{i}"), &format!("T{i}")))
            .collect();
        let errors = fields(first_plan(&plan(many)));
        assert_eq!(errors, ["subtasks"]);
    }

    #[test]
    fn key_rules_with_their_paths() {
        let long = "k".repeat(41);
        let result = first_plan(&plan(vec![
            input("", "Empty key"),
            input(" ", "Blank key"),
            input(&long, "Long key"),
            input("dup", "First"),
            input(" dup ", "Second"),
        ]));
        assert_eq!(
            fields(result),
            [
                "subtasks[0].key",
                "subtasks[1].key",
                "subtasks[2].key",
                "subtasks[4].key"
            ]
        );
        let at_limit = "k".repeat(40);
        assert!(first_plan(&plan(vec![input(&at_limit, "Fits")])).is_ok());
    }

    #[test]
    fn ref_shaped_keys_must_name_known_subtasks() {
        let result = first_plan(&plan(vec![
            input("s1", "A"),
            input("s", "B"),
            input("s1x", "C"),
        ]));
        // `s1` is ref-shaped and unknown; `s` and `s1x` are ordinary keys.
        assert_eq!(fields(result.clone()), ["subtasks[0].key"]);
        assert!(message_for(result, "subtasks[0].key").contains("looks like a subtask ref"));

        let limits = limits();
        let known = vec!["s1".to_owned()];
        let valid = validate(
            &plan(vec![input("s1", "A")]),
            Some("r"),
            &PlanContext {
                limits: &limits,
                provider_available: &installed,
                current: None,
                known_refs: &known,
            },
        )
        .expect("a known ref is a fine key");
        assert_eq!(valid.subtasks[0].existing_ref.as_deref(), Some("s1"));
    }

    #[test]
    fn title_and_brief_rules_with_their_paths() {
        let long_title = "t".repeat(121);
        let mut empty_brief = input("c", "C");
        empty_brief.brief = "  ".to_owned();
        let mut long_brief = input("d", "D");
        long_brief.brief = "b".repeat(100_001);
        let result = first_plan(&plan(vec![
            input("a", "  "),
            input("b", &long_title),
            empty_brief,
            long_brief,
            input("e", "Same"),
            input("f", " Same "),
        ]));
        assert_eq!(
            fields(result),
            [
                "subtasks[0].title",
                "subtasks[1].title",
                "subtasks[2].brief",
                "subtasks[3].brief",
                "subtasks[5].title"
            ]
        );
    }

    #[test]
    fn provider_and_model_rules() {
        let mut codex = input("a", "A");
        codex.provider = Some("codex".to_owned());
        let mut long_model = input("b", "B");
        long_model.model = Some("m".repeat(201));
        let result = first_plan(&plan(vec![codex, long_model]));
        assert_eq!(
            fields(result.clone()),
            ["subtasks[0].provider", "subtasks[1].model"]
        );
        assert_eq!(
            message_for(result, "subtasks[0].provider"),
            "unavailable provider `codex`"
        );

        // A provider that is known but not installed is just as unavailable.
        let limits = limits();
        let nothing_installed = |_: &str| false;
        let result = validate(
            &plan(vec![input("a", "A")]),
            Some("r"),
            &PlanContext {
                limits: &limits,
                provider_available: &nothing_installed,
                current: None,
                known_refs: &[],
            },
        );
        assert_eq!(fields(result), ["subtasks[0].provider"]);
    }

    #[test]
    fn rationale_rules_apply_to_the_leader_only() {
        let limits = limits();
        let context = PlanContext {
            limits: &limits,
            provider_available: &installed,
            current: None,
            known_refs: &[],
        };
        let one = plan(vec![input("a", "A")]);
        assert_eq!(fields(validate(&one, Some(" "), &context)), ["rationale"]);
        let long = "r".repeat(10_001);
        assert_eq!(fields(validate(&one, Some(&long), &context)), ["rationale"]);
        let ok = "r".repeat(10_000);
        assert!(validate(&one, Some(&ok), &context).is_ok());
        let edited = validate(&one, None, &context).expect("no rationale for the user");
        assert_eq!(edited.rationale, None);
    }

    #[test]
    fn dependency_rules_with_their_paths() {
        let result = first_plan(&plan(vec![
            depends(input("a", "A"), &["a", "ghost", "b", "b"]),
            input("b", "B"),
        ]));
        assert_eq!(
            fields(result.clone()),
            [
                "subtasks[0].depends_on[0]",
                "subtasks[0].depends_on[1]",
                "subtasks[0].depends_on[3]"
            ]
        );
        assert!(message_for(result.clone(), "subtasks[0].depends_on[0]").contains("itself"));
        assert!(message_for(result.clone(), "subtasks[0].depends_on[1]").contains("ghost"));
        assert!(message_for(result, "subtasks[0].depends_on[3]").contains("twice"));
    }

    #[test]
    fn cycles_of_length_two_and_five_are_reported_on_every_member() {
        let two = first_plan(&plan(vec![
            depends(input("a", "A"), &["b"]),
            depends(input("b", "B"), &["a"]),
        ]));
        assert_eq!(
            fields(two),
            ["subtasks[0].depends_on[0]", "subtasks[1].depends_on[0]"]
        );

        let keys = ["a", "b", "c", "d", "e"];
        let five: Vec<_> = (0..5)
            .map(|i| depends(input(keys[i], &format!("T{i}")), &[keys[(i + 1) % 5]]))
            .collect();
        let errors = fields(first_plan(&plan(five)));
        assert_eq!(errors.len(), 5);
        for i in 0..5 {
            assert!(
                errors.contains(&format!("subtasks[{i}].depends_on[0]")),
                "{errors:?}"
            );
        }
    }

    #[test]
    fn a_subtask_hanging_off_a_cycle_is_not_blamed() {
        let result = first_plan(&plan(vec![
            depends(input("a", "A"), &["b"]),
            depends(input("b", "B"), &["a"]),
            depends(input("c", "C"), &["a"]),
        ]));
        assert_eq!(
            fields(result),
            ["subtasks[0].depends_on[0]", "subtasks[1].depends_on[0]"]
        );
    }

    #[test]
    fn a_cycle_message_names_both_ends() {
        let result = first_plan(&plan(vec![
            depends(input("a", "A"), &["b"]),
            depends(input("b", "B"), &["a"]),
        ]));
        let message = message_for(result, "subtasks[0].depends_on[0]");
        assert!(message.contains("`a`") && message.contains("`b`") && message.contains("cycle"));
    }

    #[test]
    fn a_long_acyclic_chain_and_a_diamond_are_fine() {
        let chain: Vec<_> = (0..20)
            .map(|i| {
                let key = format!("k{i}");
                if i == 0 {
                    input(&key, &format!("T{i}"))
                } else {
                    depends(input(&key, &format!("T{i}")), &[&format!("k{}", i - 1)])
                }
            })
            .collect();
        assert!(first_plan(&plan(chain)).is_ok());
        let diamond = plan(vec![
            input("a", "A"),
            depends(input("b", "B"), &["a"]),
            depends(input("c", "C"), &["a"]),
            depends(input("d", "D"), &["b", "c"]),
        ]);
        assert!(first_plan(&diamond).is_ok());
    }

    #[test]
    fn errors_come_all_at_once() {
        let mut bad = input("", "");
        bad.brief = String::new();
        bad.provider = Some("nope".to_owned());
        bad.depends_on = vec!["ghost".to_owned()];
        let result = validate(
            &plan(vec![bad]),
            Some(""),
            &PlanContext {
                limits: &limits(),
                provider_available: &installed,
                current: None,
                known_refs: &[],
            },
        );
        let found = fields(result);
        for expected in [
            "rationale",
            "subtasks[0].key",
            "subtasks[0].title",
            "subtasks[0].brief",
            "subtasks[0].provider",
            "subtasks[0].depends_on[0]",
        ] {
            assert!(
                found.contains(&expected.to_owned()),
                "{expected} in {found:?}"
            );
        }
    }

    // ---- replans ----

    /// An approved plan of three subtasks: s1 accepted, s2 failed, s3 not ended (s3 depends on s1).
    fn current() -> CurrentPlan {
        let assigned = assign_refs(
            &first_plan(&plan(vec![
                input("a", "Alpha"),
                input("b", "Beta"),
                depends(input("c", "Gamma"), &["a"]),
            ]))
            .expect("valid"),
            &[],
        );
        CurrentPlan {
            plan: assigned.body,
            progress: HashMap::from([
                ("s1".to_owned(), Progress::Accepted),
                ("s2".to_owned(), Progress::EndedUnaccepted),
                ("s3".to_owned(), Progress::NotEnded),
            ]),
        }
    }

    fn replan(input: &PlanInput) -> Result<ValidPlan, Vec<FieldError>> {
        let limits = limits();
        let current = current();
        let known = vec!["s1".to_owned(), "s2".to_owned(), "s3".to_owned()];
        validate(
            input,
            Some("Replan."),
            &PlanContext {
                limits: &limits,
                provider_available: &installed,
                current: Some(&current),
                known_refs: &known,
            },
        )
    }

    /// The current plan written as input, keyed by ref.
    fn current_as_input() -> PlanInput {
        PlanInput {
            subtasks: current()
                .plan
                .subtasks
                .iter()
                .map(|s| PlanSubtaskInput {
                    key: s.reference.clone(),
                    title: s.title.clone(),
                    brief: s.brief.clone(),
                    provider: Some(s.provider.clone()),
                    model: s.model.clone(),
                    depends_on: s.depends_on.clone(),
                    rerun: false,
                })
                .collect(),
        }
    }

    #[test]
    fn an_unchanged_replan_is_valid() {
        let valid = replan(&current_as_input()).expect("valid");
        assert!(valid.subtasks.iter().all(|s| s.existing_ref.is_some()));
    }

    #[test]
    fn an_accepted_subtask_cannot_be_removed() {
        let mut changed = current_as_input();
        changed.subtasks.remove(0); // s1, accepted
        changed.subtasks[1].depends_on.clear();
        let result = replan(&changed);
        assert_eq!(fields(result.clone()), ["subtasks"]);
        assert!(message_for(result, "subtasks").contains("s1"));
    }

    #[test]
    fn an_accepted_subtask_cannot_change() {
        let mut changed = current_as_input();
        changed.subtasks[0].title = "Renamed".to_owned();
        changed.subtasks[0].brief = "Other".to_owned();
        changed.subtasks[0].model = Some("opus".to_owned());
        changed.subtasks[0].depends_on = vec!["s2".to_owned()];
        let result = replan(&changed);
        // Each refusal says what to keep, so a leader that missed the user's edit can repeat it.
        assert!(
            message_for(result.clone(), "subtasks[0].title").contains("keep its title \""),
            "{result:?}"
        );
        assert!(message_for(result.clone(), "subtasks[0].model").contains("keep its model "));
        let found = fields(result);
        assert_eq!(
            found,
            [
                "subtasks[0].title",
                "subtasks[0].brief",
                "subtasks[0].model",
                "subtasks[0].depends_on"
            ]
        );
    }

    #[test]
    fn an_accepted_subtask_may_move_and_others_may_change_or_go() {
        let mut changed = current_as_input();
        changed.subtasks.swap(0, 2); // accepted s1 now last
        changed.subtasks[1].brief = "New brief".to_owned(); // s2 is free to change
        changed.subtasks.remove(0); // s3 removed
        changed
            .subtasks
            .push(depends(input("new", "Delta"), &["s1", "s2"]));
        let valid = replan(&changed).expect("valid");
        assert_eq!(valid.subtasks.last().expect("new").existing_ref, None);
    }

    #[test]
    fn rerun_only_on_an_ended_unaccepted_subtask() {
        let mut changed = current_as_input();
        changed.subtasks[0].rerun = true; // accepted
        changed.subtasks[1].rerun = true; // ended, unaccepted: fine
        changed.subtasks[2].rerun = true; // not ended
        let result = replan(&changed);
        assert_eq!(
            fields(result.clone()),
            ["subtasks[0].rerun", "subtasks[2].rerun"]
        );
        assert!(message_for(result.clone(), "subtasks[0].rerun").contains("accepted"));
        assert!(message_for(result, "subtasks[2].rerun").contains("not ended"));
    }

    #[test]
    fn rerun_of_a_new_subtask_or_in_a_first_plan_is_refused() {
        let mut new = input("fresh", "Fresh");
        new.rerun = true;
        let mut changed = current_as_input();
        changed.subtasks.push(new.clone());
        assert_eq!(fields(replan(&changed)), ["subtasks[3].rerun"]);
        assert_eq!(fields(first_plan(&plan(vec![new]))), ["subtasks[0].rerun"]);
    }

    // ---- refs ----

    #[test]
    fn new_keys_get_consecutive_refs_in_plan_order() {
        let valid = first_plan(&plan(vec![
            input("z", "Z"),
            depends(input("a", "A"), &["z"]),
        ]))
        .expect("valid");
        let assigned = assign_refs(&valid, &[]);
        assert_eq!(assigned.refs["z"], "s1");
        assert_eq!(assigned.refs["a"], "s2");
        assert_eq!(assigned.body.subtasks[1].reference, "s2");
        assert_eq!(assigned.body.subtasks[1].depends_on, ["s1"]);
    }

    #[test]
    fn refs_are_never_reused() {
        // s2 and s5 were used by earlier versions, even though only s1 is in the current plan.
        let used = ["s1", "s2", "s5", "oddball"].map(str::to_owned);
        let valid = first_plan(&plan(vec![input("x", "X"), input("y", "Y")])).expect("valid");
        let assigned = assign_refs(&valid, &used);
        assert_eq!(assigned.refs["x"], "s6");
        assert_eq!(assigned.refs["y"], "s7");
    }

    #[test]
    fn existing_refs_are_kept_and_new_keys_continue_after_the_highest() {
        let mut changed = current_as_input();
        changed.subtasks.push(input("fresh", "Fresh"));
        let valid = replan(&changed).expect("valid");
        let used = ["s1", "s2", "s3"].map(str::to_owned);
        let assigned = assign_refs(&valid, &used);
        let refs: Vec<_> = assigned
            .body
            .subtasks
            .iter()
            .map(|s| s.reference.as_str())
            .collect();
        assert_eq!(refs, ["s1", "s2", "s3", "s4"]);
        assert_eq!(assigned.refs["fresh"], "s4");
        assert_eq!(assigned.body.subtasks[2].depends_on, ["s1"]);
    }

    #[test]
    fn plan_body_json_round_trips_and_uses_ref_as_the_field_name() {
        let valid = first_plan(&plan(vec![input("a", "A")])).expect("valid");
        let body = assign_refs(&valid, &[]).body;
        let json = body.to_json();
        assert_eq!(json["subtasks"][0]["ref"], "s1");
        assert_eq!(PlanBody::from_json(&json).expect("parse"), body);
        // `rerun` is optional in stored JSON.
        let legacy = serde_json::json!({"subtasks": [{
            "ref": "s1", "title": "A", "brief": "b", "provider": "claude_code",
            "model": null, "depends_on": []
        }]});
        assert!(!PlanBody::from_json(&legacy).expect("parse").subtasks[0].rerun);
    }

    #[test]
    fn input_json_defaults() {
        let parsed: PlanSubtaskInput =
            serde_json::from_str(r#"{"key":"a","title":"A","brief":"b"}"#).expect("parse");
        assert_eq!(parsed.depends_on, Vec::<String>::new());
        assert_eq!(parsed.provider, None);
        assert!(!parsed.rerun);
    }

    // ---- diff ----

    fn body(subtasks: &[(&str, &str, &[&str])]) -> PlanBody {
        PlanBody {
            subtasks: subtasks
                .iter()
                .map(|(reference, title, deps)| PlanSubtask {
                    reference: (*reference).to_owned(),
                    title: (*title).to_owned(),
                    brief: format!("Do {title}."),
                    provider: DEFAULT_PROVIDER.to_owned(),
                    model: None,
                    depends_on: deps.iter().map(|d| (*d).to_owned()).collect(),
                    rerun: false,
                })
                .collect(),
        }
    }

    fn named(reference: &str, title: &str) -> DiffSubtask {
        DiffSubtask {
            reference: reference.to_owned(),
            title: title.to_owned(),
        }
    }

    #[test]
    fn diff_of_equal_plans_is_empty() {
        let plan = body(&[("s1", "A", &[]), ("s2", "B", &["s1"])]);
        assert!(diff(&plan, &plan).is_empty());
    }

    #[test]
    fn diff_lists_added_and_removed_by_ref() {
        let base = body(&[("s1", "A", &[]), ("s2", "B", &[])]);
        let new = body(&[("s1", "A", &[]), ("s3", "C", &[])]);
        let d = diff(&base, &new);
        assert_eq!(d.added, [named("s3", "C")]);
        assert_eq!(d.removed, [named("s2", "B")]);
        assert!(d.changed.is_empty());
        // Adding and removing others does not make s1 "move".
        assert!(d.rerun.is_empty());
    }

    #[test]
    fn diff_names_every_changed_field() {
        let base = body(&[("s1", "A", &[]), ("s2", "B", &[])]);
        let mut new = base.clone();
        new.subtasks[0].title = "A2".to_owned();
        new.subtasks[0].brief = "other".to_owned();
        new.subtasks[0].provider = "codex".to_owned();
        new.subtasks[0].model = Some("opus".to_owned());
        new.subtasks[0].depends_on = vec!["s2".to_owned()];
        let d = diff(&base, &new);
        assert_eq!(
            d.changed,
            [DiffChange {
                reference: "s1".to_owned(),
                title: "A2".to_owned(),
                fields: vec![
                    PlanField::Title,
                    PlanField::Brief,
                    PlanField::Provider,
                    PlanField::Model,
                    PlanField::DependsOn
                ]
            }]
        );
    }

    #[test]
    fn diff_dependency_order_is_not_a_change() {
        let base = body(&[
            ("s1", "A", &[]),
            ("s2", "B", &[]),
            ("s3", "C", &["s1", "s2"]),
        ]);
        let new = body(&[
            ("s1", "A", &[]),
            ("s2", "B", &[]),
            ("s3", "C", &["s2", "s1"]),
        ]);
        assert!(diff(&base, &new).is_empty());
    }

    #[test]
    fn diff_position_means_a_change_of_order_among_shared_subtasks() {
        let base = body(&[("s1", "A", &[]), ("s2", "B", &[]), ("s3", "C", &[])]);
        let new = body(&[("s3", "C", &[]), ("s1", "A", &[]), ("s2", "B", &[])]);
        let d = diff(&base, &new);
        let moved: Vec<_> = d.changed.iter().map(|c| c.reference.as_str()).collect();
        assert_eq!(moved, ["s3", "s1", "s2"]);
        assert!(d.changed.iter().all(|c| c.fields == [PlanField::Position]));

        // A new subtask in front does not move the others.
        let inserted = body(&[
            ("s9", "N", &[]),
            ("s1", "A", &[]),
            ("s2", "B", &[]),
            ("s3", "C", &[]),
        ]);
        let d = diff(&base, &inserted);
        assert_eq!(d.added, [named("s9", "N")]);
        assert!(d.changed.is_empty());
    }

    #[test]
    fn diff_lists_reruns_of_the_new_plan() {
        let base = body(&[("s1", "A", &[]), ("s2", "B", &[])]);
        let mut new = base.clone();
        new.subtasks[1].rerun = true;
        let d = diff(&base, &new);
        assert_eq!(d.rerun, [named("s2", "B")]);
        assert!(d.changed.is_empty());
        assert!(!d.is_empty());
    }

    #[test]
    fn diff_json_uses_ref_and_snake_case_fields() {
        let base = body(&[("s1", "A", &[])]);
        let mut new = base.clone();
        new.subtasks[0].title = "B".to_owned();
        let json = serde_json::to_value(diff(&base, &new)).expect("json");
        assert_eq!(json["changed"][0]["ref"], "s1");
        assert_eq!(json["changed"][0]["fields"][0], "title");
        let back: PlanDiff = serde_json::from_value(json).expect("parse");
        assert_eq!(back.changed.len(), 1);
    }
}
