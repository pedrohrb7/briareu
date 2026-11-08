//! The seam where step 10 starts workers (spec 5.2).
//!
//! Step 9 records everything dispatch needs (task rows with dependencies, the approved plan
//! version, the phase, `orchestration_tip`) but starts nothing: this runs after every change
//! and does nothing yet. Step 10 fills it with the ready set, the concurrency gate (the leader
//! must be `starting`, `running` or `idle`, rule 37) and the worker starts.

use super::Conductor;

impl Conductor {
    /// Starts the subtasks that are ready. Nothing to start in step 9.
    #[expect(clippy::unused_async, reason = "step 10 awaits the worker starts here")]
    pub(super) async fn dispatch(&mut self) {}
}
