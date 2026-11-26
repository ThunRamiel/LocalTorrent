# LocalTorrent - Project Instructions

## Project Overview

LocalTorrent is a local-first desktop BitTorrent client.

Goals:
- Standard BitTorrent protocol compatibility.
- Intelligent transfer scheduling.
- Verified local caching.
- Download recovery and integrity protection.
- Multi-layer file security analysis.
- Professional desktop user experience.

No mandatory cloud infrastructure, VPS, remote workers or cloud storage.

## Technology Stack

Backend:
- Rust
- Tokio
- Tauri

Frontend:
- React
- TypeScript
- CSS

Data:
- SQLite for metadata, configuration and statistics.
- Filesystem for downloaded data and cache.

Logging:
- tracing

BitTorrent engine:
- librqbit 9.1.0, vendored fork in `vendor/rqbit` (ADR-0001, `docs/decisions/`).
- Every fork patch is listed in `vendor/rqbit/VENDOR.md`. Keep patches minimal.
- Do not assume an engine extension point exists without verifying it in the vendored source.

Plan and stage status: `docs/roadmap.md`.

## Architecture Modules

### 1. BitTorrent Core
- Magnet and torrent metadata.
- Trackers, DHT, PeX and peer discovery.
- Peer connections and peer-wire protocol.
- Piece management.
- Download and upload sessions.

### 2. Smart Transfer Engine
- Peer performance analysis.
- Peer scoring.
- Piece scheduling.
- Adaptive request management.
- Useful throughput optimization.

### 3. DeepGuard Security Engine
- File identification.
- Static analysis.
- Signature and hash checks.
- Heuristic detection.
- Quarantine and security reports.

### 4. Storage, Cache & Recovery
- Storage management.
- Verified-piece cache.
- Integrity verification.
- Atomic writes.
- Interrupted download recovery.

### 5. Desktop UI
- React and TypeScript.
- Download management.
- Peer information.
- Analytics.
- Cache and security views.
- Settings.

### 6. QA & Testing
- Unit tests.
- Integration tests.
- Interoperability tests.
- Security tests.
- Performance benchmarks.

## Architecture Rules

- Keep the application modular.
- Define interfaces before implementing cross-module functionality.
- Do not duplicate responsibilities between modules.
- Keep business logic out of the frontend.
- Avoid unnecessary abstractions.
- Prefer proven libraries over custom implementations.
- Do not introduce microservices.
- Do not create a custom P2P protocol.
- Preserve standard BitTorrent interoperability.

## Security Rules

- Valid piece hashes do not prove that a file is safe.
- Unknown files must not automatically be classified as malicious.
- Never claim 100% malware detection.
- Never disable or bypass Windows Defender or other antivirus software.
- Do not silently delete suspicious files.
- Use quarantine and explicit security reporting.
- Prefer mature scanning engines over implementing a complete antivirus engine from scratch.

## Storage Rules

- Never store large downloaded files in SQLite.
- Cache only verified data with confirmed identity.
- Use safe write operations.
- Handle disk-full errors.
- Support interrupted download recovery.
- Protect existing data against corruption.

## Development Rules

Before implementing a feature:
1. Understand the existing architecture.
2. Identify affected modules.
3. Check existing interfaces.
4. Define expected behavior.
5. Implement the smallest correct solution.
6. Add tests.
7. Verify existing functionality.

Never:
- Pretend code was tested when it was not.
- Invent benchmark results.
- Hide errors.
- Remove validation to simplify implementation.
- Rewrite unrelated modules without approval.

## Agent Coordination

- Each agent must have a clearly defined scope.
- Avoid simultaneous edits to the same files.
- Communicate interface changes.
- Verify agent work before integration.
- The main architect coordinates integration.
- QA independently verifies critical functionality.

## Testing

Use legal and controlled test data:
- Linux ISO torrents.
- Public-domain content.
- Self-created test torrents.
- EICAR for antivirus integration tests.

Test:
- Missing peers.
- Partial swarms.
- Interrupted downloads.
- Corrupted pieces.
- Disk errors.
- Resume behavior.
- Interoperability with established BitTorrent clients.

## Engineering Priorities

1. Correctness.
2. Data integrity.
3. Security.
4. Protocol compatibility.
5. Reliability.
6. Performance.
7. User experience.

Never sacrifice correctness or security for benchmark numbers.
