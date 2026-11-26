# ADR-0001: BitTorrent Engine Selection

- **Status:** Accepted
- **Date:** 2026-11-25 (proposed, Accepted — Conditional); 2026-11-26 (Accepted after the Scheduler Spike)
- **Affected modules:** BitTorrent Core, Smart Transfer Engine, Storage, Cache & Recovery

## Context

LocalTorrent needs a BitTorrent engine that:
- interoperates with standard clients;
- lets the Smart Transfer Engine influence piece selection and request scheduling;
- exposes per-peer telemetry;
- lets the Storage module control persistence.

The stack is Rust, Tokio and Tauri (see `overview.md`). Module responsibilities are fixed by `module-contracts.md`.

A read-only feasibility study compared two engines: librqbit `v9.1.0` and libtorrent `v2.1.3`. It found that **neither engine exposes a replaceable piece picker through its public API**:
- librqbit: `piece_tracker` is a private module.
- libtorrent: `aux::piece_picker` is internal.

If Smart Transfer is to own scheduling decisions, a fork is required with either engine.

## Decision

Use **librqbit 9.1.0**, integrated as a **vendored fork with a minimal, documented patch set**. Patches are offered upstream where feasible.

Upstream base: librqbit `v9.1.0`, commit `4309d38769ef93f6ee4f01a1ab147009a197fa8f`. Note: the feasibility study and earlier revisions of this ADR cited `f23bacd`. According to the spike report, that is upstream `main` HEAD of 2026-11-03, not the tag commit.

Rationale:
- Native Rust and Tokio integration; logging uses `tracing`, matching the project stack.
- Compatible with Tauri. The upstream repository itself ships a Tauri desktop app.
- A custom Storage backend is possible through `TorrentStorage` / `StorageFactory`.
- Modifying the scheduler means changing about 300 lines of Rust (`piece_tracker.rs`). The libtorrent equivalent is a fork of `piece_picker.cpp` and `torrent.cpp`.
- No C++/Rust bridge to maintain. No Boost or OpenSSL in the Windows build.

## Conditions

The decision was conditional until the **Scheduler Spike** completed successfully. All four conditions were met on 2026-11-26 (see *Scheduler Spike Outcome*). The spike had to verify:

1. A scheduler trait can be extracted from `PieceTracker`.
2. Scheduler decisions can be passed to the download mechanism (the per-peer chunk requester).
3. Existing piece hash verification is preserved.
4. Basic downloading shows no regression: the upstream e2e tests pass, and a controlled test torrent downloads.

## Scheduler Spike Outcome

- **Result:** PASS (2026-11-26). Source: *Scheduler Spike report* (see *References*).
- **Fork used:** branch `spike/scheduler` on top of `v9.1.0` (`4309d387…`), committed locally as `c1b239a`. Since 2026-11-26 it has been vendored into LocalTorrent at `vendor/rqbit` (provenance and patch list in `vendor/rqbit/VENDOR.md`).

### Criteria

| # | Criterion | Result | Evidence (from the report) |
|---|---|---|---|
| 1 | Scheduler trait extracted from `PieceTracker` | PASS | Public `PieceScheduler` trait with read-only inputs, injected via `AddTorrentOptions`. `DefaultScheduler` matches upstream 1:1 in a differential test (15,000 random operations against a verbatim copy of v9.1.0 `acquire_piece`). The 11 upstream `piece_tracker` tests pass unchanged. Mutation checks were detected. |
| 2 | Decisions reach the download mechanism | PASS | `Reserve`, `Steal` and `Nothing` take effect. Invalid decisions are rejected with a fallback to the upstream algorithm. In an e2e test, a reverse-order scheduler drove the reservation order. |
| 3 | Piece hash verification preserved | PASS | The hash-verification path does not appear in the production diff. In an e2e test, corrupted blocks reached storage with a scheduler active, were rejected by the unchanged verification and were downloaded again. Output files were byte-identical. |
| 4 | No regression in basic downloading | PASS | All 47 base tests pass on the fork, including upstream e2e TCP/uTP. The controlled-torrent benchmark below shows no regression. |

### Confirmed results

- **Production patch:** +247 / −35 = **282 changed lines**, under the 400-line limit. No `unsafe`, no new dependencies. `clippy` output is identical to base, `fmt` is clean.
- **Tests:**
  - Base: 47 passed, 0 failed.
  - Fork: 65 passed, 0 failed. The 18 new tests are 12 unit and 6 e2e.
- **Final benchmark** (3 GiB controlled torrent, preregistered protocol, alternating base/fork runs, warm-up pair excluded):

  | Variant | Valid runs | Median | IQR/median |
  |---|---|---|---|
  | Base (`v9.1.0`) | 7 | 16.880 s | 3.5% |
  | Fork | 7 | 17.137 s | 2.3% |

  - Δ = **+1.5%**. That is within the preregistered threshold (|Δ| ≤ 10% with both IQR/median ≤ 10%).
  - All 16/16 transfers, warm-up included, exited successfully with a matching SHA-256.
  - The result means "no regression shown end-to-end". It does not mean "zero overhead".
- **Earlier result kept:** the earlier 200 MiB benchmark was INCONCLUSIVE because it was too noisy (base IQR/median 10.6%). It stays in the report as history. The 3 GiB benchmark, with rules written before the measurement, replaced it as the deciding measurement.
- **Independent review** (2026-11-26, analysis only):
  - The Core agent checked the patch. It confirmed the line counts and that the hash-verification and peer-wire code is not touched.
  - The QA agent recomputed the benchmark statistics from the raw CSV. They match the report.
  - Neither agent re-ran the test suite. The test results are as stated in the report.

### Spike limitations (open, not resolved)

- **Test environment:** the benchmark ran locally over loopback, with one seeder and one client on one machine. No real-network conditions (latency, packet loss) were tested.
  - Further caveats: n = 7 per variant with no confidence intervals. Windows Defender real-time protection was already off before the experiment (found state, not changed by the spike). User applications were running in the background.
  - At about 180 MiB/s the bottleneck may be the disk or loopback rather than piece selection.
- **Interoperability:** no tests with other BitTorrent clients (e.g. qBittorrent, Transmission) at this stage. Upstream tests that use an external client stay ignored.
- **Long `Nothing` decisions:** a `Nothing` lasting longer than upstream `read_write_timeout` (10 s) can make upstream disconnect the peer.
  - An outgoing peer is then re-queued with exponential backoff (min. 10 s, ×6, max. 3600 s). An incoming peer is not reconnected.
  - The scheduler cannot wake the requester, so it may take up to 5 s to react.
  - `Nothing` is therefore suitable only for short pauses. Keeping idle connections alive would need a separate patch.
- **Cost of scanning large piece lists:** `select()` runs synchronously under the piece tracker's write lock.
  - The hook itself has no measurable cost.
  - A scheduler that iterates the whole in-flight view costs about +6…+17 µs per call at 256–2048 in-flight pieces.
  - Upstream `acquire` already scans the full queue, at about 35–44 µs with 8,192 pieces.
  - Smart Transfer must compute scores outside `select()` and keep `select()` cheap.
  - Only `DefaultScheduler` was benchmarked. Future schedulers need their own measurements.
- **Scheduler `Steal`** bypasses upstream's time thresholds. Smart Transfer must avoid unnecessary steals itself.
- **Test coverage gap:**
  - Upstream e2e fault injection never activates, because of a bug in upstream test utilities. The upstream e2e tests alone therefore do not exercise hash failure.
  - The spike's own hash-failure e2e test covers it, but it is probabilistic.
- **Report inconsistency:** the report gives the fork's ignored-test count as both 5 and 6. This does not affect the verdict, but it should be fixed in the report.

If integrating the patch into LocalTorrent invalidates any of the four results above, this ADR returns to review. See *Conditions for Reconsideration*.

## MVP Constraints

- No native BitTorrent v2 (BEP 52) is accepted for the MVP. Hybrid v1+v2 torrents are handled through their v1 metadata; end-to-end behavior is not yet verified.
- The choker needs a separate solution. Upstream unchokes every peer unconditionally (`peer_connection.rs:342`).
- A hash-fail event needs an extension. Upstream handles hash failures internally and exposes no public event.
- Errors from `on_piece_completed` must not be ignored. Upstream only logs them (`live/mod.rs:851`), so a patch must propagate them.
- Smart Transfer must not directly take over Core responsibilities. It supplies decisions through an interface. Core keeps the peer-wire protocol and hash verification (`module-contracts.md` §2–3).

## Alternatives Considered

| Alternative | Why not chosen |
|---|---|
| **libtorrent 2.1.3 via FFI** | Most complete protocol support: v2, choker, BEP 6, piece priorities 0–7, piece deadlines, `peer_plugin` hooks. Rejected for four reasons. (1) Its piece picker is also internal, so Smart Transfer could only act in an advisory role. (2) No maintained Rust bindings exist, so a custom `cxx`/`autocxx` bridge would be needed. (3) The Windows build needs Boost and OpenSSL. (4) It would run a second runtime (Boost.Asio) alongside Tokio. In addition, a custom `disk_interface` must implement hashing itself, which conflicts with Core owning verification. |
| **Custom engine** | Rejected under the "prefer proven libraries" rule. It would cost far more and put protocol interoperability at risk. |
| **librqbit unmodified** | Rejected. The public API offers no way to control piece scheduling or peer behavior, which Smart Transfer requires. |

## Consequences

- **Core:** a thin layer over `librqbit::Session` / `Api` and the vendored fork. Core owns the fork's patch set.
- **Smart Transfer:** controls scheduling through the `PieceScheduler` trait introduced by the fork patch and validated in the Scheduler Spike. Until the patch is integrated into LocalTorrent, only coarse control exists (`only_files`, `peer_max_request_window`).
- **Storage:** implements `TorrentStorage`. Upstream writes chunks before piece verification. Storage must therefore treat written data as unverified until `on_piece_completed`, and must never cache unverified data.
- **Maintenance:** each upstream release needs a rebase of the patch set. `torrent_state/live/mod.rs` is a large file that changes often upstream.

## Risks

- **Bus factor:** upstream effectively has a single maintainer. Large external PRs remain open: #748 (v2), #737 (choker), #743 (BEP 6), #725 (peer policy).
- **Breaking changes:** major versions come out roughly once a year (9.0.0 was released 2026-08).
- **Fork drift:** patches touching private modules may conflict with upstream refactors.
- **Swarm behavior:** without a choker, upload behavior may differ from established clients and from private-tracker expectations. This is unverified.
- **Endgame:** upstream "steal" logic replaces classic endgame mode. Its performance on partial swarms is unverified.

## Conditions for Reconsideration

Reopen this decision if any of the following happens:
- Integrating the scheduler patch into LocalTorrent fails any of the four spike conditions.
- Native BitTorrent v2 becomes a hard MVP requirement.
- Maintaining the fork exceeds an acceptable effort per upstream release. The threshold is not yet defined; the spike did not set it.
- Upstream becomes unmaintained or changes its license.
- The choker or peer-policy patches turn out to require restructuring Core beyond a minimal patch set.

If reconsidered, libtorrent via FFI, with Smart Transfer in an advisory role, is the primary fallback.

## References

- Feasibility study (2026-11-25): librqbit `v9.1.0` vs libtorrent `v2.1.3`.
- Scheduler Spike report (2026-11-25, final benchmark 2026-11-26): `rqbit-spike-work/scheduler-spike-report.md`, with the patch `scheduler-spike.patch` and raw data in `bench/`. Stored outside this repository.
- librqbit, tag `v9.1.0`: <https://github.com/ikatson/rqbit/tree/v9.1.0>
  - `crates/librqbit/src/lib.rs` — public and private modules
  - `crates/librqbit/src/storage/mod.rs` — `TorrentStorage`, `StorageFactory`
  - `crates/librqbit/src/piece_tracker.rs` — piece reservation and steal logic
  - `crates/librqbit/src/torrent_state/live/mod.rs` — `on_piece_completed`, hash-fail handling
  - `crates/librqbit/src/peer_connection.rs` — unconditional unchoke
  - Upstream PRs/issues: #70, #546, #554, #725, #737, #743, #748
- libtorrent, tag `v2.1.3`: <https://github.com/arvidn/libtorrent/tree/v2.1.3>
  - `include/libtorrent/extensions.hpp` — plugin API
  - `include/libtorrent/disk_interface.hpp` — custom storage interface
  - `include/libtorrent/aux_/piece_picker.hpp` — internal piece picker
- Project: `CLAUDE.md`, `docs/architecture/overview.md`, `docs/architecture/module-contracts.md`
