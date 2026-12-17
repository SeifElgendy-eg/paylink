//! Shared kernel — used by every module. Changes here affect all four tracks:
//! open a PR and tell the group before editing.

pub mod clock;
pub mod config;
pub mod error;
pub mod events;
pub mod money;
