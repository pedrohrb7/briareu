//! Human text for an orchestration: the final summary of `run` and the page of `show`.

use std::collections::HashMap;

use orquestra_core::api::{OrchestrationDetail, OrchestrationMode, TaskId, WorkerRole, WorkerView};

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
        }
        for hint in &worker.hints {
            lines.push(format!(
                "  {}: hint: {}",
                slug(&tasks, worker),
                format::hint(hint)
            ));
        }
    }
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

/// Everything `show` prints for one orchestration.
pub fn show(detail: &OrchestrationDetail) -> Vec<String> {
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
    lines.push(format!(
        "Base:        {} on {}{}",
        summary.base_commit,
        summary.base_ref.as_deref().unwrap_or("(detached HEAD)"),
        if summary.dirty_at_start {
            " (started on a dirty working tree)"
        } else {
            ""
        }
    ));
    lines.push(format!("Permissions: {}", summary.permission_mode));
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

    for worker in &detail.workers {
        lines.push(String::new());
        lines.extend(worker_block(&tasks, worker));
    }
    lines
}

fn worker_block(tasks: &HashMap<TaskId, &str>, worker: &WorkerView) -> Vec<String> {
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
    for hint in &worker.hints {
        lines.push(format!("  hint:      {}", format::hint(hint)));
    }
    lines.push(format!("  branch:    {}", worker.branch));
    lines.push(format!("  worktree:  {}", worker.worktree_path));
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
                lines.push(format!("    {} {}", file.status, file.path));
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
