# LocalTorrent: Roadmap

Approved by the owner on 2026-11-26. This file is the single source of truth for stage status.

## Owner decisions (2026-11-26)

| Topic | Decision |
|---|---|
| Platform | Windows first; keep code portable |
| Git | Local commits after each finished step; private GitHub repo; push automatically after each finished stage (owner decision 2026-11-26) |
| License | Open source, Apache-2.0 (same as librqbit) |
| Verified cache (dedup across torrents) | After MVP |
| DeepGuard engines | Installed antivirus via AMSI (any provider: Norton, Defender, ESET…), `MpCmdRun` as fallback; own heuristics, YARA via `yara-x`. No ClamAV |
| UI languages | Polish and English from the alpha |
| MVP extras | Bind traffic to a network interface (VPN kill switch) only. RSS, search, Web UI, streaming: later or never |
| Updates | Auto-update via GitHub Releases; code signing later (needed: Norton's sandbox quarantines new unsigned binaries that detect malware, seen 2026-11-26) |
| Interop tests | qBittorrent and Transmission installed locally (E10) |
| Smart Transfer (custom piece scheduler) | Deferred past the first release; the PieceScheduler hook stays in the fork |
| Parallel agents | Up to 3 at a time (owner asked for more parallelism, 2026-11-26); only on disjoint directories |
| Visual design | Main architect's choice; mockup `docs/design/mockup.html` accepted as the starting direction |
| Real-network test | Allowed: one legal torrent (Debian netinst), file deleted afterwards |
| Windows Firewall | Main architect may allow LocalTorrent through the firewall for tests (owner pre-approved) |
| Default download folder | `Downloads\LocalTorrent` |
| Download-speed R&D | Owner request 2026-11-26: a background researcher looks for original ways to download faster than qBittorrent (stage R1). Experiments run in a sandbox first. Owner decision (2026-11-26, later the same evening): start R1, the researcher and any new ideas only after ALL stages E6–E11 are finished |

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
| E6 | Persistence: SQLite, restore after restart, fsync before persisting have-bits, re-enable fastresume, disk full, path traversal | storage-engineer → QA | survives kill and restart without corruption | done 2026-11-26 (QA REJECT on F1 fixed with regression tests in c999ead + 5cca65d; F2–F5 fixed too) |
| E7 | Transfer features: limits, queue, seeding ratio/time, file selection, ETA, interface binding, uTP enabled (interop-tested) | bittorrent-core and ui → QA | MVP feature-complete | done 2026-11-27 (core 5cca65d; UI v2 + Tauri wiring; open: weak_host_send warning, uTP-only test, native folder picker) |
| E8 | DeepGuard: type ID, heuristics, archives with limits, antivirus via AMSI (Defender fallback), YARA, quarantine, report view (parallel with E6/E7) | deepguard-security and ui → QA | EICAR detected and quarantined; no false "safe" claims | done 2026-11-27 (QA APPROVE WITH CHANGES: M1–M3, m1–m5 fixed with tests; AMSI verified with Norton; open: cancellable scans, real-AV end-to-end in E10) |
| E9 | Protocol parity (replaces Smart Transfer, owner decision 2026-11-26): choker (tit-for-tat, optimistic unchoke; starting point upstream PR #737), BEP 6 Fast Extension (evaluate PR #743, defer if too invasive), before/after benchmark vs qBittorrent | bittorrent-core → QA | each feature enabled only on a measured gain or a protocol-correctness need; algorithms from specs/BSD/Apache sources, no GPL code | implemented 2026-11-27, awaiting QA (VENDOR.md rows 16–20; choker on: local swarm −7…−13%; respect_peer_choke on: BEP 3 correctness; BEP 6 off: no measured gain; qBittorrent baseline not measured, needs owner OK; report E9-protocol-parity.md) |
| E10 | QA campaign: interop, corrupted pieces, kill tests, disk full, 24 h run. Before it (bittorrent-core + ui, after E9): P2P-blocked detection: no tracker/DHT/peer success for ~2–3 min → notice `network.p2p_blocked` + status bar, text: likely a VPN without P2P support, switch to a P2P server or disable VPN (IP becomes visible) — owner report 2026-11-27 | qa-engineer → agents fix | **BETA** || done 2026-11-27 except owner items (24 h soak, real-AV EICAR, disk-full VHD, P2P detection on owner VPN): corruption/paths/uTP/kill/many-files tests, qBittorrent interop 12/12 incl. uTP + MSE, local benchmark (docs/reports/benchmark-qbittorrent.md) |
| E11 | Release: Windows installer, GitHub auto-update, user docs (incl. "No peers / magnet stuck on metadata": VPN without P2P; kill-switch tip: pick a P2P VPN server) | main | installable build || 0.9.0 installer built (NSIS, per-user, EN/PL); user docs pl/en; README. Left: code signing (certificate), auto-update keys, publishing the GitHub release (owner) |

### R1: download-speed R&D (after E11; nothing from this list is implemented before then)

Goal: download faster than qBittorrent in real swarms, with measured proof. In a single-seeder test every good client is limited by the seeder, so gains can only come from **more sources** or from **getting peers to upload to us**.

| # | Idea | Kind | Expected gain | Cost |
|---|---|---|---|---|
| R1.0 | Swarm simulator: dozens of local peers with capped upload and tit-for-tat, plus a qBittorrent baseline. Required first: today's single-seeder benchmark cannot show any of the gains below | infrastructure | none by itself | medium |
| R1.1 | Auto upload cap: measure RTT under load and keep upload just below the point where the uplink queues, so download ACKs are not delayed (bufferbloat) | original (qBit has only a manual cap; LEDBAT covers uTP only) | large on asymmetric home links with no manual limit | low |
| R1.2 | Web seeds (BEP 19, `url-list`): missing in our fork, qBit has them | parity gap | large on torrents with HTTP mirrors | low–medium |
| R1.3 | Reciprocity-aware choker: larger neighbor set, upload proportional to what each peer returns (fair PropShare-style, no free-riding). BitTyrant (NSDI 2007) reported a median +70% for 1 Mbit peers | research-based | medium, swarm-dependent | medium (ties into E9 choker) |
| R1.4 | "Trade-value" piece selection: first fetch pieces wanted by fast peers that are not yet interested in us, so they unchoke us | hypothesis (not found in the literature) | unknown, measure | medium |
| R1.5 | Fast start: remember fast peers per torrent, reconnect at once on resume; race many connection attempts and keep the fastest | known techniques | first minutes only | low |
| R1.6 | Cross-swarm v2: identical files share the BEP 52 root hash across torrents → fetch one file from several swarms or from a local copy | original in practice | large where it applies | high (fork has no v2) |
| R1.7 | Privacy: I2P support (anonymous swarms, as qBittorrent ≥ 4.6) — owner idea 2026-11-27 | parity / privacy | anonymity vs the swarm (slow, separate swarms) | high (needs an I2P router) |
| R1.8 | Privacy: VPN leak check at start — verify all traffic incl. tracker DNS leaves via the bound interface; resolve tracker names through the bound interface | privacy | closes the documented DNS limitation | medium |

Rules: researcher (`smart-transfer` role) works only in a sandbox (scratch crate/worktree, local peers) until a gain is measured against the documented baseline; nothing enters `vendor/` or `crates/` without that proof and QA. No changes that harm the swarm (no free-riding, no protocol violations). Results go to `docs/reports/R1-*.md`.

After each stage: a short report in `docs/reports/` (Polish), and QA verification for stages marked "→ QA".
