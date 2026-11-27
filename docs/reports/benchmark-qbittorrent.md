# Benchmark: LocalTorrent vs qBittorrent (local, loopback)

Measured on 2026-11-27. Full method and the interop results are in the Polish stage report [`E10-plan.md`](E10-plan.md).

## Setup

- **Machine:** AMD Ryzen 7 8700F (16 threads), 32 GB RAM, Windows 11, system SSD.
- **Clients:** LocalTorrent engine (release build, default settings, choker on) vs **qBittorrent 5.3.1** (default settings, apart from loopback only, DHT off and multiple connections from the same IP allowed).
- **Seeders:** local librqbit sessions on `127.0.0.1`, TCP only.
  - **S1:** one seeder with no limit. Shows each client's throughput ceiling and overhead.
  - **S2:** four seeders, each capped at 8 MiB/s (32 MiB/s in total). Shows how well each client pulls from several slower peers.
- **Data:** deterministic and incompressible, 2 MiB pieces.
  - One 512 MiB file.
  - 2 000 files of 50–150 KiB each, about 200 MiB in total.
- **Timing:** from adding the torrent until it is complete and hash-verified. Every run starts from a fresh state. The clients alternate, 5 runs per cell.
- **CPU:** total process CPU time. qBittorrent's figure also includes serving our WebUI polling, so it is overstated.
- **Harness:** [`crates/engine/tests/e10_bench_qb.rs`](../../crates/engine/tests/e10_bench_qb.rs).

## Results

| Data | Scenario | Client | Time, s (mean ± sd) | Min / max, s | MiB/s | CPU, s |
|---|---|---|---|---|---|---|
| 512 MiB | S1: 1 seeder, no limit | **LocalTorrent** | **3.09 ± 0.02** | 3.06 / 3.12 | **165.7** | 3.20 |
| 512 MiB | S1: 1 seeder, no limit | qBittorrent | 5.00 ± 0.56 | 4.20 / 5.47 | 103.5 | 2.82 |
| 512 MiB | S2: 4 × 8 MiB/s | **LocalTorrent** | **15.04 ± 0.01** | 15.04 / 15.06 | **34.0** | 4.44 |
| 512 MiB | S2: 4 × 8 MiB/s | qBittorrent | 17.65 ± 0.44 | 17.18 / 18.35 | 29.0 | 3.84 |
| 2 000 files | S1: 1 seeder, no limit | **LocalTorrent** | **3.51 ± 0.09** | 3.39 / 3.62 | **56.9** | 2.12 |
| 2 000 files | S1: 1 seeder, no limit | qBittorrent | 5.83 ± 0.38 | 5.46 / 6.34 | 34.4 | 2.83 |
| 2 000 files | S2: 4 × 8 MiB/s | **LocalTorrent** | **5.94 ± 0.14** | 5.83 / 6.11 | **33.7** | 2.74 |
| 2 000 files | S2: 4 × 8 MiB/s | qBittorrent | 9.84 ± 0.46 | 9.06 / 10.31 | 20.3 | 2.88 |

## What this shows, and what it does not

- On loopback, LocalTorrent finished first in all four cells, with much lower run-to-run variance.
- Part of the gap is fixed start-up overhead in qBittorrent. It spends about 2 s in `checkingResumeData` before connecting, which weighs most on small torrents.
- In S2 LocalTorrent reaches about 34 MiB/s, which is everything the four capped seeders allow; the small excess over 32 MiB/s comes from the seeders' token-bucket burst.
- **This is not an internet benchmark.** There is no latency, no packet loss and no peer diversity, and all seeders run librqbit rather than libtorrent. It says nothing about speed in real swarms, where the limit is usually how much other peers upload to you. A real-swarm comparison on a public Debian torrent is planned.
- Each cell has 5 runs, all from one evening.

## Interoperability with qBittorrent

The same session also tested LocalTorrent and qBittorrent 5.3.1 against each other. The SHA-256 of every file was checked on the receiving side.

| qBittorrent mode | qB → LocalTorrent | LocalTorrent → qB |
|---|---|---|
| TCP (default) | ✅ `.torrent` and magnet, including a hard kill at 50 % and resume | ✅ `.torrent` and magnet |
| uTP only | ✅ `.torrent` and magnet (outgoing uTP fixed, re-tested the same night) | ✅ |
| Encryption required | ✅ MSE/PE (added, re-tested the same night) | ✅ |
| Encryption off | ✅ | ✅ |

LocalTorrent set to "require encryption" also works against qBittorrent's default "prefer", in both directions. In that setup, qBittorrent's first connection to us took about 70 s, likely because qBittorrent tries an unencrypted connection first and we refuse it.
