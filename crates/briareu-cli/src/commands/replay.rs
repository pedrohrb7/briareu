//! `briareu replay`: parse a recorded agent stream and print the canonical events.

use std::fs::File;
use std::io::{self, BufRead, BufReader, Write};
use std::path::Path;
use std::process::ExitCode;

use briareu_core::adapter::AgentAdapter;
use briareu_core::adapter::claude_code::ClaudeCodeAdapter;
use clap::ValueEnum;

use crate::error::{is_closed_pipe, notice};

#[derive(Clone, Copy, ValueEnum)]
pub enum ProviderArg {
    ClaudeCode,
}

impl ProviderArg {
    fn adapter(self) -> Box<dyn AgentAdapter> {
        match self {
            Self::ClaudeCode => Box::new(ClaudeCodeAdapter::new()),
        }
    }
}

/// Exit 0 when every line parsed or stdout was closed by its reader, 1 when some did not or
/// the file cannot be read.
pub fn execute(provider: ProviderArg, file: &Path) -> ExitCode {
    match replay(provider.adapter().as_ref(), file) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) if is_closed_pipe(&error) => ExitCode::SUCCESS,
        Err(error) => {
            notice(format_args!("briareu: {error}"));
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
            notice(format_args!(
                "{}:{number}: line is not valid UTF-8",
                file.display()
            ));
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
                notice(format_args!("{}:{number}: {error}", file.display()));
            }
        }
    }
    Ok(all_parsed)
}
