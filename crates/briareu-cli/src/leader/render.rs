//! Text for the parts of a leader orchestration: plans, questions, summaries, checks. Every
//! function returns plain lines; the caller prints them through `print_lines`, which escapes
//! control characters.

use briareu_core::api::{
    CheckState, CheckView, CleanupReport, OrchestrationStage, Party, PlanField, PlanStatus,
    PlanVersionView, QuestionView, ReviewSummaryView, SubtaskStatus, SubtaskView, SummaryVerdict,
};

use crate::format;

/// Width of the ref column (`s12`).
const REF_WIDTH: usize = 4;

pub const fn stage(stage: OrchestrationStage) -> &'static str {
    match stage {
        OrchestrationStage::Planning => "planning",
        OrchestrationStage::AwaitingApproval => "awaiting approval",
        OrchestrationStage::Running => "running",
        OrchestrationStage::Reviewing => "reviewing",
        OrchestrationStage::AwaitingReview => "awaiting review",
        OrchestrationStage::Completed => "completed",
        OrchestrationStage::Cancelled => "cancelled",
        OrchestrationStage::LeaderStopped => "leader stopped",
        OrchestrationStage::Interrupted => "interrupted",
    }
}

pub const fn subtask_status(status: SubtaskStatus) -> &'static str {
    match status {
        SubtaskStatus::Planned => "planned",
        SubtaskStatus::Ready => "ready",
        SubtaskStatus::Active => "active",
        SubtaskStatus::Succeeded => "succeeded",
        SubtaskStatus::Accepted => "accepted",
        SubtaskStatus::Conflict => "conflict",
        SubtaskStatus::Failed => "failed",
        SubtaskStatus::Cancelled => "cancelled",
        SubtaskStatus::Interrupted => "interrupted",
        SubtaskStatus::Removed => "removed",
    }
}

const fn plan_status(status: PlanStatus) -> &'static str {
    match status {
        PlanStatus::Pending => "pending",
        PlanStatus::Approved => "approved",
        PlanStatus::Rejected => "rejected",
        PlanStatus::Edited => "edited",
        PlanStatus::Superseded => "superseded",
    }
}

const fn field(field: PlanField) -> &'static str {
    match field {
        PlanField::Title => "title",
        PlanField::Brief => "brief",
        PlanField::Provider => "provider",
        PlanField::Model => "model",
        PlanField::DependsOn => "dependencies",
        PlanField::Position => "order",
    }
}

/// The first ten characters of a commit id.
pub fn commit(id: &str) -> String {
    id.chars().take(10).collect()
}

/// `s1 Add model`, the title cut to one line.
pub fn subtask_label(subtask: &SubtaskView) -> String {
    format!(
        "{} {}",
        subtask.reference,
        format::one_line(&subtask.title, 60)
    )
}

/// `text` as lines indented by `pad`.
pub fn indented(text: &str, pad: &str) -> Vec<String> {
    text.trim_end()
        .lines()
        .map(|line| {
            if line.is_empty() {
                String::new()
            } else {
                format!("{pad}{line}")
            }
        })
        .collect()
}

/// `v2 by the leader (pending, replan of v1)`, to follow the word "plan".
pub fn plan_title(plan: &PlanVersionView) -> String {
    let author = match plan.author {
        Party::Leader => "the leader",
        Party::User => "you",
    };
    let mut notes = vec![plan_status(plan.status).to_owned()];
    if let Some(base) = plan.based_on {
        notes.push(format!("replan of v{base}"));
    }
    if let Some(from) = plan.edits_version {
        notes.push(format!("your edit of v{from}"));
    }
    format!("v{} by {author} ({})", plan.version, notes.join(", "))
}

/// The rationale, the changes against the plan it replaces and every subtask in full.
pub fn plan_lines(plan: &PlanVersionView) -> Vec<String> {
    let mut lines = Vec::new();
    if !plan.rationale.trim().is_empty() {
        lines.push("  Rationale:".to_owned());
        lines.extend(indented(&plan.rationale, "    "));
    }
    if let Some(diff) = plan.diff.as_ref() {
        let mut parts = Vec::new();
        let names = |items: &[briareu_core::api::DiffSubtask]| {
            items
                .iter()
                .map(|item| format!("{} {}", item.reference, format::one_line(&item.title, 60)))
                .collect::<Vec<_>>()
                .join(", ")
        };
        if !diff.added.is_empty() {
            parts.push(format!("added {}", names(&diff.added)));
        }
        if !diff.removed.is_empty() {
            parts.push(format!("removed {}", names(&diff.removed)));
        }
        for change in &diff.changed {
            let fields: Vec<&str> = change.fields.iter().map(|f| field(*f)).collect();
            parts.push(format!(
                "changed {} {} ({})",
                change.reference,
                format::one_line(&change.title, 60),
                fields.join(", ")
            ));
        }
        if !diff.rerun.is_empty() {
            parts.push(format!("runs again {}", names(&diff.rerun)));
        }
        if parts.is_empty() {
            lines.push("  Changes: none".to_owned());
        } else {
            lines.push("  Changes:".to_owned());
            lines.extend(parts.into_iter().map(|part| format!("    {part}")));
        }
    }
    if plan.subtasks.is_empty() {
        lines.push("  Subtasks: none".to_owned());
    } else {
        lines.push("  Subtasks:".to_owned());
    }
    for subtask in &plan.subtasks {
        let mut head = format!(
            "    {:<REF_WIDTH$}{}",
            subtask.reference,
            format::one_line(&subtask.title, 80)
        );
        if !subtask.depends_on.is_empty() {
            head.push_str(&format!(" (after {})", subtask.depends_on.join(", ")));
        }
        head.push_str(&format!(
            " [{}{}]",
            subtask.provider,
            subtask
                .model
                .as_deref()
                .map_or_else(String::new, |model| format!(" {model}"))
        ));
        if subtask.rerun {
            head.push_str(" runs again");
        }
        lines.push(head);
        lines.extend(indented(&subtask.brief, "        "));
        if subtask.brief_truncated {
            lines.push("        (the brief is cut here; the desktop app shows all of it)".into());
        }
    }
    lines
}

/// A question in full: the text, its context, the leader's suggestion and what it is about.
pub fn question_lines(question: &QuestionView, about: Option<&QuestionView>) -> Vec<String> {
    let mut lines = Vec::new();
    if let Some(about) = about {
        let asker = about.asked_by.subtask_ref.as_deref().unwrap_or("a worker");
        lines.push(format!("  About {} from {asker}:", about.reference));
        lines.extend(indented(&about.question, "    > "));
    }
    lines.extend(indented(&question.question, "  "));
    if let Some(context) = question.context.as_deref().filter(|c| !c.trim().is_empty()) {
        lines.push("  Context:".to_owned());
        lines.extend(indented(context, "    "));
    }
    if let Some(suggestion) = question
        .suggestion
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        lines.push("  The leader suggests:".to_owned());
        lines.extend(indented(suggestion, "    "));
    }
    lines
}

/// What a check ran and how each command ended.
pub fn check_lines(check: &CheckView) -> Vec<String> {
    let state = match check.state {
        CheckState::Running => "running",
        CheckState::Finished => "finished",
        CheckState::Cancelled => "cancelled",
        CheckState::Interrupted => "interrupted",
    };
    let mut lines = vec![format!(
        "  {} {state}: {} command(s)",
        check.reference,
        check.commands.len()
    )];
    if check.results.is_empty() {
        lines.extend(
            check
                .commands
                .iter()
                .map(|command| format!("    $ {}", format::one_line(command, 120))),
        );
    }
    for result in &check.results {
        let end = match (result.exit_code, result.signal) {
            _ if result.timed_out => "timed out".to_owned(),
            (Some(code), _) => format!("exit {code}"),
            (None, Some(signal)) => format!("signal {signal}"),
            (None, None) => "no exit status".to_owned(),
        };
        lines.push(format!(
            "    $ {} - {end}, {}",
            format::one_line(&result.command, 120),
            format::duration(result.duration_ms)
        ));
    }
    lines
}

/// A summary in full: what each subtask did, the checks behind it, known issues and files.
pub fn summary_lines(summary: &ReviewSummaryView, checks: &[&CheckView]) -> Vec<String> {
    let mut lines = Vec::new();
    if let Some(verdict) = summary.body.verdict {
        lines.push(format!("  Verdict: {}", verdict_words(verdict)));
    }
    lines.push(format!(
        "  Recommendation: {}",
        format::one_line(&summary.body.recommendation, 200)
    ));
    if !summary.body.subtasks.is_empty() {
        lines.push("  Subtasks:".to_owned());
        for item in &summary.body.subtasks {
            lines.push(format!(
                "    {:<REF_WIDTH$}{}",
                item.reference,
                format::one_line(&item.title, 80)
            ));
            lines.extend(indented(&item.summary, "        "));
        }
    }
    if !checks.is_empty() {
        lines.push("  Checks:".to_owned());
        for check in checks {
            lines.extend(check_lines(check).into_iter().map(|l| format!("  {l}")));
        }
    }
    lines.push("  Known issues:".to_owned());
    lines.extend(indented(
        if summary.body.known_issues.trim().is_empty() {
            "none"
        } else {
            &summary.body.known_issues
        },
        "    ",
    ));
    lines.push(format!("  Changed files: {}", summary.changed_files.len()));
    lines.extend(
        summary
            .changed_files
            .iter()
            .map(|file| match (file.added, file.removed) {
                (Some(added), Some(removed)) => {
                    format!("    {} {} +{added} -{removed}", file.status, file.path)
                }
                _ => format!("    {} {}", file.status, file.path),
            }),
    );
    lines
}

fn verdict_words(verdict: SummaryVerdict) -> &'static str {
    match verdict {
        SummaryVerdict::Ready => "ready to merge",
        SummaryVerdict::ReadyWithIssues => "ready, with known issues",
        SummaryVerdict::NotReady => "not ready to merge",
    }
}

/// `cleanup: 2 worktrees removed, 1 branch deleted`, then one line per error.
pub fn cleanup_lines(report: &CleanupReport) -> Vec<String> {
    let mut lines = vec![format!(
        "cleanup: {} worktree(s) removed, {} branch(es) deleted, {} error(s)",
        report.removed_worktrees.len(),
        report.deleted_branches.len(),
        report.errors.len()
    )];
    lines.extend(report.errors.iter().map(|error| {
        format!(
            "  {}: {}",
            error.target,
            format::one_line(&error.message, 200)
        )
    }));
    lines
}
