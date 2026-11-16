//! Briareu core: everything that runs and records agents, independent of the desktop shell.
//!
//! - [`event`]: the canonical, provider-neutral event vocabulary.
//! - [`adapter`]: one adapter per agent CLI, turning its output stream into canonical events.
//! - [`api`]: the core API, the only way a client (CLI, desktop shell, later a daemon) reaches
//!   the core.

#[macro_use]
mod text_enum;

pub mod adapter;
pub mod api;
pub mod event;

// Crate-private: clients reach the core only through `api`, which re-exposes the types it
// needs as views.
mod apply;
mod diff;
mod first_commit;
mod git;
mod git_guard;
mod id;
mod live;
mod log;
mod mcp;
mod orchestrator;
mod pricing;
mod runner;
mod slug;
mod state;
mod store;

/// Test helpers shared with the integration tests (the fake agent, temporary repositories).
#[cfg(test)]
#[path = "../tests/support/mod.rs"]
mod support;
