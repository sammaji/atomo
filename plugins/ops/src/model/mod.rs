//! The operations data model, exactly as it crosses the protocol (exported
//! to TypeScript with ts-rs).
//!
//! A [`OpRequest`] is planned into a [`Plan`] of [`OpStep`]s, which a [`Job`]
//! applies. Every applied step records its inverse; undo runs the inverses,
//! and the inverses of an undo are the redo.

mod history;
mod job;
mod plan;
mod request;

pub use history::*;
pub use job::*;
pub use plan::*;
pub use request::*;

pub fn version_hex(v: u64) -> String {
    format!("{v:016x}")
}
