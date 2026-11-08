//! `orquestra log`: every log entry (or raw stdout line) of a worker, in full.

use std::path::Path;

use orquestra_core::api::{Orquestra, WorkerId};

use super::{print_json, print_lines};
use crate::entry;
use crate::error::CliError;
use crate::session;

/// Entries or lines asked for per page.
const PAGE: u32 = 500;

pub async fn execute(data_dir: &Path, worker: &str, raw: bool, json: bool) -> Result<(), CliError> {
    let worker: WorkerId = worker.trim().parse().map_err(|_| {
        CliError::Input(format!(
            "{worker} is not a worker id; `orquestra show` lists them"
        ))
    })?;
    let core = session::open(data_dir, None).await?;
    let result = if raw {
        print_raw(&core, worker, json).await
    } else {
        print_entries(&core, worker, json).await
    };
    core.shutdown().await;
    result
}

async fn print_entries(core: &Orquestra, worker: WorkerId, json: bool) -> Result<(), CliError> {
    let mut after_seq = 0;
    loop {
        let page = core.get_worker_log(worker, after_seq, PAGE).await?;
        for entry in page.entries {
            // A page cuts long values; the log command shows them whole.
            let entry = if entry.truncated {
                core.get_log_entry(worker, entry.seq).await?
            } else {
                entry
            };
            if json {
                print_json(&entry)?;
            } else {
                print_lines(&[entry::render(&entry)])?;
            }
        }
        after_seq = page.last_seq;
        if !page.more {
            return Ok(());
        }
    }
}

async fn print_raw(core: &Orquestra, worker: WorkerId, json: bool) -> Result<(), CliError> {
    let mut after_line_seq = 0;
    loop {
        let page = core.get_raw_lines(worker, after_line_seq, PAGE).await?;
        for line in page.lines {
            after_line_seq = line.line_seq;
            let line = if line.truncated {
                core.get_raw_line(worker, line.line_seq).await?
            } else {
                line
            };
            if json {
                print_json(&line)?;
            } else {
                print_lines(&[line.text])?;
            }
        }
        if !page.more {
            return Ok(());
        }
    }
}
