//! Orquestra core: everything that runs and records agents, independent of the desktop shell.
//!
//! - [`event`]: the canonical, provider-neutral event vocabulary.
//! - [`adapter`]: one adapter per agent CLI, turning its output stream into canonical events.

pub mod adapter;
pub mod event;
