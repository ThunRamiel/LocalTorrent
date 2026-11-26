# LocalTorrent - Module Contracts

## 1. General Rules

- Every module has one clearly defined responsibility.
- Modules must not modify another module's internal state directly.
- Cross-module communication must use explicit interfaces.
- Shared data structures must be documented.
- Errors must be propagated explicitly.
- Avoid unnecessary abstractions and duplicated logic.

## 2. BitTorrent Core

### Owns
- Torrent sessions and protocol state.
- Magnet and torrent metadata.
- Tracker, DHT and PeX communication.
- Peer connections and peer-wire protocol.
- Piece requests and received data.
- BitTorrent piece hash verification.
- Download and upload lifecycle.

### Provides
- Torrent session status.
- Peer and connection information.
- Received and verified piece data.
- Transfer statistics.
- Session events.

### Consumes
- Scheduling decisions from Smart Transfer Engine.
- Storage operations from Storage Manager.

### Must not
- Implement malware detection.
- Manage frontend state.
- Implement independent file caching logic.
- Bypass piece hash verification.

## 3. Smart Transfer Engine

### Owns
- Peer performance evaluation.
- Peer scoring.
- Piece selection strategy.
- Request scheduling policy.
- Adaptive transfer decisions.

### Provides
- Peer scores.
- Scheduling recommendations.
- Piece priority decisions.
- Performance metrics.

### Consumes
- Peer telemetry from BitTorrent Core.
- Transfer performance information.

### Must not
- Implement peer-wire protocol.
- Open peer connections independently.
- Write downloaded data to disk.
- Modify BitTorrent protocol state directly.

## 4. Storage, Cache & Recovery

### Owns
- Download file layout.
- Persistent piece storage.
- Verified cache.
- Atomic writes.
- Resume metadata.
- Recovery after interruption.
- Disk space monitoring.

### Provides
- Read and write operations.
- Piece persistence status.
- Resume information.
- Cache lookup results.
- Storage error reports.

### Consumes
- Piece data accepted by BitTorrent Core.
- Torrent and file identity metadata.

### Must not
- Make peer scheduling decisions.
- Implement BitTorrent networking.
- Classify files as malicious.

BitTorrent piece hash verification belongs to Core.
Storage is responsible for safe persistence and storage-level integrity.

## 5. DeepGuard Security Engine

### Owns
- File identification.
- Static analysis.
- Signature-based detection.
- Heuristic analysis.
- Security classification.
- Quarantine operations.
- Security reports.

### Provides
- Scan status.
- Threat findings.
- Security classification.
- Quarantine status.
- Analysis reports.

### Consumes
- File paths and file metadata from Storage.
- File content through controlled read access.

### Must not
- Replace BitTorrent piece verification.
- Modify torrent metadata.
- Silently delete suspicious files.
- Treat every unknown file as malicious.

## 6. Desktop UI

### Owns
- Visual presentation.
- User interaction.
- Local presentation state.
- Display of application events.

### Provides
- User commands through the Tauri backend boundary.
- User configuration changes.
- Requested application actions.

### Consumes
- Application state.
- Download events.
- Peer statistics.
- Storage information.
- Security reports.

### Must not
- Implement BitTorrent protocol logic.
- Access downloaded files directly for application operations.
- Implement security scanning.
- Make transfer scheduling decisions.

## 7. QA & Testing

### Owns
- Test strategy.
- Test cases.
- Regression testing.
- Interoperability testing.
- Performance benchmarks.
- Quality reports.

### Provides
- Test results.
- Reproduction steps.
- Defect reports.
- Acceptance status.

QA must independently verify critical functionality.

## 8. Cross-Module Data Flow

### Download
1. UI sends a request to add a torrent.
2. Core creates and manages the torrent session.
3. Core discovers peers and collects telemetry.
4. Smart Transfer evaluates peers and provides scheduling decisions.
5. Core requests and receives pieces.
6. Core verifies piece hashes.
7. Storage persists accepted piece data.
8. UI receives progress and status events.

### Security
1. Storage exposes available file information.
2. DeepGuard receives a scan request.
3. DeepGuard analyzes file content.
4. DeepGuard returns findings and classification.
5. DeepGuard quarantines files it classifies as malicious (move, never delete), using a Storage safe-move helper.
6. UI displays the result.

## 9. Error Handling

Every module must define:
- Its own error types.
- Recoverable and non-recoverable errors.
- Logging requirements.
- Retry behavior where appropriate.
- User-visible error information where necessary.

Modules must not silently discard errors.

## 10. Interface Maturity

This document defines logical boundaries only.

It does not finalize:
- Rust traits.
- Struct definitions.
- Event payload schemas.
- Tauri command signatures.
- Database schemas.
- Internal crate boundaries.

These must be designed and reviewed before implementation.

## 11. Change Management

Any change affecting another module's contract must:
1. Identify affected modules.
2. Explain the reason for the change.
3. Document compatibility impact.
4. Update this document.
5. Be reviewed by the main architect.

No agent may independently redefine shared architecture.
