# Vendored librqbit fork

- Upstream: https://github.com/ikatson/rqbit, tag `v9.1.0`, commit `4309d38769ef93f6ee4f01a1ab147009a197fa8f`.
- Patch source: local fork `rqbit-spike`, branch `spike/scheduler`, commit `c1b239a` (Scheduler Spike, see `docs/decisions/ADR-0001-bittorrent-engine.md`).
- Imported: `crates/`, `Cargo.toml`, `Cargo.lock`, `LICENSE`, `README.md`. Left out: `desktop/`, `docker/`, `scripts/`, `systemd/`, CI files.
- Local changes to the import: `desktop/src-tauri` removed from workspace `members`.
- License: Apache-2.0 (see `LICENSE`). Keep upstream copyright notices.

## Patch set (on top of v9.1.0)

| # | Patch | Files | Status |
|---|---|---|---|
| 1 | `PieceScheduler` trait (Scheduler Spike) | `librqbit/src/scheduler.rs`, `piece_tracker.rs`, `torrent_state/*`, `session.rs`, `lib.rs`, tests | merged in vendor |

Every new patch gets a row here. Upgrading upstream means rebasing this table, one patch at a time.
