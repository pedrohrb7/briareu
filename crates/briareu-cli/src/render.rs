//! Human text for an orchestration: the final summary of `run` and the page of `show`.

use std::collections::HashMap;

use briareu_core::api::{
    OrchestrationDetail, OrchestrationMode, SubagentRefusal, TaskId, WorkerId, WorkerRole,
    WorkerView,
};

use crate::apply_text;
use crate::first_commit_text;
use crate::format;
use crate::leader::Model;

/// The slug of every task (manual orchestrations) and subtask (leader orchestrations).
fn tasks_by_id(detail: &OrchestrationDetail) -> HashMap<TaskId, &str> {
    detail
        .tasks
        .iter()
        .map(|task| (task.id, task.slug.as_str()))
        .chain(
            detail
                .subtasks
                .iter()
                .map(|subtask| (subtask.id, subtask.slug.as_str())),
        )
        .collect()
}

fn slug<'a>(tasks: &HashMap<TaskId, &'a str>, worker: &WorkerView) -> &'a str {
    if worker.role == WorkerRole::Leader {
        return "leader";
    }
    worker
        .task_id
        .as_ref()
        .and_then(|id| tasks.get(id))
        .copied()
        .unwrap_or("?")
}

/// The table at the end of `run`: one row per worker, then the totals and the worktree root.
pub fn run_summary(detail: &OrchestrationDetail, worktree_root: &str) -> Vec<String> {
    let tasks = tasks_by_id(detail);
    let header = ["WORKER", "STATE", "TOKENS", "COST", "FILES", "DENIALS"];
    let mut rows: Vec<[String; 6]> = vec![header.map(str::to_owned)];
    for worker in &detail.workers {
        rows.push([
            slug(&tasks, worker).to_owned(),
            worker.state.to_string(),
            format::tokens(&worker.usage),
            format::worker_cost(worker.cost_usd, worker.cost_final),
            worker
                .changed_files
                .as_ref()
                .map_or_else(|| "-".to_owned(), |files| files.len().to_string()),
            worker.denials.len().to_string(),
        ]);
    }
    let widths: Vec<usize> = (0..header.len())
        .map(|column| rows.iter().map(|row| row[column].len()).max().unwrap_or(0))
        .collect();

    let mut lines = vec![
        String::new(),
        format!("Summary of {}", detail.summary.short_id),
    ];
    for row in &rows {
        let cells: Vec<String> = row
            .iter()
            .zip(&widths)
            .map(|(cell, width)| format!("{cell:<width$}"))
            .collect();
        lines.push(format!("  {}", cells.join("  ").trim_end()));
    }
    for worker in &detail.workers {
        if let Some(failure) = &worker.failure {
            lines.push(format!(
                "  {}: {}",
                slug(&tasks, worker),
                format::failure(failure)
            ));
            if let Some(advice) = format::failure_advice(failure) {
                lines.push(format!("  {}: hint: {advice}", slug(&tasks, worker)));
            }
        }
        for hint in &worker.hints {
            lines.push(format!(
                "  {}: hint: {}",
                slug(&tasks, worker),
                format::hint(hint)
            ));
        }
    }
    lines.extend(apply_text::notices_section(detail));
    let totals = &detail.summary.totals;
    lines.push(format!(
        "Total: {} workers ({}); tokens {}, cache {}; cost {}",
        detail.workers.len(),
        format::counts(&detail.summary.worker_counts),
        format::total_tokens(totals),
        format::cache(&totals.usage),
        format::total_cost(totals),
    ));
    lines.push(format!("Worktrees: {worktree_root}"));
    lines
}

/// A subagent the guard refused, read from a worker's log (`SubagentRefused`).
pub struct Refusal {
    pub worker: WorkerId,
    pub agent: String,
    pub reason: SubagentRefusal,
}

/// Everything `show` prints for one orchestration, with the subagents the guard refused (they
/// live in the workers' logs).
pub fn show(detail: &OrchestrationDetail, refusals: &[Refusal]) -> Vec<String> {
    let tasks = tasks_by_id(detail);
    let summary = &detail.summary;
    let mut lines = vec![
        format!("Orchestration {} ({})", summary.id, summary.short_id),
        format!("Goal:        {}", summary.goal),
        format!(
            "State:       {}",
            format::orchestration_state(summary.state)
        ),
        format!("Repository:  {}", summary.repo_path),
    ];
    if summary.repo_missing {
        lines.push("             (the repository directory no longer exists)".to_owned());
    }
    // The base is the first commit Briareu made at the user's request (rule 76).
    let first_commit = summary.first_commit.as_ref();
    let base_is_first_commit =
        first_commit.is_some_and(|brief| brief.commit == summary.base_commit);
    lines.push(format!(
        "Base:        {} on {}{}{}",
        summary.base_commit,
        summary.base_ref.as_deref().unwrap_or("(detached HEAD)"),
        if base_is_first_commit {
            first_commit_text::BASE_LABEL
        } else {
            ""
        },
        if summary.dirty_at_start {
            " (started on a dirty working tree)"
        } else {
            ""
        }
    ));
    if let Some(brief) = first_commit {
        lines.push(format!(
            "             {}",
            first_commit_text::activity_line(brief)
        ));
    }
    lines.push(format!("Permissions: {}", summary.permission_mode));
    lines.push(format!(
        "Config:      {}",
        format::config_sources(&summary.config)
    ));
    lines.push(format!(
        "Git remotes: {}",
        apply_text::git_remotes(summary.allow_git_remotes)
    ));
    lines.push(format!(
        "Allowlist:   {}",
        if summary.allowed_commands.is_empty() {
            "(none)".to_owned()
        } else {
            summary.allowed_commands.join(", ")
        }
    ));
    lines.push(format!(
        "Concurrency: {}    Model: {}",
        summary.concurrency,
        summary.model.as_deref().unwrap_or("(default)")
    ));
    lines.push(format!(
        "Created:     {}",
        format::timestamp(summary.created_at)
    ));
    if let Some(finished) = summary.finished_at {
        lines.push(format!("Finished:    {}", format::timestamp(finished)));
    }
    lines.push(format!(
        "Workers:     {}",
        format::counts(&summary.worker_counts)
    ));
    let totals = &summary.totals;
    lines.push(format!(
        "Totals:      tokens {}, cache {}; cost {}",
        format::total_tokens(totals),
        format::cache(&totals.usage),
        format::total_cost(totals)
    ));

    if summary.mode == OrchestrationMode::Leader {
        lines.push(String::new());
        lines.extend(Model::from_detail(detail).show_sections());
    }

    lines.push(String::new());
    lines.extend(apply_text::applied_section(detail));
    let notices = apply_text::notices_section(detail);
    if !notices.is_empty() {
        lines.push(String::new());
        lines.extend(notices);
    }

    for worker in &detail.workers {
        lines.push(String::new());
        lines.extend(worker_block(&tasks, worker, refusals));
    }
    lines
}

fn worker_block(
    tasks: &HashMap<TaskId, &str>,
    worker: &WorkerView,
    refusals: &[Refusal],
) -> Vec<String> {
    let mut lines = vec![format!(
        "Worker {} - {} ({})",
        slug(tasks, worker),
        worker.title,
        worker.id
    )];
    let mut state = worker.state.to_string();
    if let Some(failure) = &worker.failure {
        state.push_str(&format!(" - {}", format::failure(failure)));
    }
    lines.push(format!("  state:     {state}"));
    if let Some(advice) = worker.failure.as_ref().and_then(format::failure_advice) {
        lines.push(format!("  hint:      {advice}"));
    }
    for hint in &worker.hints {
        lines.push(format!("  hint:      {}", format::hint(hint)));
    }
    lines.push(format!("  branch:    {}", worker.branch));
    lines.push(format!("  worktree:  {}", worker.worktree_path));
    lines.extend(format::loaded_lines(
        worker.config_source,
        worker.loaded.as_ref(),
    ));
    for refusal in refusals.iter().filter(|r| r.worker == worker.id) {
        lines.push(format!(
            "  {}",
            format::subagent_refused(&refusal.agent, refusal.reason)
        ));
    }
    lines.push(format!(
        "  model:     {}",
        worker.model.as_deref().unwrap_or("(default)")
    ));
    if let Some(started) = worker.started_at {
        let mut text = format::timestamp(started);
        if let Some(ended) = worker.ended_at {
            text.push_str(&format!(
                ", ran {}",
                format::duration(ended.saturating_sub(started))
            ));
        }
        lines.push(format!("  started:   {text}"));
    }
    if let Some(exit) = &worker.exit {
        let text = match (exit.code, exit.signal) {
            (Some(code), _) => format!("code {code}"),
            (None, Some(signal)) => format!("signal {signal}"),
            (None, None) => "unknown".to_owned(),
        };
        lines.push(format!("  exit:      {text}"));
    }
    let estimate = if worker.usage_final { "" } else { " (est.)" };
    lines.push(format!(
        "  tokens:    {}, cache {}{estimate}",
        format::tokens(&worker.usage),
        format::cache(&worker.usage)
    ));
    lines.push(format!(
        "  cost:      {}",
        format::worker_cost(worker.cost_usd, worker.cost_final)
    ));
    if let Some(step) = &worker.last_step {
        lines.push(format!("  last step: {}", format::last_step(step)));
    }
    match &worker.changed_files {
        None => lines.push("  changed:   (not computed)".to_owned()),
        Some(files) => {
            lines.push(format!("  changed:   {} file(s)", files.len()));
            for file in files {
                lines.push(file_line(
                    &file.status,
                    &file.path,
                    file.old_path.as_deref(),
                    None,
                ));
            }
        }
    }
    lines.push(format!("  denials:   {}", worker.denials.len()));
    for denial in &worker.denials {
        lines.push(format!(
            "    {}: {}",
            denial.tool,
            format::one_line(&denial.summary, 200)
        ));
    }
    lines
}

/// One changed-file line: the status word, the path (a rename reads `old -> new`) and the line
/// counts when known. Paths come from the repository, so they pass through `terminal_safe`.
pub(crate) fn file_line(
    status: &impl std::fmt::Display,
    path: &str,
    old_path: Option<&str>,
    counts: Option<(u64, u64)>,
) -> String {
    let path = format::terminal_safe(path);
    let mut line = match old_path {
        Some(old) => format!("    {status} {} -> {path}", format::terminal_safe(old)),
        None => format!("    {status} {path}"),
    };
    if let Some((added, removed)) = counts {
        line.push_str(&format!(" +{added} -{removed}"));
    }
    line
}

#[cfg(test)]
mod tests {
    use super::file_line;

    #[test]
    fn a_renamed_file_reads_old_arrow_new_with_counts_and_safe_paths() {
        assert_eq!(
            file_line(&"renamed", "src/b.rs", Some("src/a.rs"), Some((3, 1))),
            "    renamed src/a.rs -> src/b.rs +3 -1"
        );
        assert_eq!(file_line(&"added", "x.rs", None, None), "    added x.rs");
        let line = file_line(&"renamed", "n\u{1b}[31m", Some("o\u{1b}[2J"), None);
        assert!(!line.contains('\u{1b}'), "{line:?}");
    }
}
