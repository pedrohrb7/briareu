//! `orquestra run`: create an orchestration from a JSON file and follow it to the end.

use std::path::{Path, PathBuf};

use orquestra_core::api::{
    EntryScope, NewOrchestration, Orquestra, StreamMessage, SubscribeRequest,
};

use super::{print_json, print_lines};
use crate::error::CliError;
use crate::format;
use crate::progress::Progress;
use crate::render;
use crate::session;
use crate::signals::Interrupt;

pub struct RunArgs {
    pub file: PathBuf,
    /// Start on a dirty working tree (`confirm_dirty`).
    pub yes: bool,
    /// One `StreamMessage` per line on stdout, nothing else.
    pub json: bool,
    pub data_dir: PathBuf,
    pub claude_program: Option<String>,
}

pub async fn execute(args: RunArgs) -> Result<(), CliError> {
    let mut input = read_input(&args.file).await?;
    input.confirm_dirty |= args.yes;

    // Handlers first: a signal that arrives while the core opens still ends the run cleanly.
    let mut interrupt = Interrupt::install()
        .map_err(|error| CliError::Internal(format!("cannot install signal handlers: {error}")))?;
    let core = session::open(&args.data_dir, args.claude_program.as_deref()).await?;

    let result = follow(&core, input, args.json, &mut interrupt).await;
    // Whatever happened, workers are stopped and the data directory is released.
    core.shutdown().await;
    match result {
        Ok(Outcome::Finished {
            all_succeeded: true,
        }) => Ok(()),
        Ok(Outcome::Finished { .. }) => Err(CliError::WorkersFailed),
        Ok(Outcome::Interrupted) => {
            eprintln!(
                "orquestra: interrupted; running workers were stopped and are marked interrupted"
            );
            Err(CliError::Interrupted)
        }
        Err(error) => Err(error),
    }
}

enum Outcome {
    Finished { all_succeeded: bool },
    Interrupted,
}

async fn read_input(file: &Path) -> Result<NewOrchestration, CliError> {
    let text = tokio::fs::read_to_string(file)
        .await
        .map_err(|error| CliError::Input(format!("cannot read {}: {error}", file.display())))?;
    serde_json::from_str(&text).map_err(|error| {
        CliError::Input(format!(
            "{} is not a valid orchestration: {error}",
            file.display()
        ))
    })
}

async fn follow(
    core: &Orquestra,
    input: NewOrchestration,
    json: bool,
    interrupt: &mut Interrupt,
) -> Result<Outcome, CliError> {
    let created = core.create_orchestration(input).await?;
    let worktree_root = core.app_info().await?.host.worktrees_dir;
    let id = created.summary.id;
    let mut progress = Progress::new(&created);
    let mut subscription = core
        .subscribe(SubscribeRequest {
            from: created.cursor,
            entries: EntryScope::Orchestration { id },
        })
        .await?;

    if !json {
        print_lines(&header(&created, &worktree_root))?;
    }
    while !progress.all_final() {
        let message: StreamMessage = tokio::select! {
            () = interrupt.wait() => return Ok(Outcome::Interrupted),
            message = subscription.next() => message.ok_or_else(|| {
                CliError::Internal("the event stream ended before every worker finished".to_owned())
            })?,
        };
        // `progress` also decides when to stop, so it sees every message in either mode.
        let lines = progress.apply(&message);
        if json {
            print_json(&message)?;
        } else {
            print_lines(&lines)?;
        }
    }

    let detail = core.get_orchestration(id).await?;
    if !json {
        print_lines(&render::run_summary(
            &detail,
            &format!("{worktree_root}/{}", detail.summary.short_id),
        ))?;
    }
    let all_succeeded = detail
        .workers
        .iter()
        .all(|worker| worker.state == orquestra_core::api::WorkerState::Succeeded);
    Ok(Outcome::Finished { all_succeeded })
}

fn header(detail: &orquestra_core::api::OrchestrationDetail, worktree_root: &str) -> Vec<String> {
    let summary = &detail.summary;
    vec![
        format!(
            "Orchestration {}: {}",
            summary.short_id,
            format::one_line(&summary.goal, 120)
        ),
        format!(
            "{} worker(s), concurrency {}, base {} on {}; worktrees under {worktree_root}/{}",
            detail.workers.len(),
            summary.concurrency,
            summary.base_commit.chars().take(10).collect::<String>(),
            summary.base_ref.as_deref().unwrap_or("(detached HEAD)"),
            summary.short_id,
        ),
    ]
}
