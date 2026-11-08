//! The event subscriptions of the open windows: at most one per window label.
//!
//! A page reload or a focus change makes the frontend subscribe again from its last cursor, so
//! a new subscription replaces the window's previous one instead of piling up behind it. The
//! forwarding task ends when the sink fails, when the core ends the stream, when it is replaced
//! or removed, or when the registry is closed; ending it drops the core subscription.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};

use orquestra_core::api::SubscriptionId;
use tauri::async_runtime::{JoinHandle, spawn};

struct Entry {
    id: SubscriptionId,
    task: JoinHandle<()>,
}

/// The running forwarding tasks, by window label.
#[derive(Default)]
pub struct Subscriptions {
    entries: Mutex<HashMap<String, Entry>>,
}

impl Subscriptions {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Runs `forwarding` as the subscription `id` of `window`, ending the window's previous one.
    /// The task removes its own entry when it finishes.
    pub fn start(
        self: &Arc<Self>,
        window: &str,
        id: SubscriptionId,
        forwarding: impl Future<Output = ()> + Send + 'static,
    ) {
        let registry = Arc::clone(self);
        let label = window.to_owned();
        // The map stays locked while spawning, so the task's own cleanup (which locks it too)
        // cannot run before its entry exists.
        let mut entries = self.lock();
        let task = spawn({
            let label = label.clone();
            async move {
                forwarding.await;
                registry.finished(&label, id);
            }
        });
        if let Some(previous) = entries.insert(label, Entry { id, task }) {
            tracing::debug!(%id, replaced = %previous.id, "subscription replaced");
            previous.task.abort();
        }
    }

    /// Ends the subscription `id`. Unknown or already ended ids are fine.
    pub fn stop(&self, id: SubscriptionId) {
        let mut entries = self.lock();
        if let Some(label) = entries
            .iter()
            .find_map(|(label, entry)| (entry.id == id).then(|| label.clone()))
            && let Some(entry) = entries.remove(&label)
        {
            entry.task.abort();
        }
    }

    /// Ends the subscription of a window that is gone.
    pub fn stop_window(&self, window: &str) {
        if let Some(entry) = self.lock().remove(window) {
            entry.task.abort();
        }
    }

    /// Ends every subscription (the app is quitting).
    pub fn stop_all(&self) {
        for (_, entry) in self.lock().drain() {
            entry.task.abort();
        }
    }

    /// The ids of the running subscriptions by window label, for tests.
    #[cfg(test)]
    fn ids(&self) -> HashMap<String, SubscriptionId> {
        self.lock()
            .iter()
            .map(|(label, entry)| (label.clone(), entry.id))
            .collect()
    }

    fn finished(&self, window: &str, id: SubscriptionId) {
        let mut entries = self.lock();
        // Only the entry this task owns: a replacement may already sit under the label.
        if entries.get(window).is_some_and(|entry| entry.id == id) {
            tracing::debug!(%id, "subscription ended");
            entries.remove(window);
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Entry>> {
        // The map stays consistent whatever panicked while holding it.
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Where forwarded messages come from: the core's subscription, or a stand-in in tests.
pub trait Source: Send + 'static {
    type Message: Send + 'static;

    /// The next message; `None` when the stream ended.
    fn next_message(&mut self) -> impl Future<Output = Option<Self::Message>> + Send;
}

impl Source for orquestra_core::api::Subscription {
    type Message = orquestra_core::api::StreamMessage;

    async fn next_message(&mut self) -> Option<Self::Message> {
        self.next().await
    }
}

/// Moves messages from `source` to `send` until the source ends or `send` reports `false`
/// (the page is gone). The source is dropped on return, which ends the core's feed task.
pub async fn forward<S: Source>(mut source: S, mut send: impl FnMut(S::Message) -> bool + Send) {
    while let Some(message) = source.next_message().await {
        if !send(message) {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::Duration;

    use tauri::async_runtime::block_on;
    use tokio::sync::mpsc;
    use tokio::time::{sleep, timeout};

    /// A channel receiver that raises a flag when dropped, standing in for the core's
    /// subscription (whose drop ends its feed task).
    struct Feed {
        rx: mpsc::Receiver<u32>,
        dropped: Arc<AtomicBool>,
    }

    impl Source for Feed {
        type Message = u32;

        async fn next_message(&mut self) -> Option<u32> {
            self.rx.recv().await
        }
    }

    impl Drop for Feed {
        fn drop(&mut self) {
            self.dropped.store(true, Ordering::SeqCst);
        }
    }

    use super::*;

    /// Raises its flag when dropped: stands in for the core subscription a task owns.
    struct DropFlag(Arc<AtomicBool>);

    impl Drop for DropFlag {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    async fn eventually(condition: impl Fn() -> bool) {
        timeout(Duration::from_secs(5), async {
            while !condition() {
                sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("condition not reached in time");
    }

    /// A forwarding task that waits forever and reports when it is dropped.
    fn parked(dropped: &Arc<AtomicBool>) -> impl Future<Output = ()> + Send + 'static {
        let guard = DropFlag(Arc::clone(dropped));
        async move {
            let _guard = guard;
            std::future::pending::<()>().await;
        }
    }

    #[test]
    fn a_new_subscription_replaces_the_one_of_the_same_window() {
        block_on(async {
            let registry = Subscriptions::new();
            let first_dropped = Arc::new(AtomicBool::new(false));
            let other_dropped = Arc::new(AtomicBool::new(false));
            registry.start("main", SubscriptionId(1), parked(&first_dropped));
            registry.start("second", SubscriptionId(2), parked(&other_dropped));
            registry.start("main", SubscriptionId(3), parked(&Arc::default()));

            eventually(|| first_dropped.load(Ordering::SeqCst)).await;
            let ids = registry.ids();
            assert_eq!(ids.len(), 2);
            assert_eq!(ids["main"], SubscriptionId(3));
            assert_eq!(ids["second"], SubscriptionId(2));
            assert!(!other_dropped.load(Ordering::SeqCst));
            registry.stop_all();
        });
    }

    #[test]
    fn unsubscribing_is_idempotent_and_ends_the_task() {
        block_on(async {
            let registry = Subscriptions::new();
            let dropped = Arc::new(AtomicBool::new(false));
            registry.start("main", SubscriptionId(7), parked(&dropped));

            registry.stop(SubscriptionId(7));
            registry.stop(SubscriptionId(7));
            registry.stop(SubscriptionId(999));

            eventually(|| dropped.load(Ordering::SeqCst)).await;
            assert!(registry.ids().is_empty());
        });
    }

    #[test]
    fn a_window_that_is_gone_loses_its_subscription() {
        block_on(async {
            let registry = Subscriptions::new();
            let dropped = Arc::new(AtomicBool::new(false));
            registry.start("main", SubscriptionId(1), parked(&dropped));
            registry.stop_window("main");
            registry.stop_window("main");
            eventually(|| dropped.load(Ordering::SeqCst)).await;
            assert!(registry.ids().is_empty());
        });
    }

    #[test]
    fn a_task_that_ends_by_itself_removes_only_its_own_entry() {
        block_on(async {
            let registry = Subscriptions::new();
            let (end, ended) = tokio::sync::oneshot::channel::<()>();
            registry.start("main", SubscriptionId(1), async move {
                let _ = ended.await;
            });
            end.send(()).unwrap();
            eventually(|| registry.ids().is_empty()).await;

            // A stale finish of a replaced id leaves the replacement alone.
            registry.start("main", SubscriptionId(2), parked(&Arc::default()));
            registry.finished("main", SubscriptionId(1));
            assert_eq!(registry.ids()["main"], SubscriptionId(2));
            registry.stop_all();
        });
    }

    #[test]
    fn forwarding_ends_and_drops_the_source_when_the_sink_fails() {
        block_on(async {
            let (tx, rx) = mpsc::channel::<u32>(8);
            let dropped = Arc::new(AtomicBool::new(false));
            let delivered = Arc::new(AtomicUsize::new(0));
            let registry = Subscriptions::new();

            let source = Feed {
                rx,
                dropped: Arc::clone(&dropped),
            };
            let counted = Arc::clone(&delivered);
            registry.start("main", SubscriptionId(1), async move {
                // The sink takes one message, then reports the page as gone on the second.
                forward(source, move |_| counted.fetch_add(1, Ordering::SeqCst) < 1).await;
            });
            for value in 0..3 {
                // The task may already be gone once the sink failed.
                let _ = tx.send(value).await;
            }

            eventually(|| dropped.load(Ordering::SeqCst)).await;
            eventually(|| registry.ids().is_empty()).await;
            assert_eq!(delivered.load(Ordering::SeqCst), 2);
        });
    }

    #[test]
    fn forwarding_ends_when_the_source_ends() {
        block_on(async {
            let (tx, rx) = mpsc::channel::<u32>(8);
            tx.send(1).await.unwrap();
            drop(tx);
            let source = Feed {
                rx,
                dropped: Arc::default(),
            };
            let mut seen = Vec::new();
            forward(source, |message| {
                seen.push(message);
                true
            })
            .await;
            assert_eq!(seen, [1]);
        });
    }
}
