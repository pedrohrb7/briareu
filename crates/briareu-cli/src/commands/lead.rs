//! `briareu lead`: create a leader orchestration from a JSON file and follow it.

use std::path::{Path, PathBuf};

use briareu_core::api::{ApiResponse, NewLeaderOrchestration};

use super::ConfigArg;
use crate::error::CliError;
use crate::leader;
use crate::session;
use crate::signals::Interrupt;

pub struct LeadArgs {
    pub file: PathBuf,
    /// Start on a dirty working tree (`confirm_dirty`).
    pub yes: bool,
    /// Agents may use git remotes (`allow_git_remotes`).
    pub allow_git_remotes: bool,
    /// Overrides the file's `leader_config` when given.
    pub leader_config: Option<ConfigArg>,
    /// Overrides the file's `workers_config` when given.
    pub workers_config: Option<ConfigArg>,
    pub json: bool,
    pub data_dir: PathBuf,
    pub claude_program: Option<String>,
}

pub async fn execute(args: LeadArgs) -> Result<(), CliError> {
    let mut input = read_input(&args.file).await?;
    input.confirm_dirty |= args.yes;
    input.allow_git_remotes |= args.allow_git_remotes;
    if let Some(source) = args.leader_config {
        input.leader_config = source.into();
    }
    if let Some(source) = args.workers_config {
        input.workers_config = source.into();
    }

    // Handlers first: a signal that arrives while the core opens still ends the run cleanly.
    let mut interrupt = Interrupt::install()
        .map_err(|error| CliError::Internal(format!("cannot install signal handlers: {error}")))?;
    let core = session::open(&args.data_dir, args.claude_program.as_deref()).await?;

    let ended = async {
        let detail = core.create_leader_orchestration(input).await?;
        let first = ApiResponse::CreateLeaderOrchestration(detail.clone());
        leader::drive(&core, detail, first, args.json, &mut interrupt).await
    }
    .await;
    // Whatever happened, the leader and the workers are stopped and the directory is released.
    core.shutdown().await;
    leader::finish(&ended?)
}

async fn read_input(file: &Path) -> Result<NewLeaderOrchestration, CliError> {
    let text = tokio::fs::read_to_string(file)
        .await
        .map_err(|error| CliError::Input(format!("cannot read {}: {error}", file.display())))?;
    serde_json::from_str(&text).map_err(|error| {
        CliError::Input(format!(
            "{} is not a valid leader orchestration: {error}",
            file.display()
        ))
    })
}
