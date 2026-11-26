# LocalTorrent - Architecture Overview

## 1. Project Principles

LocalTorrent is a local-first desktop BitTorrent client.

Core principles:
- Standard BitTorrent protocol compatibility.
- Local processing and storage.
- No mandatory cloud infrastructure.
- Modular architecture.
- Data integrity and security.
- Measurable performance improvements.

## 2. Technology Stack

| Layer | Technology |
|---|---|
| Backend | Rust |
| Async runtime | Tokio |
| Desktop framework | Tauri |
| Frontend | React |
| Frontend language | TypeScript |
| Database | SQLite |
| Logging | tracing |

BitTorrent engine: librqbit 9.1.0 as a vendored fork with a minimal patch set.
Status: Accepted (Scheduler Spike passed 2026-11-26).
See [ADR-0001](../decisions/ADR-0001-bittorrent-engine.md).

## 3. High-Level Architecture

The application consists of the following logical modules:

1. BitTorrent Core
2. Smart Transfer Engine
3. Storage, Cache & Recovery
4. DeepGuard Security Engine
5. Desktop UI
6. QA & Testing

These are logical boundaries, not necessarily separate processes or Rust crates.

## 4. Module Responsibilities

### 4.1 BitTorrent Core

Responsible for:
- Magnet URI parsing.
- Torrent metadata.
- Tracker communication.
- DHT and Peer Exchange.
- Peer discovery and connections.
- TCP and uTP transport where supported.
- Peer-wire protocol.
- Piece management.
- Download and upload sessions.

The Core owns protocol correctness and peer communication.

### 4.2 Smart Transfer Engine

Responsible for:
- Peer performance analysis.
- Peer scoring.
- Piece selection strategy.
- Request scheduling.
- Adaptive transfer decisions.
- Throughput measurements.

The engine makes scheduling decisions but does not implement the BitTorrent protocol itself.

### 4.3 Storage, Cache & Recovery

Responsible for:
- Download file management.
- Verified piece persistence.
- Cache management.
- Atomic writes.
- Data integrity checks.
- Resume state.
- Recovery after interruptions.
- Disk space monitoring.

SQLite stores metadata and state, not large downloaded files.

### 4.4 DeepGuard Security Engine

Responsible for:
- File identification.
- Static file analysis.
- Signature-based detection.
- Heuristic analysis.
- Security classification.
- Quarantine.
- Security reports.

Security analysis is separate from BitTorrent piece integrity verification.

Unknown files must not automatically be classified as malicious.

### 4.5 Desktop UI

Responsible for:
- Download management interface.
- Peer information.
- Transfer statistics.
- Cache monitoring.
- Security reports.
- Application settings.

The frontend must not implement BitTorrent protocol logic or storage operations directly.

### 4.6 QA & Testing

Responsible for:
- Unit tests.
- Integration tests.
- Interoperability tests.
- Security tests.
- Performance benchmarks.
- Regression tests.

QA verifies module behavior independently from implementation agents.

## 5. Simplified Data Flow

1. User adds a magnet URI.
2. BitTorrent Core retrieves metadata and discovers peers.
3. Smart Transfer Engine evaluates peers and scheduling options.
4. BitTorrent Core transfers pieces.
5. Core verifies piece hashes; Storage persists the accepted data.
6. DeepGuard analyzes available files.
7. Desktop UI displays progress and security results.
8. QA validates the complete workflow.

This is a logical overview. Actual execution may involve concurrent operations.

## 6. Communication Principles

- Modules communicate through explicit interfaces.
- Avoid direct access to another module's internal state.
- Define data structures before parallel implementation.
- Keep ownership of data and responsibilities explicit.
- Use asynchronous communication where appropriate.
- Propagate errors instead of silently ignoring them.
- Do not introduce unnecessary message brokers or abstractions.

## 7. Development Constraints

- Start as a single desktop application process.
- Do not introduce microservices.
- Do not create a custom P2P protocol.
- Preserve compatibility with standard BitTorrent clients.
- Prefer existing, maintained libraries.
- Benchmark performance claims.
- Avoid premature optimization.

## 8. Architecture Status

Status: Initial architecture definition.

Decided:
- BitTorrent engine: librqbit (see [ADR-0001](../decisions/ADR-0001-bittorrent-engine.md)).

Concrete interfaces: see [contracts.md](contracts.md).

Not yet finalized:
- Internal module interfaces.
- Rust crate structure.
- IPC contracts between Tauri and the frontend.
- Cache identity and eviction policy.
- Security scanning engine integration.

These decisions must be documented before implementation.
