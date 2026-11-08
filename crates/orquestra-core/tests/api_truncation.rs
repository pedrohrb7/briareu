//! Long strings are cut at 16 KiB in pages and streams and flagged; the single-item methods
//! return them in full.

mod api_support;
mod support;

use api_support::{Env, read_until, scenario_task, subscribe, wait_finished};
use orquestra_core::api::{EntryBody, EntryScope, LogEntryView, RunnerRecord, StreamMessage};
use serde_json::json;

const CUT: usize = 16 * 1024;

fn stderr_text(entry: &LogEntryView) -> Option<&str> {
    match &entry.body {
        EntryBody::Runner {
            record: RunnerRecord::Stderr { text },
        } => Some(text),
        _ => None,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn long_strings_are_cut_in_pages_and_streams_but_whole_in_single_reads() {
    let env = Env::new().await;
    let long = "x".repeat(20_000);
    let euros = "€".repeat(7_000); // 21 000 bytes, 3 per character
    let detail = env
        .create(
            vec![scenario_task(
                "noisy",
                &json!({
                    "stderr": ["short", long, euros],
                    "huge_line_bytes": 50_000,
                    "stdout_before": ["ünïcode ok"]
                }),
            )],
            1,
        )
        .await;
    let worker = detail.workers[0].id;
    wait_finished(&env.core, detail.summary.id).await;

    // Pages.
    let page = env.core.get_worker_log(worker, 0, 1000).await.unwrap();
    let stderr: Vec<&LogEntryView> = page
        .entries
        .iter()
        .filter(|e| stderr_text(e).is_some())
        .collect();
    assert_eq!(stderr.len(), 3);
    assert_eq!(stderr_text(stderr[0]).unwrap(), "short");
    assert!(!stderr[0].truncated);
    assert_eq!(stderr_text(stderr[1]).unwrap().len(), CUT);
    assert!(stderr[1].truncated);
    let euro_cut = stderr_text(stderr[2]).unwrap();
    assert!(
        euro_cut.len() <= CUT
            && euro_cut.len().is_multiple_of(3)
            && euro_cut.chars().all(|c| c == '€')
    );
    assert!(stderr[2].truncated);

    // Single entries are whole.
    let full = env.core.get_log_entry(worker, stderr[1].seq).await.unwrap();
    assert_eq!(stderr_text(&full).unwrap(), "x".repeat(20_000));
    assert!(!full.truncated);
    let full = env.core.get_log_entry(worker, stderr[2].seq).await.unwrap();
    assert_eq!(stderr_text(&full).unwrap(), euros);

    // Streams cut the same way, and so do catch-up batches.
    let mut subscription = subscribe(&env.core, 0, EntryScope::Worker { id: worker }).await;
    let messages = read_until(&mut subscription, |m| {
        matches!(m, StreamMessage::CaughtUp { .. })
    })
    .await;
    let streamed: Vec<LogEntryView> = messages
        .into_iter()
        .filter_map(|m| match m {
            StreamMessage::Batch(b) => Some(b.entries),
            StreamMessage::CaughtUp { .. } => None,
        })
        .flatten()
        .collect();
    assert_eq!(streamed, page.entries);

    // Raw lines: the page cuts the text, the single read does not.
    let raw = env.core.get_raw_lines(worker, 0, 1000).await.unwrap();
    assert!(!raw.more);
    let huge = raw
        .lines
        .iter()
        .find(|l| l.byte_len > 40_000)
        .expect("the huge line");
    assert_eq!(huge.text.len(), CUT);
    assert!(huge.truncated && huge.valid_utf8);
    let small = raw
        .lines
        .iter()
        .find(|l| l.text == "ünïcode ok")
        .expect("the small line");
    assert!(!small.truncated);
    let whole = env.core.get_raw_line(worker, huge.line_seq).await.unwrap();
    assert_eq!(whole.text.len() as u64, whole.byte_len);
    assert!(!whole.truncated);
    assert_eq!(whole.byte_len, huge.byte_len);
    env.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn pages_report_more_and_last_seq() {
    let env = Env::new().await;
    let lines: Vec<String> = (0..30).map(|i| format!("junk {i}")).collect();
    let detail = env
        .create(
            vec![scenario_task("p", &json!({ "stdout_before": lines }))],
            1,
        )
        .await;
    let worker = detail.workers[0].id;
    wait_finished(&env.core, detail.summary.id).await;

    let first = env.core.get_worker_log(worker, 0, 10).await.unwrap();
    assert_eq!(
        (first.entries.len(), first.more, first.last_seq),
        (10, true, 10)
    );
    let second = env
        .core
        .get_worker_log(worker, first.last_seq, 10)
        .await
        .unwrap();
    assert_eq!(second.entries[0].seq, 11);
    let all = api_support::worker_log(&env.core, worker).await;
    assert!(all.iter().enumerate().all(|(i, e)| e.seq == i as u64 + 1));
    let past = env
        .core
        .get_worker_log(worker, all.len() as u64, 10)
        .await
        .unwrap();
    assert!(past.entries.is_empty() && !past.more && past.last_seq == all.len() as u64);

    let raw = env.core.get_raw_lines(worker, 0, 20).await.unwrap();
    assert_eq!((raw.lines.len(), raw.more), (20, true));
    let rest = env.core.get_raw_lines(worker, 20, 20).await.unwrap();
    assert_eq!((rest.lines.len(), rest.more), (10, false));
    assert_eq!(rest.lines[0].line_seq, 21);
    env.shutdown().await;
}
