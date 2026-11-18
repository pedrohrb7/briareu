//! One module per command. Each command talks to the core only through `briareu_core::api`.

pub mod apply;
pub mod first_commit;
pub mod lead;
pub mod list;
pub mod log;
pub mod replay;
pub mod resume;
pub mod run;
pub mod show;

use std::io::{self, Write};

use briareu_core::api::ConfigSource;
use clap::ValueEnum;
use serde::Serialize;

/// The value of `--workers-config` and `--leader-config`: which configuration a role loads.
#[derive(Clone, Copy, ValueEnum)]
pub enum ConfigArg {
    /// The repository's own settings only.
    Isolated,
    /// The user's Claude Code configuration, as in their terminal.
    Mine,
}

impl From<ConfigArg> for ConfigSource {
    fn from(arg: ConfigArg) -> Self {
        match arg {
            ConfigArg::Isolated => Self::Isolated,
            ConfigArg::Mine => Self::Mine,
        }
    }
}

/// Prints human-readable lines on stdout, with control characters escaped (see
/// [`crate::format::terminal_safe`]); every human output of the commands goes through here.
pub(crate) fn print_lines(lines: &[String]) -> io::Result<()> {
    let mut out = io::stdout().lock();
    for line in lines {
        writeln!(out, "{}", crate::format::terminal_safe(line))?;
    }
    Ok(())
}

/// Prints one value as one line of JSON on stdout.
pub(crate) fn print_json<T: Serialize>(value: &T) -> io::Result<()> {
    let mut out = io::stdout().lock();
    serde_json::to_writer(&mut out, value)?;
    writeln!(out)
}
