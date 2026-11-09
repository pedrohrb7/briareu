//! The state the commands share: the open core and the window subscriptions.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use briareu_core::api::{ApiError, ApiErrorCode, Briareu, WorkerState};
use tokio::sync::{RwLock, RwLockReadGuard};

use crate::subscriptions::Subscriptions;

/// Managed by Tauri. The core is `None` when it could not be opened (the app is about to exit
/// with a dialog) and after it was shut down; calls then fail with `shutting_down` instead of
/// panicking on missing state.
pub struct Desktop {
    core: RwLock<Option<Briareu>>,
    /// The core opened at startup. The window may only be shown then (theme spec 6.5).
    opened: bool,
    pub subscriptions: Arc<Subscriptions>,
    /// A quit confirmation is on screen; a second close request must not stack another.
    asking: AtomicBool,
}

impl Desktop {
    pub fn new(core: Option<Briareu>) -> Self {
        Self {
            opened: core.is_some(),
            core: RwLock::new(core),
            subscriptions: Subscriptions::new(),
            asking: AtomicBool::new(false),
        }
    }

    /// Whether the core opened at startup (it may have shut down since).
    pub fn opened(&self) -> bool {
        self.opened
    }

    /// The core, held for reading so that a shutdown waits for the calls in flight.
    pub async fn core(&self) -> Result<impl std::ops::Deref<Target = Briareu> + '_, ApiError> {
        RwLockReadGuard::try_map(self.core.read().await, Option::as_ref)
            .map_err(|_| core_unavailable())
    }

    /// What a quit would stop: the leaders and the workers that are queued, starting or
    /// running, over every orchestration.
    pub async fn running(&self) -> Result<Running, ApiError> {
        let list = self.core().await?.list_orchestrations().await?;
        let mut running = Running::default();
        for summary in &list.items {
            let counts = summary.worker_counts;
            running.workers += counts.queued + counts.starting + counts.running;
            running.leader |= summary
                .leader
                .as_ref()
                .is_some_and(|leader| leader_has_process(leader.state));
        }
        Ok(running)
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

/// What is running, as far as a quit is concerned.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Running {
    /// At least one leader has a live process (a `dormant` leader has none).
    pub leader: bool,
    pub workers: u32,
}

impl Running {
    pub fn is_idle(self) -> bool {
        !self.leader && self.workers == 0
    }
}

/// Whether a leader in `state` has a process that a quit would stop.
fn leader_has_process(state: WorkerState) -> bool {
    matches!(
        state,
        WorkerState::Queued
            | WorkerState::Starting
            | WorkerState::Running
            | WorkerState::Waiting
            | WorkerState::Idle
    )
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
                desktop.running().await.unwrap_err().code,
                ApiErrorCode::ShuttingDown
            );
            // Shutting down twice, or without a core, is fine.
            desktop.shutdown().await;
            desktop.shutdown().await;
        });
    }

    #[test]
    fn a_leader_counts_while_it_has_a_process() {
        for state in [
            WorkerState::Queued,
            WorkerState::Starting,
            WorkerState::Running,
            WorkerState::Waiting,
            WorkerState::Idle,
        ] {
            assert!(leader_has_process(state), "{state:?}");
        }
        for state in [
            WorkerState::Dormant,
            WorkerState::Succeeded,
            WorkerState::Failed,
            WorkerState::Cancelled,
            WorkerState::Interrupted,
        ] {
            assert!(!leader_has_process(state), "{state:?}");
        }
        assert!(Running::default().is_idle());
        assert!(
            !Running {
                leader: true,
                workers: 0
            }
            .is_idle()
        );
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
