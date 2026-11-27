<div align="center">

<img src="assets/app-icon.svg" width="112" alt="LocalTorrent logo">

# LocalTorrent

**A fast, local-first BitTorrent client for Windows, with built-in file security scanning.**

No cloud. No accounts. No telemetry. Just your downloads, verified and checked.

[![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)
![Platform: Windows](https://img.shields.io/badge/platform-Windows%2010%2F11-0078D6.svg)
![Rust](https://img.shields.io/badge/Rust-2024-000000.svg?logo=rust)
![Tauri](https://img.shields.io/badge/Tauri-2-24C8DB.svg?logo=tauri)
![React](https://img.shields.io/badge/React-19-61DAFB.svg?logo=react&logoColor=black)
![Status: pre-beta](https://img.shields.io/badge/status-pre--beta-orange.svg)

[Features](#features) · [Screenshots](#screenshots) · [Benchmarks](#benchmarks) · [Getting started](#getting-started) · [Security](#deepguard-security-scanning) · [Docs](#documentation)

<img src="assets/screenshots/list-light.png" alt="LocalTorrent main window" width="860">

</div>

---

## Why LocalTorrent?

Most torrent clients stop caring about a file once its hashes match. **A correct hash only proves the file is what the uploader published — not that it is safe.** LocalTorrent adds a security layer on top of a modern, standards-compliant BitTorrent engine, and it is built to never lose or corrupt your data, even if the app or the PC is killed mid-download.

## Features

### ⬇️ Downloading
- **Magnet links and `.torrent` files** — paste (`Ctrl+V`), drag & drop or use the Add dialog.
- **Standard protocol, modern transport** — TCP and **uTP**, DHT, trackers, PeX, tit-for-tat **choker** with optimistic unchoke.
- **Protocol encryption (MSE/PE)** — disabled / prefer / require, compatible with qBittorrent's "require encryption" mode.
- **File selection** — download only the files you need.
- **Queue** — limit active downloads and seeds, reorder with `Alt+↑/↓`.
- **Seeding goals** — stop at a ratio or after a seeding time, globally or per torrent.
- **Live speed limits** — applied instantly, no restart.

### 🛡️ Safety and integrity
- **Crash-safe persistence** — SQLite state plus fsync-before-bitfield ordering; verified by hard-kill tests during download and during checking.
- **Path protection** — malicious paths in torrents (`..`, absolute paths, NTFS streams, `CON`/`NUL`, trailing dots…) are rejected before anything touches the disk.
- **Corrupted-piece recovery** — bad pieces from lying peers are detected, discarded and re-downloaded.
- **Missing-drive detection** — if a download folder disappears (unplugged USB disk), the torrent stops with a clear message instead of writing elsewhere.

### 🔒 Privacy
- **VPN kill switch** — bind all BitTorrent traffic to one network interface; if it disappears, every transfer pauses and resumes when it comes back.
- **"No P2P connections – check your VPN"** — the app tells you when your network or VPN silently blocks BitTorrent, instead of leaving a magnet stuck on metadata.
- **Local-first** — no account, no cloud service, no telemetry.

### 🎨 Desktop experience
- Light, dark and system themes; Polish and English.
- Keyboard-first: full keyboard navigation, context menus, visible focus, WCAG AA contrast.

## Screenshots

<table>
<tr>
<td width="50%"><img src="assets/screenshots/deepguard-dark.png" alt="DeepGuard security report"><br><sub><b>DeepGuard report</b> — a malicious file moved to quarantine, per-layer results.</sub></td>
<td width="50%"><img src="assets/screenshots/network-dark.png" alt="Network and VPN settings"><br><sub><b>Network settings</b> — bind traffic to your VPN interface (kill switch).</sub></td>
</tr>
</table>

<sub>Screenshots show demo data.</sub>

## Benchmarks

Local loopback benchmark against **qBittorrent 5.3.1**: same files, same local seeders, 5 alternating runs per cell. Times run from adding the torrent until it is complete and hash-verified; lower is better.

| Data | Scenario | LocalTorrent | qBittorrent |
|---|---|---|---|
| 512 MiB file | 1 seeder, no limit | **3.09 s** (165.7 MiB/s) | 5.00 s (103.5 MiB/s) |
| 512 MiB file | 4 seeders × 8 MiB/s | **15.04 s** (34.0 MiB/s) | 17.65 s (29.0 MiB/s) |
| 2 000 small files | 1 seeder, no limit | **3.51 s** | 5.83 s |
| 2 000 small files | 4 seeders × 8 MiB/s | **5.94 s** | 9.84 s |

> **Caveat:** this is a local benchmark on one machine (no latency, no packet loss, librqbit seeders). It shows client overhead and how well each client pulls from capped peers, **not** internet speed in real swarms. Method, CPU figures and interoperability results: [docs/reports/benchmark-qbittorrent.md](docs/reports/benchmark-qbittorrent.md).

## DeepGuard security scanning

When a torrent completes, **DeepGuard** checks every downloaded file in several layers:

| Layer | What it does |
|---|---|
| **File type** | Detects the real type and flags mismatches (e.g. a program disguised as `video.mp4.exe`). |
| **Heuristics** | Double extensions, executables inside media or document packs, and similar red flags. |
| **Archives** | Looks inside ZIP files with strict limits against zip bombs. |
| **YARA** | Signature rules via [`yara-x`](https://github.com/VirusTotal/yara-x). |
| **Your antivirus** | Asks the antivirus you already have — Microsoft Defender, Norton, ESET… — through Windows **AMSI**. |

- Malicious files are **moved to quarantine, never silently deleted**, and can be restored after an explicit confirmation.
- Results are honest: LocalTorrent says **"no known threats found"**, never "safe", and marks partial scans as partial.
- LocalTorrent **never disables or bypasses** your antivirus.

## Getting started

> **Status:** pre-beta. There is no signed installer release yet — build from source for now.

### Requirements
- Windows 10 or 11 (x64)
- [Rust](https://rustup.rs/) (stable) and [Node.js](https://nodejs.org/) 20+
- [WebView2](https://developer.microsoft.com/microsoft-edge/webview2/) (preinstalled on Windows 11)

### Run from source
```powershell
git clone https://github.com/ThunRamiel/LocalTorrent.git
cd LocalTorrent
npm.cmd install
npm.cmd --prefix ui install
npm.cmd run dev
```

> Using `npm.cmd` avoids PowerShell's script execution policy error (`npm.ps1 cannot be loaded`).

### Build the installer
```powershell
npm.cmd run tauri build
```

### Run the test suite
```powershell
npm.cmd run check   # rustfmt, clippy, Rust unit + integration tests, UI tests
```

## Troubleshooting

**A magnet stays on "fetching metadata" with 0 peers** — your network or VPN is most likely blocking BitTorrent ports. Switch to your VPN provider's P2P server, or turn the VPN off (your IP address will then be visible to peers). See the [troubleshooting guide](docs/user/en/README.md).

## Architecture

```
ui/                 React + TypeScript interface
src-tauri/          thin Tauri shell (commands and events)
crates/engine/      engine facade
  core/             torrents, queue, seeding, network binding, DeepGuard integration
  storage/          SQLite persistence and crash recovery
  deepguard/        file-security scanning (type ID, heuristics, archives, YARA, AMSI)
vendor/rqbit/       vendored librqbit fork, every patch listed in VENDOR.md
```

Built on **[librqbit](https://github.com/ikatson/rqbit)**, with documented patches for crash safety, VPN binding, choking and protocol correctness ([`vendor/rqbit/VENDOR.md`](vendor/rqbit/VENDOR.md)). Design and contracts live in [`docs/`](docs/).

## Documentation

- 📘 User guide: [English](docs/user/en/README.md) · [Polski](docs/user/pl/README.md)
- 🗺️ [Roadmap and stage status](docs/roadmap.md)
- 🧩 [Architecture contracts](docs/architecture/contracts.md)
- 📊 [Stage reports](docs/reports/) (Polish)

## Roadmap

- [x] Core client: magnets, `.torrent`, pause/resume, persistence, crash recovery
- [x] Queue, seeding goals, file selection, speed limits, uTP, VPN kill switch
- [x] DeepGuard scanning and quarantine
- [x] Protocol parity: choker, BEP 6 (opt-in)
- [x] P2P-blocked detection
- [x] Interop with qBittorrent: TCP, uTP, encryption, magnets, kill-and-resume (SHA-256 verified)
- [x] Protocol encryption (MSE/PE)
- [ ] Long-run soak test (24 h)
- [ ] Signed Windows installer and auto-update
- [ ] Download-speed research (after 1.0)

## License

[Apache License 2.0](LICENSE). The vendored [librqbit](https://github.com/ikatson/rqbit) is Apache-2.0 as well.
