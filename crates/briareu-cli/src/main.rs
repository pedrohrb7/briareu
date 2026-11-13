//! `briareu`: headless entry point to the Briareu core.
//!
//! Wiring only: argument parsing, the runtime, and the exit code. Each command lives in
//! `commands/` and reaches the core through `briareu_core::api`.

mod commands;
mod data_dir;
mod entry;
mod error;
mod format;
mod leader;
mod progress;
mod render;
mod session;
mod signals;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand};

use commands::lead::LeadArgs;
use commands::replay::ProviderArg;
use commands::run::RunArgs;
use error::{CliError, EXIT_INTERNAL};

/// Exit codes: 0 every worker succeeded (or a leader orchestration ended well); 1 a worker did not
/// succeed, or a leader orchestration was cancelled; 2 invalid input, repository
/// error, unconfirmed dirty working tree or unknown id; 3 the data directory is in use by another
/// Briareu process; 4 the data directory cannot be opened or the core failed; 130 interrupted. A closed stdout (`briareu ... | head`) is also 0 for list,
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
    /// List the recorded orchestrations, newest first.
    List {
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        data: DataDirArg,
    },
    /// Show one orchestration with its workers, totals, branches, changed files and denials.
    Show {
        /// The orchestration id, or the 8-character short id `list` prints.
        id: String,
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
            json,
            data,
            claude_program,
        } => {
            let data_dir = data_dir::resolve(data.data_dir)?;
            commands::run::execute(RunArgs {
                file,
                yes,
                json,
                data_dir,
                claude_program,
            })
            .await
        }
        Command::Lead {
            file,
            yes,
            json,
            data,
            claude_program,
        } => {
            let data_dir = data_dir::resolve(data.data_dir)?;
            commands::lead::execute(LeadArgs {
                file,
                yes,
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
        Command::List { json, data } => {
            commands::list::execute(&data_dir::resolve(data.data_dir)?, json).await
        }
        Command::Show { id, json, data } => {
            commands::show::execute(&data_dir::resolve(data.data_dir)?, &id, json).await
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
