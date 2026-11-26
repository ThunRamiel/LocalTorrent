# LocalTorrent: Roadmap

Approved by the owner on 2026-11-26. This file is the single source of truth for stage status.

## Owner decisions (2026-11-26)

| Topic | Decision |
|---|---|
| Platform | Windows first; keep code portable |
| Git | Local commits after each finished step; private GitHub repo; push only on owner request |
| License | Open source, Apache-2.0 (same as librqbit) |
| Verified cache (dedup across torrents) | After MVP |
| DeepGuard engines | Windows Defender (on-demand `MpCmdRun`), own heuristics, YARA via `yara-x`. No ClamAV |
| UI languages | Polish and English from the alpha |
| MVP extras | Bind traffic to a network interface (VPN kill switch) only. RSS, search, Web UI, streaming: later or never |
| Updates | Auto-update via GitHub Releases; code signing later |
| Interop tests | qBittorrent and Transmission installed locally (E10) |
| Smart Transfer (custom piece scheduler) | Deferred past the first release; the PieceScheduler hook stays in the fork |
| Parallel agents | Up to 3 at a time (owner asked for more parallelism, 2026-11-26); only on disjoint directories |
| Visual design | Main architect's choice; mockup `docs/design/mockup.html` accepted as the starting direction |
| Real-network test | Allowed: one legal torrent (Debian netinst), file deleted afterwards |
| Windows Firewall | Main architect may allow LocalTorrent through the firewall for tests (owner pre-approved) |
| Default download folder | `Downloads\LocalTorrent` |

## Principles

- Ship a working simple client first, then persistence, then security, then smart features.
- Smart Transfer ships only with a measured gain over the default scheduler.
- Modular monolith: one backend crate, `crates/engine`, with module directories. Each agent edits only its own directory; the main session owns shared interfaces (`engine/src/api`, events, errors) and `src-tauri/`.

## Layout

```
vendor/rqbit/        librqbit fork (see VENDOR.md)
crates/engine/src/
  core/              bittorrent-core
  storage/           storage-engineer
  deepguard/         deepguard-security
  transfer/          smart-transfer
src-tauri/           main session (thin Tauri commands/events)
ui/                  ui-engineer
docs/                architecture, decisions, reports
```

## Stages

| # | Stage | Owner → verifier | Done when | Status |
|---|---|---|---|---|
| E0 | Housekeeping: initial commit, vendor fork, doc fixes | main | clean repo, vendored fork tests pass | done 2026-11-26 (librqbit 65 passed, 0 failed, 6 ignored) |
| E1 | Contracts: engine API, events, errors, Tauri commands, torrent lifecycle, SQLite schema v1 | main → QA review | interfaces frozen (doc and type code) | done 2026-11-26 (doc frozen; type code moves to E2) |
| E2 | Skeleton: workspace, Tauri, React, tracing, i18n, `check` script | main | app opens, `check` is green | done 2026-11-26 |
| E3 | Engine hardening: fastresume off, propagate `on_piece_completed` errors, hash-fail event, panic/abort cleanup test | bittorrent-core → QA | patches listed in VENDOR.md, tests green | done 2026-11-26 (librqbit 68 passed; QA approved) |
| E4 | Core: magnet and .torrent, pause, resume, remove, status stream, graceful shutdown | bittorrent-core → QA | integration tests download a local test torrent | done 2026-11-26 (QA approved after fixes) |
| E5 | UI v1: torrent list, add, details, peers, settings (parallel with E4) | ui-engineer → QA | **ALPHA**: real downloads from the UI | done 2026-11-26 (Debian netinst over the real network, SHA-256 OK) |
| E6 | Persistence: SQLite, restore after restart, fsync before persisting have-bits, re-enable fastresume, disk full, path traversal | storage-engineer → QA | survives kill and restart without corruption | done 2026-11-26 (kill test 5/5 with fastresume on; QA pending) |
| E7 | Transfer features: limits, queue, seeding ratio/time, file selection, ETA, interface binding, uTP enabled (interop-tested) | bittorrent-core and ui → QA | MVP feature-complete | |
| E8 | DeepGuard: type ID, heuristics, archives with limits, Defender, YARA, quarantine, report view (parallel with E6/E7) | deepguard-security and ui → QA | EICAR detected and quarantined; no false "safe" claims | |
| E9 | Protocol parity (replaces Smart Transfer, owner decision 2026-11-26): choker (tit-for-tat, optimistic unchoke; starting point upstream PR #737), BEP 6 Fast Extension (evaluate PR #743, defer if too invasive), before/after benchmark vs qBittorrent | bittorrent-core → QA | each feature enabled only on a measured gain or a protocol-correctness need; algorithms from specs/BSD/Apache sources, no GPL code | |
| E10 | QA campaign: interop, corrupted pieces, kill tests, disk full, 24 h run | qa-engineer → agents fix | **BETA** | |
| E11 | Release: Windows installer, GitHub auto-update, user docs | main | installable build | |

After each stage: a short report in `docs/reports/` (Polish), and QA verification for stages marked "→ QA".
