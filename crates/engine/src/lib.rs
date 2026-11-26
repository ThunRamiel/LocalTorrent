//! LocalTorrent backend. Shared types live in [`api`]; module boundaries are in
//! `docs/architecture/contracts.md`.

pub mod api;

// Linked before `core` uses it (E4) so Cargo.lock keeps the dependency versions
// the Scheduler Spike was tested with (lock seeded from vendor/rqbit/Cargo.lock).
use librqbit as _;
