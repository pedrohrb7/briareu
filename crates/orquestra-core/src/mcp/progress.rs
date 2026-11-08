//! Waiting for a conductor's reply while keeping the client's call alive (spec 4, `ask_leader`).
//!
//! Claude Code gives up on a tool call after 300 s without a sign of life, but a
//! `notifications/progress` carrying the call's `progressToken` resets that timer (verified for
//! 65 minutes, `docs/concepts/agent-cli-contracts.md`). So a call that has not been answered
//! after `interval` gets a progress notification, and again every `interval`. The wait ends
//! when the conductor answers, when the client cancels the call, or when the caller's run ends.

use std::time::Duration;

use rmcp::model::{ProgressNotificationParam, ProgressToken};
use rmcp::service::{Peer, RoleServer};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use super::tools::ToolReply;

/// How a wait ended.
#[derive(Debug)]
pub(crate) enum Awaited {
    /// The conductor answered.
    Reply(ToolReply),
    /// The client cancelled the call.
    ClientCancelled,
    /// The caller's run ended (its token was revoked or the server is stopping).
    RunEnded,
    /// The conductor dropped the reply channel without answering.
    ConductorGone,
}

/// Something that can be told the call is still alive. A trait only so the loop is testable
/// without a network peer.
pub(crate) trait ProgressSink {
    /// Sends one progress notification; `false` when it could not be sent.
    fn notify(&self, step: u32) -> impl Future<Output = bool> + Send;
}

/// The real sink: the MCP peer and the call's progress token. Without a token the client did
/// not ask for progress, so there is nothing to send.
pub(crate) struct PeerProgress {
    pub(crate) peer: Peer<RoleServer>,
    pub(crate) token: Option<ProgressToken>,
}

impl ProgressSink for PeerProgress {
    async fn notify(&self, step: u32) -> bool {
        let Some(token) = &self.token else {
            return true;
        };
        let param = ProgressNotificationParam::new(token.clone(), f64::from(step))
            .with_message("waiting for an answer");
        self.peer.notify_progress(param).await.is_ok()
    }
}

/// Waits for `reply`, sending a progress notification each `interval` it takes.
pub(crate) async fn wait_for_reply(
    sink: &impl ProgressSink,
    interval: Duration,
    mut reply: oneshot::Receiver<ToolReply>,
    client_cancelled: &CancellationToken,
    run_ended: &CancellationToken,
) -> Awaited {
    let mut step: u32 = 0;
    let mut warned = false;
    loop {
        let waiting = tokio::time::timeout(interval, &mut reply);
        let outcome = client_cancelled
            .run_until_cancelled(run_ended.run_until_cancelled(waiting))
            .await;
        match outcome {
            None => return Awaited::ClientCancelled,
            Some(None) => return Awaited::RunEnded,
            Some(Some(Ok(Ok(answer)))) => return Awaited::Reply(answer),
            Some(Some(Ok(Err(_closed)))) => return Awaited::ConductorGone,
            Some(Some(Err(_elapsed))) => {
                step = step.saturating_add(1);
                if !sink.notify(step).await && !warned {
                    // One warning per call: a dead stream would repeat it every interval.
                    warned = true;
                    tracing::warn!(step, "a progress notification could not be sent");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::mcp::tools::ToolRefused;

    #[derive(Default)]
    struct Recorder {
        steps: Mutex<Vec<u32>>,
        fail: bool,
    }

    impl ProgressSink for Recorder {
        async fn notify(&self, step: u32) -> bool {
            self.steps.lock().unwrap().push(step);
            !self.fail
        }
    }

    const TICK: Duration = Duration::from_millis(20);

    #[tokio::test]
    async fn an_immediate_reply_sends_no_progress() {
        let sink = Recorder::default();
        let (tx, rx) = oneshot::channel();
        tx.send(Ok(serde_json::json!({ "ok": true }))).unwrap();
        let outcome = wait_for_reply(
            &sink,
            Duration::from_secs(60),
            rx,
            &CancellationToken::new(),
            &CancellationToken::new(),
        )
        .await;
        assert!(matches!(outcome, Awaited::Reply(Ok(_))));
        assert!(sink.steps.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn progress_goes_out_every_interval_with_increasing_steps() {
        let sink = Recorder::default();
        let (tx, rx) = oneshot::channel();
        let answer = tokio::spawn(async move {
            tokio::time::sleep(TICK * 5 + TICK / 2).await;
            let _ = tx.send(Err(ToolRefused::new("no")));
        });
        let outcome = wait_for_reply(
            &sink,
            TICK,
            rx,
            &CancellationToken::new(),
            &CancellationToken::new(),
        )
        .await;
        answer.await.unwrap();
        assert!(matches!(outcome, Awaited::Reply(Err(_))));
        let steps = sink.steps.lock().unwrap().clone();
        assert!(steps.len() >= 3, "{steps:?}");
        assert!(
            steps.windows(2).all(|pair| pair[1] == pair[0] + 1),
            "{steps:?}"
        );
        assert_eq!(steps[0], 1);
    }

    #[tokio::test]
    async fn the_wait_ends_on_client_cancel_run_end_and_a_dropped_reply() {
        let (cancelled, ended) = (CancellationToken::new(), CancellationToken::new());
        let (_tx, rx) = oneshot::channel();
        cancelled.cancel();
        assert!(matches!(
            wait_for_reply(&Recorder::default(), TICK, rx, &cancelled, &ended).await,
            Awaited::ClientCancelled
        ));

        let (cancelled, ended) = (CancellationToken::new(), CancellationToken::new());
        let (_tx, rx) = oneshot::channel();
        ended.cancel();
        assert!(matches!(
            wait_for_reply(&Recorder::default(), TICK, rx, &cancelled, &ended).await,
            Awaited::RunEnded
        ));

        let (cancelled, ended) = (CancellationToken::new(), CancellationToken::new());
        let (tx, rx) = oneshot::channel::<ToolReply>();
        drop(tx);
        assert!(matches!(
            wait_for_reply(&Recorder::default(), TICK, rx, &cancelled, &ended).await,
            Awaited::ConductorGone
        ));
    }

    #[tokio::test]
    async fn a_failing_sink_does_not_stop_the_wait() {
        let sink = Recorder {
            fail: true,
            ..Recorder::default()
        };
        let (mut tx, rx) = oneshot::channel();
        let ended = CancellationToken::new();
        let stop = ended.clone();
        tokio::spawn(async move {
            tokio::time::sleep(TICK * 4).await;
            stop.cancel();
            // Keep the reply channel open: the run ending is what stops the wait.
            tx.closed().await;
        });
        let outcome = wait_for_reply(&sink, TICK, rx, &CancellationToken::new(), &ended).await;
        assert!(matches!(outcome, Awaited::RunEnded));
        assert!(sink.steps.lock().unwrap().len() >= 2);
    }
}
