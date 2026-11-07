//! `orquestra`: headless entry point to the Orquestra core.

use std::fs::File;
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};
use orquestra_core::adapter::AgentAdapter;
use orquestra_core::adapter::claude_code::ClaudeCodeAdapter;

#[derive(Parser)]
#[command(name = "orquestra", version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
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
}

#[derive(Clone, Copy, ValueEnum)]
enum ProviderArg {
    ClaudeCode,
}

impl ProviderArg {
    fn adapter(self) -> Box<dyn AgentAdapter> {
        match self {
            Self::ClaudeCode => Box::new(ClaudeCodeAdapter::new()),
        }
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = match cli.command {
        Command::Replay { provider, file } => replay(provider.adapter().as_ref(), &file),
    };
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("orquestra: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Returns whether every line parsed.
fn replay(adapter: &dyn AgentAdapter, file: &Path) -> io::Result<bool> {
    let mut reader = BufReader::new(File::open(file)?);
    let mut parser = adapter.parser();
    let mut stdout = io::stdout().lock();
    let mut all_parsed = true;
    let mut bytes = Vec::new();

    for number in 1.. {
        bytes.clear();
        if reader.read_until(b'\n', &mut bytes)? == 0 {
            break;
        }
        let Ok(line) = std::str::from_utf8(&bytes) else {
            all_parsed = false;
            eprintln!("{}:{number}: line is not valid UTF-8", file.display());
            continue;
        };
        let line = line.trim_end_matches(['\n', '\r']);
        match parser.parse_line(line) {
            Ok(events) => {
                for event in events {
                    serde_json::to_writer(&mut stdout, &event)?;
                    writeln!(stdout)?;
                }
            }
            Err(error) => {
                all_parsed = false;
                eprintln!("{}:{number}: {error}", file.display());
            }
        }
    }
    Ok(all_parsed)
}
