//! Test support shared by the core's integration tests and by other crates' tests.
//!
//! In this crate: `mod support;`. From another crate in `crates/`:
//! `#[path = "../../orquestra-core/tests/support/mod.rs"] mod support;`
//!
//! Each test binary uses only part of it, hence the `dead_code` allowance.
#![allow(dead_code)]

pub mod fake_agent;
pub mod repo;
