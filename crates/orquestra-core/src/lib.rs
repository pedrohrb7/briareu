//! Orquestra core: everything that runs and records agents, independent of the desktop shell.
//!
//! - [`event`]: the canonical, provider-neutral event vocabulary.
//! - [`adapter`]: one adapter per agent CLI, turning its output stream into canonical events.

#[macro_use]
mod text_enum;

pub mod adapter;
pub mod event;

// The modules below are crate-private until the API (phase 1 step 8) uses the orchestrator,
// which is the only user of the others.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "used by the API from phase 1 step 8")
)]
mod git;
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "used by the API from phase 1 step 8")
)]
mod id;
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "used by the API from phase 1 step 8")
)]
mod live;
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "used by the API from phase 1 step 8")
)]
mod log;
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "used by the API from phase 1 step 8")
)]
mod orchestrator;
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "used by the API from phase 1 step 8")
)]
mod pricing;
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "used by the API from phase 1 step 8")
)]
mod runner;
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "used by the API from phase 1 step 8")
)]
mod slug;
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "used by the API from phase 1 step 8")
)]
mod state;
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "used by the API from phase 1 step 8")
)]
mod store;

/// Test helpers shared with the integration tests (the fake agent, temporary repositories).
#[cfg(test)]
#[path = "../tests/support/mod.rs"]
mod support;
