//! `orquestra list`: the recorded orchestrations, newest first.

use std::path::Path;

use super::{print_json, print_lines};
use crate::error::CliError;
use crate::format;
use crate::session;

pub async fn execute(data_dir: &Path, json: bool) -> Result<(), CliError> {
    let core = session::open(data_dir, None).await?;
    let list = core.list_orchestrations().await;
    core.shutdown().await;
    let list = list?;

    if json {
        print_json(&list)?;
        return Ok(());
    }
    if list.items.is_empty() {
        print_lines(&["No orchestrations yet.".to_owned()])?;
        return Ok(());
    }
    let rows: Vec<[String; 5]> = list
        .items
        .iter()
        .map(|item| {
            [
                item.short_id.clone(),
                format::orchestration_state(item.state).to_owned(),
                format::counts(&item.worker_counts),
                format::total_cost(&item.totals),
                format::one_line(&item.goal, 70),
            ]
        })
        .collect();
    let width = |column: usize| rows.iter().map(|row| row[column].len()).max().unwrap_or(0);
    let widths = [width(0), width(1), width(2), width(3)];
    let lines: Vec<String> = rows
        .iter()
        .map(|row| {
            format!(
                "{:<w0$}  {:<w1$}  {:<w2$}  {:<w3$}  {}",
                row[0],
                row[1],
                row[2],
                row[3],
                row[4],
                w0 = widths[0],
                w1 = widths[1],
                w2 = widths[2],
                w3 = widths[3],
            )
        })
        .collect();
    print_lines(&lines)?;
    Ok(())
}
