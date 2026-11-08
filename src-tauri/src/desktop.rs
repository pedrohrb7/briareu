//! The state the commands share: the open core and the window subscriptions.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use orquestra_core::api::{ApiError, ApiErrorCode, Orquestra};
use tokio::sync::{RwLock, RwLockReadGuard};

use crate::subscriptions::Subscriptions;

/// Managed by Tauri. The core is `None` when it could not be opened (the app is about to exit
/// with a dialog) and after it was shut down; calls then fail with `shutting_down` instead of
/// panicking on missing state.
pub struct Desktop {
    core: RwLock<Option<Orquestra>>,
    pub subscriptions: Arc<Subscriptions>,
    /// A quit confirmation is on screen; a second close request must not stack another.
    asking: AtomicBool,
}

impl Desktop {
    pub fn new(core: Option<Orquestra>) -> Self {
        Self {
            core: RwLock::new(core),
            subscriptions: Subscriptions::new(),
            asking: AtomicBool::new(false),
        }
    }

    /// The core, held for reading so that a shutdown waits for the calls in flight.
    pub async fn core(&self) -> Result<impl std::ops::Deref<Target = Orquestra> + '_, ApiError> {
        RwLockReadGuard::try_map(self.core.read().await, Option::as_ref)
            .map_err(|_| core_unavailable())
    }

    /// Workers that are queued, starting or running, summed over every orchestration.
    pub async fn active_workers(&self) -> Result<u32, ApiError> {
        let list = self.core().await?.list_orchestrations().await?;
        Ok(list
            .items
            .iter()
            .map(|summary| {
                let counts = summary.worker_counts;
                counts.queued + counts.starting + counts.running
            })
            .sum())
    }

    /// Ends the subscriptions and shuts the core down: workers end `interrupted` and the data
    /// directory is released. Runs once; later calls find nothing to do.
    pub async fn shutdown(&self) {
        self.subscriptions.stop_all();
        let core = self.core.write().await.take();
        if let Some(core) = core {
            tracing::info!("shutting the core down");
            core.shutdown().await;
            tracing::info!("core shut down");
        }
    }

    /// Claims the right to show the quit confirmation; `false` when one is already open.
    pub fn begin_asking(&self) -> bool {
        !self.asking.swap(true, Ordering::AcqRel)
    }

    pub fn end_asking(&self) {
        self.asking.store(false, Ordering::Release);
    }
}

fn core_unavailable() -> ApiError {
    ApiError {
        code: ApiErrorCode::ShuttingDown,
        message: "the core is not running".to_owned(),
        fields: Vec::new(),
        details: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_a_core_calls_fail_with_shutting_down() {
        tauri::async_runtime::block_on(async {
            let desktop = Desktop::new(None);
            let error = desktop.core().await.err().expect("no core");
            assert_eq!(error.code, ApiErrorCode::ShuttingDown);
            assert_eq!(
                desktop.active_workers().await.unwrap_err().code,
                ApiErrorCode::ShuttingDown
            );
            // Shutting down twice, or without a core, is fine.
            desktop.shutdown().await;
            desktop.shutdown().await;
        });
    }

    #[test]
    fn only_one_quit_confirmation_at_a_time() {
        let desktop = Desktop::new(None);
        assert!(desktop.begin_asking());
        assert!(!desktop.begin_asking());
        desktop.end_asking();
        assert!(desktop.begin_asking());
    }
}
