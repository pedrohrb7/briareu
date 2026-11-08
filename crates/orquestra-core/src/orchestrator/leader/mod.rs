//! The conductor of an orchestration with a leader (phase 2a, spec 5).
//!
//! Only its pure parts exist so far: [`plan`] (plan types, validation, diff, refs) and
//! [`prompts`] (the leader brief, the worker brief footer and the text of every notice). The
//! conductor itself arrives with step 9.

pub(crate) mod plan;
pub(crate) mod prompts;
