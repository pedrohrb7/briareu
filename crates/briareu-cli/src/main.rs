//! `briareu`: headless entry point to the Briareu core.
//!
//! Wiring only: argument parsing, the runtime, and the exit code. Each command lives in
//! `commands/` and reaches the core through `briareu_core::api`.

mod apply_text;
mod commands;
mod data_dir;
mod diff_text;
mod entry;
mod error;
mod first_commit_text;
mod format;
mod leader;
mod progress;
mod render;
mod session;
mod signals;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand};

use commands::ConfigArg;
use commands::apply::ApplyArgs;
use commands::first_commit::FirstCommitArgs;
use commands::lead::LeadArgs;
use commands::replay::ProviderArg;
use commands::run::RunArgs;
use error::{CliError, EXIT_INTERNAL};

/// Exit codes: 0 every worker succeeded (or a leader orchestration ended well); 1 a worker did not
/// succeed, or a leader orchestration was cancelled; 2 invalid input, repository
/// error, unconfirmed dirty working tree, unknown id, an apply or undo that cannot start, or an
/// apply that left conflicts unapplied; 3 the data directory is in use by another
/// Briareu process; 4 the data directory cannot be opened, an apply failed and was rolled back, a
/// git call timed out, or the core failed; 130 interrupted. A closed stdout (`briareu ... | head`) is also 0 for list,
/// show, log and replay, and 130 for run, lead and resume (the workers are stopped and marked
/// interrupted) unless the work had already ended.
#[derive(Parser)]
#[command(name = "briareu", version, about, verbatim_doc_comment)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Args)]
struct DataDirArg {
    /// The data directory. Default: $BRIAREU_DATA_DIR, else the desktop app's folder
    /// (`dev.briareu.desktop` under the local data directory).
    #[arg(long, value_name = "DIR")]
    data_dir: Option<PathBuf>,
}

#[derive(Subcommand)]
enum Command {
    /// Parse a recorded agent stream (one JSON object per line) and print the canonical events
    /// as JSON lines. Lines that fail to parse are reported on stderr and make the exit code 1.
    Replay {
        #[arg(long, value_enum)]
        provider: ProviderArg,
        /// The recorded stream file.
        file: PathBuf,
    },
    /// Create an orchestration from a JSON file and follow it until every worker is final.
    /// Ctrl-C stops the workers (they end interrupted) and exits with 130.
    Run {
        /// The orchestration as JSON (goal, repo_path, tasks, ...).
        file: PathBuf,
        /// Start even when the repository has uncommitted changes.
        #[arg(long)]
        yes: bool,
        /// Let the agents use git remotes (push, pull, fetch, clone, ...) in this orchestration.
        /// Off by default; the same as `allow_git_remotes` in the file.
        #[arg(long)]
        allow_git_remotes: bool,
        /// Which configuration the workers load: `isolated` (the repository's own settings
        /// only) or `mine` (your Claude Code configuration, as in your terminal). Overrides
        /// `workers_config` in the file; both default to isolated.
        #[arg(long, value_enum, value_name = "SOURCE")]
        workers_config: Option<ConfigArg>,
        /// Print one stream message as JSON per line on stdout, and nothing else.
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        data: DataDirArg,
        /// The agent program to launch instead of `claude`.
        #[arg(long, value_name = "PROGRAM")]
        claude_program: Option<String>,
    },
    /// Create a leader orchestration from a JSON file and follow it: the leader plans, you
    /// approve, answer and review from a prompt (or, with --json, from a script). Ctrl-C stops
    /// the leader and the workers (they end interrupted) and exits with 130; `resume` continues.
    Lead {
        /// The leader orchestration as JSON (goal, repo_path, leader, ...).
        file: PathBuf,
        /// Start even when the repository has uncommitted changes.
        #[arg(long)]
        yes: bool,
        /// Let the agents use git remotes (push, pull, fetch, clone, ...) in this orchestration.
        /// Off by default; the same as `allow_git_remotes` in the file.
        #[arg(long)]
        allow_git_remotes: bool,
        /// Which configuration the leader loads: `isolated` or `mine`. Overrides
        /// `leader_config` in the file; both default to isolated.
        #[arg(long, value_enum, value_name = "SOURCE")]
        leader_config: Option<ConfigArg>,
        /// Which configuration the workers load: `isolated` (the repository's own settings
        /// only) or `mine` (your Claude Code configuration, as in your terminal). Overrides
        /// `workers_config` in the file; both default to isolated.
        #[arg(long, value_enum, value_name = "SOURCE")]
        workers_config: Option<ConfigArg>,
        /// Print one stream message as JSON per line on stdout; each stdin line is an
        /// ApiRequest, answered as {"response": ...}.
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        data: DataDirArg,
        /// The agent program to launch instead of `claude`.
        #[arg(long, value_name = "PROGRAM")]
        claude_program: Option<String>,
    },
    /// Open an existing leader orchestration in the same loop as `lead`. After an interruption
    /// or a stopped leader, the `restart` command starts the leader again.
    Resume {
        /// The orchestration id, or the 8-character short id `list` prints.
        id: String,
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        data: DataDirArg,
        /// The agent program to launch instead of `claude`.
        #[arg(long, value_name = "PROGRAM")]
        claude_program: Option<String>,
    },
    /// Put an orchestration's finished work into your folder as uncommitted changes. Without
    /// `--yes` it prints what would change and writes nothing. Works for any orchestration,
    /// manual or with a leader, running or completed. Exit 0 when previewed or applied, 2 when
    /// conflicts were left unapplied.
    Apply {
        /// The orchestration id, or the 8-character short id `list` prints.
        id: String,
        /// Manual orchestrations: the result to apply, as a task slug, a worker id or the
        /// task's position (1, 2, ...).
        #[arg(long, value_name = "WORKER")]
        worker: Option<String>,
        /// Write the changes (the preview is printed first).
        #[arg(long)]
        yes: bool,
        /// With `--yes`: write conflict markers where both of you changed the same lines, and
        /// keep your version of the other conflicts, instead of writing nothing.
        #[arg(long)]
        conflict_markers: bool,
        /// Print the preview, or with `--yes` the outcome, as JSON.
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        data: DataDirArg,
    },
    /// Make the first commit of a folder that is not a git repository or has no commits: the
    /// only commit Briareu ever makes on your branch. Without `--yes` it prints what the commit
    /// would hold (files, what to check first, the name and email) and writes nothing. With
    /// `--yes` it makes exactly the commit it printed; if the folder changed meanwhile, it
    /// writes nothing and prints the new preview. Exit 0 when previewed or committed, 2 when
    /// refused or nothing was written, 4 when the commit failed (no commit was made).
    FirstCommit {
        /// The folder to commit (a project folder, not your home folder).
        folder: PathBuf,
        /// List every file instead of the top-level summary.
        #[arg(long)]
        all: bool,
        /// Print the preview, or with `--yes` the outcome too, as one JSON object.
        #[arg(long)]
        json: bool,
        /// Make the commit.
        #[arg(long)]
        yes: bool,
        /// The name for this commit, instead of the one git is configured with. Used for this
        /// commit only.
        #[arg(long, value_name = "NAME")]
        name: Option<String>,
        /// The email for this commit, instead of the one git is configured with. Used for this
        /// commit only.
        #[arg(long, value_name = "EMAIL")]
        email: Option<String>,
        /// With `--yes`: you checked the files listed under "Check these first". Needed when
        /// anything is listed, and never implied by another flag.
        #[arg(long)]
        files_checked: bool,
        #[command(flatten)]
        data: DataDirArg,
    },
    /// Take the latest apply of an orchestration back. Without `--yes` it prints what it would
    /// revert and changes nothing. Files you changed after the apply are left as they are and
    /// listed.
    Undo {
        /// The orchestration id, or the 8-character short id `list` prints.
        id: String,
        /// Undo now.
        #[arg(long)]
        yes: bool,
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        data: DataDirArg,
    },
    /// List the recorded orchestrations, newest first.
    List {
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        data: DataDirArg,
    },
    /// Show one orchestration with its workers, totals, branches, changed files and denials.
    /// With `--diff`, show the code changes of a result instead.
    Show {
        /// The orchestration id, or the 8-character short id `list` prints.
        id: String,
        /// Print the code changes of one result: `branch` (the latest review summary), a
        /// subtask ref such as `s2` (the accepted attempt), a task slug, a worker id or a
        /// 1-based task position. Every changed file is printed unless `--file` names one.
        #[arg(long, value_name = "WHAT")]
        diff: Option<String>,
        /// With `--diff`: only this file of the result's list.
        #[arg(long, value_name = "PATH", requires = "diff")]
        file: Option<String>,
        /// With `--diff`: the whole file instead of the changes with their context (up to
        /// 20,000 lines).
        #[arg(long, requires = "diff")]
        whole: bool,
        /// Print the orchestration, or with `--diff` one object per file, as JSON.
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        data: DataDirArg,
    },
    /// Print every log entry of a worker in full.
    Log {
        /// The worker id (`show` lists them).
        worker_id: String,
        /// Print the raw stdout lines of the agent instead of the parsed entries.
        #[arg(long)]
        raw: bool,
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        data: DataDirArg,
    },
}

fn main() -> ExitCode {
    match Cli::parse().command {
        Command::Replay { provider, file } => commands::replay::execute(provider, &file),
        command => run_with_core(command),
    }
}

/// Builds the runtime the core's workers run on and runs one command on it.
fn run_with_core(command: Command) -> ExitCode {
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            error::notice(format_args!(
                "briareu: cannot start the async runtime: {error}"
            ));
            return ExitCode::from(EXIT_INTERNAL);
        }
    };
    match runtime.block_on(execute(command)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => error.into_exit_code(),
    }
}

async fn execute(command: Command) -> Result<(), CliError> {
    match command {
        Command::Replay { .. } => Err(CliError::Internal("replay does not use the core".into())),
        Command::Run {
            file,
            yes,
            allow_git_remotes,
            workers_config,
            json,
            data,
            claude_program,
        } => {
            let data_dir = data_dir::resolve(data.data_dir)?;
            commands::run::execute(RunArgs {
                file,
                yes,
                allow_git_remotes,
                workers_config,
                json,
                data_dir,
                claude_program,
            })
            .await
        }
        Command::Lead {
            file,
            yes,
            allow_git_remotes,
            leader_config,
            workers_config,
            json,
            data,
            claude_program,
        } => {
            let data_dir = data_dir::resolve(data.data_dir)?;
            commands::lead::execute(LeadArgs {
                file,
                yes,
                allow_git_remotes,
                leader_config,
                workers_config,
                json,
                data_dir,
                claude_program,
            })
            .await
        }
        Command::Resume {
            id,
            json,
            data,
            claude_program,
        } => {
            let data_dir = data_dir::resolve(data.data_dir)?;
            commands::resume::execute(&data_dir, &id, json, claude_program.as_deref()).await
        }
        Command::Apply {
            id,
            worker,
            yes,
            conflict_markers,
            json,
            data,
        } => {
            commands::apply::apply(ApplyArgs {
                id,
                worker,
                yes,
                conflict_markers,
                json,
                data_dir: data_dir::resolve(data.data_dir)?,
            })
            .await
        }
        Command::FirstCommit {
            folder,
            all,
            json,
            yes,
            name,
            email,
            files_checked,
            data,
        } => {
            commands::first_commit::execute(FirstCommitArgs {
                folder,
                all,
                json,
                yes,
                name,
                email,
                files_checked,
                data_dir: data_dir::resolve(data.data_dir)?,
            })
            .await
        }
        Command::Undo {
            id,
            yes,
            json,
            data,
        } => commands::apply::undo(&data_dir::resolve(data.data_dir)?, &id, yes, json).await,
        Command::List { json, data } => {
            commands::list::execute(&data_dir::resolve(data.data_dir)?, json).await
        }
        Command::Show {
            id,
            diff,
            file,
            whole,
            json,
            data,
        } => {
            let diff = diff.map(|what| commands::show::DiffArgs { what, file, whole });
            commands::show::execute(&data_dir::resolve(data.data_dir)?, &id, json, diff).await
        }
        Command::Log {
            worker_id,
            raw,
            json,
            data,
        } => {
            commands::log::execute(&data_dir::resolve(data.data_dir)?, &worker_id, raw, json).await
        }
    }
}
