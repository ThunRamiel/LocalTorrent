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
| 2 | E3: storage `on_piece_completed` error is fatal (torrent -> `Error`, message kept); the hook now runs before the piece is marked as had | `librqbit/src/torrent_state/live/mod.rs`, `tests/e2e_scheduler.rs` | merged (E3). Ordering (storage before have-bit) verified by review; the test proves fatality only |
| 3 | E3: hash-fail counter `StatsSnapshot::hash_failed_pieces` (in `LiveStats.snapshot`) | `librqbit/src/torrent_state/live/{mod.rs,stats/atomic.rs,stats/snapshot.rs}`, `tests/e2e_scheduler.rs` | merged (E3) |
| 4 | E3: a panicking peer task is treated as a peer error, so `on_peer_died` releases its pieces (needs `panic = "unwind"`) | `librqbit/src/torrent_state/live/mod.rs`, `tests/e2e_scheduler.rs` | merged (E3). Limit: a panic between `take_inflight` and the hash verdict can strand that piece until restart |
| 5 | E3: listener accept errors during session shutdown logged at debug instead of warn | `librqbit/src/session.rs` | merged (E3) |

Every new patch gets a row here. Upgrading upstream means rebasing this table, one patch at a time.
