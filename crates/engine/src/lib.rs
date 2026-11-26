//! LocalTorrent backend. Shared types live in [`api`]; module boundaries are in
//! `docs/architecture/contracts.md`.

pub mod api;
pub mod core;

pub use core::{Engine, EventReceiver};
