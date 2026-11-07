//! Orquestra core: everything that runs and records agents, independent of the desktop shell.
//!
//! - [`event`]: the canonical, provider-neutral event vocabulary.
//! - [`adapter`]: one adapter per agent CLI, turning its output stream into canonical events.

#[macro_use]
mod text_enum;

pub mod adapter;
pub mod event;

// The modules below are crate-private until the orchestrator and the API use them.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "used by the orchestrator from phase 1 step 7")
)]
mod git;
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "used by the orchestrator from phase 1 step 7")
)]
mod id;
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "used by the orchestrator from phase 1 step 7")
)]
mod log;
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "used by the orchestrator from phase 1 step 7")
)]
mod slug;
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "used by the orchestrator from phase 1 step 7")
)]
mod state;
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "used by the orchestrator from phase 1 step 7")
)]
mod store;
