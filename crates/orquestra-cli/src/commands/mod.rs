//! One module per command. Each command talks to the core only through `orquestra_core::api`.

pub mod list;
pub mod log;
pub mod replay;
pub mod run;
pub mod show;

use std::io::{self, Write};

use serde::Serialize;

/// Prints lines on stdout.
fn print_lines(lines: &[String]) -> io::Result<()> {
    let mut out = io::stdout().lock();
    for line in lines {
        writeln!(out, "{line}")?;
    }
    Ok(())
}

/// Prints one value as one line of JSON on stdout.
fn print_json<T: Serialize>(value: &T) -> io::Result<()> {
    let mut out = io::stdout().lock();
    serde_json::to_writer(&mut out, value)?;
    writeln!(out)
}
