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
| 6 | E6: `FilesystemStorage::on_piece_completed` calls `sync_data()` (FlushFileBuffers) on every file the piece overlaps. With patch 2, a have-bit is never set or flushed before its data is durable | `librqbit/src/storage/filesystem/fs.rs` | E6 phase 1, uncommitted. Windows unit test observes the sync; cost measured, see E6 report |
| 7 | E6: injectable bitfield store. `SessionOptions::bitv_factory` (used only with `fastresume: true`; takes precedence over the persistence-derived store). Public `BitV`, `BoxBitV`, `BitVFactory`, `FileBitVFactory` (`<folder>/<info-hash-hex>.bitv` = bits + SHA-1; temp file + fsync + rename; a missing, short or corrupt file means a full check). `Session::delete` clears the bitfield when `persistence` is None | `librqbit/src/{bitv.rs,bitv_factory.rs,lib.rs,session.rs}`, `rqbit/src/main.rs` (new field) | E6 phase 1, uncommitted |
| 8 | E6: the bitv flusher skips a snapshot equal to the last one written, so dropping a loaded but rejected bitv cannot write it back after `clear` (upstream does write it back) | `librqbit/src/bitv.rs` | E6 phase 1, uncommitted |
| 9 | E6: fastresume validation fixes. A spot-check hash mismatch (`Ok(false)`) now rejects the bitfield (upstream only caught `Err`). The last claimed piece of each file is also checked, so a file truncated or deleted while stopped is caught. `clear` now uses the info hash | `librqbit/src/torrent_state/initializing.rs`, `tests/e2e_scheduler.rs` | E6 phase 1, uncommitted. Mutation-checked: each test fails without its fix |
| 10 | E6 test fix: the completion-order check of `test_spike_e2e_reverse_scheduler_drives_order` runs with 1 seeder. With 4 seeders it depended on connection timing (4 x 64-piece request window >= whole torrent) and failed about half the time under the extra load of the E6 tests | `librqbit/src/tests/e2e_scheduler.rs` | E6 phase 1, uncommitted |
| 11 | E7 spike (option A): `SessionOptions::bind_ip: Option<IpAddr>` binds every session socket to one local address: TCP/uTP listeners (overrides an unspecified listen IP), outgoing TCP (new `tcp_connect_from`; upstream binds unspecified), DHT (`PersistentDht::create` gets a `bind_ip` arg), the UDP tracker socket (`UdpTrackerClient::new` gets a `bind_ip` arg, plus `local_addr()`), reqwest (`local_address`; hyper-util then drops other-family destinations). Fails closed: an unassignable address fails `Session::new_with_opts`; LSD, UPnP port forwarding, a proxy, a conflicting listen IP or an unspecified/multicast `bind_ip` are rejected. An IPv4 `bind_ip` forces `ipv4_only`. DNS is not bound | `librqbit/src/{session.rs,stream_connect.rs}`, `dht/src/persistence.rs`, `tracker_comms/src/tracker_comms_udp.rs`, `rqbit/src/main.rs` (new field), `librqbit/src/tests/{mod.rs,e2e_bind_ip.rs}` | E7 spike, uncommitted. Loopback tests (127.0.0.2) mutation-checked for outgoing TCP and HTTP |
| 12 | E6 fix to row 9: the last claimed piece is found with `iter().rposition()` instead of bitvec 1.1.1 `last_one()`, which overflows on an all-zero byte-aligned slice in debug builds (found by the kill test) | `librqbit/src/torrent_state/initializing.rs` | merged (E6) |
| 13 | E6: `FileBitVFactory::load` treats an all-zero bitfield as absent (full check), so a kill before the first flush does not discard verified, fsynced data | `librqbit/src/bitv_factory.rs` | merged (E6) |

Every new patch gets a row here. Upgrading upstream means rebasing this table, one patch at a time.
