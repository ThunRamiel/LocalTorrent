# LocalTorrent: Interface Contracts (E1)

- **Status:** Frozen for E2 (2026-11-26). Changes after this follow `module-contracts.md` §11.
- **E7/E8 integration (2026-11-27):** §3, §4, §5, §6, §7, §9, §11, §13 updated for the E7/E8 Tauri commands and DeepGuard integration. UI shapes: `ui-api-e7-e8.md`.
- **Refines:** `module-contracts.md`, which keeps the logical boundaries. This file fixes the concrete interfaces.
- **Code:** in E2 the types below become `crates/engine/src/api/`, owned by the main session. From then on the code wins, and this doc is updated together with it.
- **Review:** QA review on 2026-11-26 returned APPROVE WITH CHANGES (20 findings). All of them are applied below. Engine facts were checked against `vendor/rqbit`, librqbit 9.1.0 plus the scheduler patch.

## 1. Process and crate layout

- One process: the Tauri app. One Tokio runtime (Tauri's); the engine does not create a second one.
- `crates/engine` holds all backend logic, in modules `api` (shared types, error catalog; main session), `core`, `storage`, `deepguard` and `transfer`.
- `src-tauri` is a thin adapter: Tauri commands become `Engine` calls, and engine events become Tauri events. No business logic.
- `ui` is React. It talks only to the commands and events in §5–§6.
- Dependency direction: `src-tauri → engine::api ← engine::{core,storage,deepguard,transfer}`. Modules use each other only through `engine::api` types. No cycles. Exception (E8): the DeepGuard report types (`SecurityReport`, `Verdict`, ...) are plain data defined in `deepguard` and re-exported from `api`; `core` calls `deepguard::Scanner` and the quarantine move helpers directly, because Core triggers scans (§9).

## 2. Identity

| ID | Definition |
|---|---|
| `TorrentId` | v1 info-hash, 40 lowercase hex chars. Base32 magnets are normalized to this. v2-only magnets are rejected (`core.unsupported_v2_only`). librqbit's per-session `usize` ids never leave `core`. |
| `FileIndex` | `u32`, the index in the torrent's file list (the same index as librqbit `only_files`) |
| `QuarantineId` | SQLite `INTEGER PRIMARY KEY` |

## 3. Engine facade (`engine::api::Engine`)

The engine is one concrete struct; there is no trait, because there is one implementation. It is shared as `Arc<Engine>`.

```rust
impl Engine {
    async fn start(cfg: EngineConfig) -> Result<Arc<Engine>, EngineError>;
    fn subscribe(&self) -> EventReceiver;                         // see §6
    async fn shutdown(&self) -> Result<(), EngineError>;

    async fn add(&self, src: AddSource, opts: AddOptions) -> Result<TorrentId, EngineError>;
    async fn pause(&self, id: &TorrentId) -> Result<(), EngineError>;   // idempotent
    async fn resume(&self, id: &TorrentId) -> Result<(), EngineError>;  // idempotent; retries Error
    async fn remove(&self, id: &TorrentId, delete_files: bool) -> Result<(), EngineError>;
    async fn set_file_selection(&self, id: &TorrentId, files: Vec<FileIndex>) -> Result<(), EngineError>; // E7
    async fn set_torrent_options(&self, id: &TorrentId, o: TorrentOptions) -> Result<(), EngineError>;    // E7: seed ratio/minutes
    async fn move_in_queue(&self, id: &TorrentId, pos: u32) -> Result<(), EngineError>;                   // E7: 0-based, one order for downloads and seeds, clamped to the end
    fn list_network_interfaces(&self) -> Result<Vec<NetInterface>, EngineError>;                           // E7
    fn network_status(&self) -> NetworkStatus;                                                              // E7: bound interface, address, online

    fn list(&self) -> Vec<TorrentSummary>;
    fn details(&self, id: &TorrentId) -> Result<TorrentDetails, EngineError>;   // partial for pending magnets
    fn peers(&self, id: &TorrentId) -> Result<Vec<PeerInfo>, EngineError>;      // empty for pending magnets

    fn settings(&self) -> Settings;
    async fn update_settings(&self, patch: SettingsPatch) -> Result<SettingsUpdate, EngineError>;

    // E8
    fn security_report(&self, id: &TorrentId) -> Result<TorrentSecurity, EngineError>; // { scanning, report: Option<SecurityReport> }
    async fn rescan(&self, id: &TorrentId) -> Result<(), EngineError>;   // queues; completed torrents only; no-op while scanning
    fn list_quarantine(&self) -> Result<Vec<QuarantineEntry>, EngineError>; // not restored; survives removal of the torrent
    async fn quarantine_restore(&self, q: QuarantineId) -> Result<(), EngineError>;
    async fn deepguard_status(&self) -> Result<EngineInfo, EngineError>; // antivirus engine DeepGuard would use now, YARA versions
}
// EngineConfig.scanner: Option<ScanHook> replaces the DeepGuard scanner (tests; never set by the app).

enum AddSource { Magnet(String), TorrentFile(Vec<u8>) }
struct AddOptions { save_path: Option<PathBuf>, paused: bool, files: Option<Vec<FileIndex>>, use_existing_files: bool }
```

### Input validation (at this boundary)

- A `Magnet` value must be `magnet:?xt=urn:btih:` or a bare 40-hex or 32-base32 hash. Anything else is `InvalidInput`. librqbit also fetches `http(s)` URLs; we do not pass them through.
- A magnet's `so=` (select-only) field is ignored. File selection comes only from `AddOptions.files`.
- `TorrentFile` must be valid bencode, at most 10 MiB, and have v1 info.
- `save_path` must be absolute, exist and be writable. File indices must be in range.
- Every file path in the torrent must pass the path policy (§8.4) before any file is created.

### Add flow

1. Parse the source and get the `TorrentId`. If the id is already known, active or pending, return `AlreadyExists` right away.
2. **Torrent file:** validate the paths, then call librqbit `add_torrent` with the bytes.
3. **Magnet:** register a *pending magnet* (task handle plus cancellation token), emit `torrentAdded` with state `FetchingMetadata`, and return the id right away. In the background:
   - Resolve with `list_only: true`, which gives the torrent bytes without creating files.
   - Validate the paths.
   - Add with those bytes.
   - On timeout (configurable, default 10 min): `Error(core.metadata_timeout)`. `resume()` retries.
4. `pause` on a pending magnet cancels resolution and stores `desired_state=paused`. `remove` cancels it and forgets the torrent.

### Existing files (`overwrite`)

- New add with `use_existing_files=false`: librqbit `overwrite=false`. If a target file already exists, the add fails with `storage.file_exists` and the UI offers "use existing files". Files created by a failed add are deleted again; only files we created, never pre-existing ones.
- `use_existing_files=true`, or restoring from the DB: `overwrite=true`, then a full re-check. Only pieces that fail the hash check are re-downloaded.
- Unselected files are created as empty files by librqbit (`storage/filesystem/fs.rs`). This is documented. Patching it is not planned for the MVP.

### Shutdown

- Stop accepting commands, then flush ratio counters (§11) to the DB, then call `Session::stop` (it pauses every torrent), then close the DB.
- Shutdown never writes `desired_state=paused`: torrents resume on the next start as they were.
- While fastresume is off, data being written at kill time is safe, because the next start re-checks everything. The kill test belongs to E3/E6.

### Remove with delete_files

Core does the deletion itself, through Storage, instead of relying on librqbit (librqbit only warns per failed file). It deletes only paths that are in the torrent's file list and pass §8.4. If some files cannot be deleted, it returns `storage.partial_delete { files }`. It never deletes a quarantined file or a file outside `save_path`.

## 4. Torrent lifecycle

```
 add() ─► FetchingMetadata (magnet) ─► Checking{paused} ─► Downloading ─► Seeding ─► Completed
                 │                        │    ▲              │   ▲          │
                 ▼                        ▼    │              ▼   │          ▼
               Error{code} ◄──────────── Paused ◄──── pause() / resume() ────┘
 Queued (E7): waiting for a download or seed slot (core state)
 removed: an event, not a state
```

Mapping (Core's own states take precedence over the engine's):

| Ours | Source |
|---|---|
| FetchingMetadata | pending magnet (core) |
| Checking { paused: bool } | librqbit `Initializing { paused }`. librqbit runs the check even when added paused. |
| Paused | librqbit `Paused` |
| Downloading / Seeding | librqbit `Live` with `finished` false or true. `finished` means all **selected** files are complete. |
| Queued / Completed | core only (E7) |
| Error { code } | librqbit `Error` (message goes to `detail`), or a core-detected failure |

- `pause` and `resume` are idempotent in Core. librqbit itself fails on pause-in-Paused and pause-in-Error; Core treats those as no-ops.
- `Completed` survives a restart through `desired_state='completed'` (§11).
- A DeepGuard scan is **not** a lifecycle state: the torrent keeps seeding while it is scanned. `TorrentSummary` carries `scanning: bool` and `verdict: Verdict | null` (E8), plus `queuePosition` (0-based, §5) and `ratio` (E7).

## 5. Tauri commands

Commands are snake_case. Every command returns `Result<T, UiError>` (§7). Fields are camelCase JSON.

| Command | Args | Returns | Stage |
|---|---|---|---|
| `add_magnet` | `uri, opts` | `TorrentId` | E4 |
| `add_torrent_file` | `bytes (base64), opts` | `TorrentId` | E4 |
| `pause`, `resume` | `id` | `()` | E4 |
| `remove` | `id, deleteFiles` | `()` | E4 |
| `list_torrents` | none | `{ seq, torrents: TorrentSummary[] }` | E4 |
| `torrent_details` | `id` | `TorrentDetails` | E4 |
| `torrent_peers` | `id` | `PeerInfo[]` | E5 |
| `get_settings` | none | `Settings` | E5 |
| `update_settings` | `patch: SettingsPatch` | `{ settings, restartRequired: string[] }` | E5 |
| `set_file_selection` | `id, files` | `()` | E7 |
| `set_torrent_options` | `id, options` | `()` | E7 |
| `move_in_queue` | `id, position` | `()` | E7 |
| `list_network_interfaces` | none | `NetInterface[]` | E7 |
| `network_status` | none | `NetworkStatus { bindInterface?, boundAddress?, online }` | E7 |
| `security_report` | `id` | `TorrentSecurity { scanning, report: SecurityReport | null, partial }` (`null` = never scanned; `partial`, §9) | E8 |
| `rescan` | `id` | `()` | E8 |
| `list_quarantine` | none | `QuarantineEntry[]` | E8 |
| `quarantine_restore` | `quarantineId` | `()` | E8 |
| `deepguard_status` | none | `EngineInfo { antivirus?, yaraX, rules }` (`antivirus` null = none usable or turned off) | E8 |

- `move_in_queue`: `position` is 0-based in **one** order shared by downloads and seeds (slots are still counted per class, §13). Out-of-range positions go to the end.
- Full JSON shapes for the UI: `docs/architecture/ui-api-e7-e8.md`.

## 6. Events (backend → UI)

All events go on one channel, `engine://event`, as a tagged payload `{ "seq": u64, "type": "...", ... }`. `seq` increases by one for each event.

| Event | Payload | When |
|---|---|---|
| `torrentAdded` | `TorrentSummary` (E8: includes `scanning`, `verdict`, `scanPartial`) | after add (a magnet starts in FetchingMetadata) |
| `torrentRemoved` | `id` | after remove |
| `torrentState` | `id, state, error?` | on every lifecycle transition |
| `metadataReady` | `id, name, files[]` | magnet resolved |
| `statsTick` | `full: bool`, `[{ id, totalBytes, progressBytes, downBps, upBps, peers, etaSecs?, ratio }]`, `session: { downBps, upBps }` | every 1 s, only changed torrents; every 10th tick is `full: true` with all torrents |
| `resync` | none | the backend dropped events for this consumer; the UI must call `list_torrents` |
| `scanStarted` | `id` | E8: a scan was queued (it may wait for a slot) |
| `scanFinished` | `id, verdict, partial` | E8: after the report is stored and any quarantine is done (`partial`, §9) |
| `quarantined` | `id, quarantineId, file` | E8: one per moved file, before `scanFinished` |
| `notice` | `level, code, params` | for example a failed background write (params from the error, e.g. `path`), bound interface down or up (`interface`), the network blocking BitTorrent (§12.1). `level` is `info`, `warn` or `error`. `params` is a string map, possibly empty |

Rules:
- librqbit has no public event stream; its broadcasts are internal. `core` therefore runs a 1 s sampler over the engine's list and stats, diffs against the previous sample, and emits these events. Transitions caused by our own commands are emitted right away.
- The adapter reads a `tokio::sync::broadcast` receiver. On `RecvError::Lagged` it emits `resync`.
- UI startup order: subscribe to events first, then call `list_torrents`. Events with `seq` up to the snapshot's `seq` are ignored. A gap in `seq` triggers a `list_torrents` call.

## 7. Errors

```rust
enum EngineError { InvalidInput{..}, NotFound(TorrentId), AlreadyExists(TorrentId), Core(CoreError),
                   Storage(StorageError), Network(NetworkError), Security(SecurityError), Internal(String) }
```

- At the Tauri boundary this becomes `UiError { code, params, detail }`.
  - `code` is stable and is the i18n key.
  - `detail` is the raw technical message, shown only in the diagnostics view.
- librqbit returns `anyhow`. Core walks the error chain (`downcast_ref::<io::Error>()`) to find OS errors.
- Recoverable errors (peer, tracker, transient network) are retried by the engine and show up only in stats or as a `notice`. Non-recoverable ones put the torrent in `Error` and emit `torrentState`.
- Nothing is swallowed. Any error ignored on purpose gets a comment saying why.

Code catalog v1, which lives in `engine::api::codes` from E2:

| Code | Source |
|---|---|
| `input.invalid` | validation (params: field, reason) |
| `torrent.not_found`, `torrent.already_exists` | |
| `core.metadata_timeout` | magnet resolution timed out |
| `core.unsupported_v2_only` | magnet or torrent without v1 info |
| `core.engine` | any other librqbit error (`detail` keeps the text) |
| `storage.disk_full` | OS error 112 or 39 |
| `storage.permission_denied` | OS error 5 |
| `storage.file_locked` | OS error 32 or 33 |
| `storage.blocked_by_av` | write or read refused while antivirus holds or removed the file (best effort: OS error 225, or a file vanishing during a scan) |
| `storage.file_exists`, `storage.path_invalid`, `storage.partial_delete`, `storage.io` | (params: `path` for file_exists, `count` for partial_delete) |
| `storage.path_missing` | the torrent's save folder is gone (unplugged drive); resume retries (params: `path`) |
| `network.bind_failed`, `network.bind_not_supported`, `network.interface_down` | |
| `security.antivirus_unavailable`, `security.antivirus_error`, `security.scan_failed` | E8 (renamed from `security.defender_*`: the layer uses any AMSI antivirus) |
| `network.interface_up` | notice only (`NOTICE_CODES`), never an error: the bound interface is back (params: `interface`) |
| `network.p2p_blocked` | notice only, level `warn` (§12.1): no tracker, DHT node or peer answered for 150 s while a torrent was active (params: `seconds`, `bound` = `true`/`false`, `interface` when bound) |
| `network.p2p_ok` | notice only, level `info`: something answered after `network.p2p_blocked`; the UI drops the blocked banner (params: none) |
| `internal` | a bug, logged at error level with context |

## 8. Core ↔ Storage (data integrity)

Verified facts about the engine:
- Chunks are written **before** the piece hash check, at `torrent_state/live/mod.rs` (write ~1885, `check_piece` ~1936).
- A failed write is already fatal for the torrent upstream.
- Upstream logged `on_piece_completed` errors only at debug level. **E3 patch:** the storage hook now runs before the piece is marked as had, and its error is fatal for the torrent.
- The have-bit is set in memory at `mark_piece_hash_ok`, before `on_piece_completed`. The bitfield flusher can persist it before that piece's data is synced.
- Filesystem storage never calls fsync.
- Fastresume works only with a librqbit persistence store (`session.rs:661-690`). Its `BitVFactory` and `session_persistence` modules are private, so our own store cannot be plugged in without a patch.

Contract:
1. Bytes on disk count as unverified until Core reports the piece as verified.
2. **Fastresume stays off** (`fastresume=false`, `persistence=None`) until the E6 patch exists. Until then every start runs a full re-check. That is safe but slow for large torrents, and is accepted for the alpha.
3. **E6 patch (vendored, listed in VENDOR.md):**
   - (a) a public hook for the have-bitfield store, so it lives under our data directory;
   - (b) a storage `sync` before the bitfield is flushed, so a have-bit is never persisted before its piece data is fsynced.

   E6 re-enables fastresume only after kill-during-download tests pass. It must also re-check one E3 leftover: after a fatal storage error, the failed piece keeps chunks marked downloaded while being neither in flight nor had. That is harmless today, because the live state is dropped and a restart re-checks everything.
4. **E3 patch:** a failing `on_piece_completed` puts the torrent in `Error(storage.*)`. Downloading never continues silently.
5. **E3 patch:** hash failures are counted (`StatsSnapshot::hash_failed_pieces`, exposed in `TorrentDetails`), not reported through a callback. Upstream logs each failure at warn level. E9 reads the counter.
6. Session persistence uses **our SQLite** (§11) as the single source of truth. On start, Core re-adds each torrent with its stored metainfo, `overwrite=true` and its `desired_state`.

### 8.4 Path policy (Core in E4, Storage re-checks in E6)

- librqbit rejects only `..` and `/` or `\` inside a path component (`librqbit_core/src/torrent_metainfo.rs:319-333`).
- On Windows, `PathBuf::push("C:")` replaces the whole base path, so a component like that escapes `save_path` entirely. This affects writing and `remove(delete_files)` alike.
- We therefore reject, never escape, any component that:
  - contains `:` (drive prefixes, NTFS alternate data streams);
  - is a reserved device name (`CON`, `PRN`, `AUX`, `NUL`, `COM1-9`, `LPT1-9`, with or without an extension);
  - ends with `.` or a space;
  - contains a control character or one of `< > " | ? *`.
- The joined path must also stay under `save_path` after normalization, and the full path must fit within Windows path limits.
- Magnets are validated after `list_only` resolution and before any file is created (§3).
- Tests cover `C:`, `CON`, `con.txt`, `a:b`, `x.`, `x `, and long paths.

## 9. Core ↔ DeepGuard

- **Owner:** DeepGuard owns the scan policy, the verdicts and the quarantine moves (`crates/engine/src/deepguard`). Core (`core/security.rs`) triggers scans, persists reports and quarantine records through Storage, and stops/re-adds the torrent around a move. `module-contracts.md` is aligned with this.
- **Trigger (E8, implemented):** a torrent's observed state becomes a finished one (`Seeding`, or `Completed`/`Queued` with librqbit `finished`: seeding goal already met, or no seed slot free) and either it came from `Downloading` or the stored scan has no row for some selected file (never scanned, completed just before a crash, predates E8, or the selection grew, also across a restart); and on `rescan`. Only with `deepguard.enabled` and `deepguard.autoScan` (§13). `rescan` needs `enabled` and a complete torrent (librqbit `finished`, Live or Paused); while a scan runs it is a no-op. Partial data is never scanned as final.
- **Execution:** at most 2 scans at a time (a semaphore), each on a `spawn_blocking` thread; no Core lock is held while scanning, so transfers and commands never wait for a scan. Applying the result takes the command lock. Shutdown and remove abort a pending scan task; a scan already running on its blocking thread finishes and is discarded, and it keeps its slot until then (so the limit of 2 holds).
- **Never:** execute, open with an associated program, or modify a scanned file.

**Layers:**
1. **Antivirus** (`Layer::Antivirus`). The installed antivirus through **AMSI** first (any registered provider: Defender, Norton, ESET, ...), chunked over one AMSI session per file. If no AMSI provider is usable and the Defender service runs, Defender's `MpCmdRun.exe -Scan -ScanType 3 -File <path> -DisableRemediation -ReturnHR` is the fallback (found under `%ProgramData%\Microsoft\Windows Defender\Platform\<newest>\`, then `%ProgramFiles%\Windows Defender\`).
   - MpCmdRun exit code 2 means "threat found **or scan error**", so it is never treated as a detection on its own; a detection is read from the threat lines in the output.
   - Not-scanned reasons: `antivirus_unavailable` (no AMSI provider and no Defender, or `useAntivirus` off), `antivirus_error` (the AMSI call failed), `blocked_by_admin` (AMSI_RESULT_BLOCKED_BY_ADMIN: policy blocked the content, no AV verdict), and for the MpCmdRun fallback `defender_unavailable` / `defender_error`.
   - Finding ids: `antivirus.amsi`, `antivirus.defender`. `EngineInfo.antivirus` names the engine (e.g. `AMSI: Norton ...`), `null` when none was usable.
2. **YARA via `yara-x`.** Bundled, versioned rule sets (`deepguard/rules`). Only `severity = "high"` rules make a file Malicious.
3. **Heuristics:**
   - real type versus extension (magic bytes);
   - double extensions, bidi control characters;
   - executables or scripts inside media-looking torrents;
   - ZIP inspection with limits (nesting depth, total unpacked size, compression ratio, file count, time). RAR and 7z contents are not inspected (YARA layer `partial`).

**Verdicts:**
- The verdict per file and per torrent is a risk level: `NoFindings`, `Low`, `Suspicious`, `Malicious`, or `NotScanned { reason }`. The torrent verdict is the worst file verdict, and `NotScanned` ranks above `NoFindings`, so an unscanned file is never hidden behind "no known threats found".
- `NoFindings` is shown as "no known threats found", never "safe". `Suspicious`, `Low` and `NotScanned` are never shown as safe either.
- **Partial scan:** `partial = true` when any layer of any file is not `scanned` (`partial`: e.g. only the first and last 16 MiB of a file over 64 MiB, ZIP limits hit, RAR/7z not inspected; `notScanned`: e.g. no antivirus usable or `useAntivirus` off). Exposed as `TorrentSummary.scanPartial` and `TorrentSecurity.partial`; the UI then says "no known threats found (partial scan)". Rows migrated from schema v1 (`layers = '{}'`) count as partial.
- Real-time antivirus acts on its own and may block or remove files while we write or read them. We do not prevent it, and we never disable or bypass it. That outcome is reported as `NotScanned { reason: removed_by_av }`, together with the storage code `storage.blocked_by_av`.

**Persistence (E8):** only the latest scan per torrent is kept: `scans` rows are replaced atomically (one row per scanned file, §11). `security_report` rebuilds the report from them (with `scannedAt`); restored torrents get their verdict (and `partial`) back at start; a stale verdict whose rows miss a selected file triggers a scan on the first finished state (see Trigger).

**Quarantine (E8, implemented):**
- `Malicious` triggers quarantine; `Suspicious` flags and explains the file, and the user decides.
- Steps, under the command lock:
  1. Take the torrent out of librqbit (`delete` without files), so it neither serves the file nor keeps a handle to it.
  2. Deselect every Malicious file (persisted `only_files`) **before** any move, so neither a crash mid-move nor a failed move leaves a known Malicious file selected or seeded. If no file is left, `desired_state=paused` is persisted too.
  3. Per Malicious file: insert the record (original path, sha256, reason = High finding ids) **before** the move, so a crash never leaves a moved file without a record; then move the file to `%LOCALAPPDATA%\io.github.localtorrent\quarantine\<QuarantineId>` (no extension, never overwriting; across volumes: copy, fsync, verify sha256, then delete the source), off the async runtime. A failed move deletes the record and leaves the file in place, still deselected (notice with the error code). If only the sha256 update after a move fails, the file counts as quarantined (notice); restore then refuses it until the record matches.
  4. Re-add the torrent paused; a full re-check follows and `enforce` resumes it if it should run. If no file is left, the torrent is not re-added and stays `Paused`; `resume` then fails with `input.invalid` (field `files`, "all files are quarantined; restore one first").
  5. Emit `quarantined` per file, then `scanFinished`.
- librqbit recreates a deselected file as a placeholder at the original path (full length, zeros except bytes of pieces shared with selected files). Known limit: those shared-piece bytes (less than one piece) of the quarantined file can be written again.
- **Start-up repair** (before any torrent is back in librqbit), per record not restored, touching only a file whose sha256 is exactly the recorded one: stored copy complete and the original still there (crash after a cross-volume copy, before deleting the source) → the original, a verified duplicate, is deleted; stored copy missing or partial and the original intact (crash mid-copy) → the partial copy is dropped and the move is done again. A same-length placeholder is told apart by sampling 64 KiB at start, middle and end before any full hash. Anything else is left as it is. Failures become start-up notices.
- Files are moved, never deleted. Restore is an explicit user action (`quarantine_restore`): it re-applies the §8.4 path policy to the stored original path and refuses (`storage.path_invalid`) if any existing folder on the way is a symlink or junction; it takes the torrent out of librqbit, replaces the placeholder only when the path is that torrent's own deselected file and the file there has exactly that file's length (otherwise only an empty file), moves the file back after verifying its recorded sha256 (never overwriting other data), marks the record restored, reselects the file and re-adds the torrent (full re-check). Quarantine records have no foreign key: they survive removal of the torrent, and restore then only moves the file back. `remove` without `delete_files` deletes librqbit's placeholders of the torrent's quarantined (deselected) files (same exact-length rule, never through a link), so such a restore is not blocked by `storage.file_exists`.
- Not done in E8: the optional `Zone.Identifier` (Mark-of-the-Web) stream on downloaded files (the helper exists in `deepguard::mark_of_the_web`, not wired).

## 10. Core ↔ Smart Transfer (E9)

- The interface is the vendored `PieceScheduler` trait, set per torrent through `AddTorrentOptions.scheduler`. `None` means `DefaultScheduler`.
- `select()` runs under the torrent's write lock **and** a peer DashMap entry lock (`live/mod.rs:1436-1466`). It must therefore be cheap: no I/O, no async, no locks of its own. Scores are computed on the sampler and published as an atomic snapshot.
- `Nothing` must stay well below the upstream 10 s peer read/write timeout. `Steal` needs hysteresis and a ping-pong test. The exact limits are set and measured in E9.
- Note for E9: the patch builds the queued-piece list under the lock on every request, even with `DefaultScheduler` (`piece_tracker.rs:171-189`). This cost has not been measured yet. Benchmark it, or make the list lazy.
- A custom policy ships only after a measured gain.

## 11. SQLite schema (v1 in E6, v2 in E8)

- The DB file is `%LOCALAPPDATA%\io.github.localtorrent\localtorrent.db`. It holds metadata only.
- Every connection sets `PRAGMA journal_mode=WAL; synchronous=FULL; foreign_keys=ON`. FULL is chosen because the data is small and durability matters more than speed.
- Migrations use `PRAGMA user_version`.

```sql
CREATE TABLE torrents (
  id            TEXT PRIMARY KEY,           -- info-hash hex
  name          TEXT NOT NULL,
  metainfo      BLOB,                       -- .torrent bytes; NULL while a magnet is pending
  magnet        TEXT,
  save_path     TEXT NOT NULL,
  desired_state TEXT NOT NULL CHECK (desired_state IN ('running','paused','completed')),
  only_files    TEXT,                       -- JSON array, NULL = all
  queue_pos     INTEGER,
  added_at      INTEGER NOT NULL,
  completed_at  INTEGER,
  uploaded      INTEGER NOT NULL DEFAULT 0, -- lifetime bytes
  downloaded    INTEGER NOT NULL DEFAULT 0,
  seed_ratio    REAL,                       -- NULL = global setting
  seed_minutes  INTEGER,
  seeding_secs  INTEGER NOT NULL DEFAULT 0,
  owns_files    INTEGER NOT NULL DEFAULT 0  -- 1 when a librqbit add succeeded (E4 B1): only then may remove delete files
);
CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);   -- JSON values
CREATE TABLE scans (
  id INTEGER PRIMARY KEY, torrent_id TEXT NOT NULL REFERENCES torrents(id) ON DELETE CASCADE,
  file_path TEXT NOT NULL, sha256 TEXT, verdict TEXT NOT NULL,
  findings TEXT NOT NULL,                    -- JSON
  engines TEXT NOT NULL,                     -- JSON EngineInfo: antivirus engine, yara-x and rules versions
  layers TEXT NOT NULL DEFAULT '{}',       -- v2 (E8): JSON per-layer status + detected type
  scanned_at INTEGER NOT NULL
);
CREATE TABLE quarantine (
  id INTEGER PRIMARY KEY, torrent_id TEXT, original_path TEXT NOT NULL,
  sha256 TEXT NOT NULL, reason TEXT NOT NULL, created_at INTEGER NOT NULL, restored_at INTEGER
);   -- stored file = quarantine\<id>
```

- **v2 (E8):** `ALTER TABLE scans ADD COLUMN layers TEXT NOT NULL DEFAULT '{}'`. `verdict` holds the JSON `Verdict`, `findings` the JSON finding list. Only the latest scan per torrent is kept. `quarantine` has no foreign key on purpose: records outlive their torrent.

- **Ratio:** librqbit's `uploaded_bytes` covers only the current live session (it is 0 while paused). Core adds up the differences and saves them every 30 s, and on pause and shutdown.
- **Not stored in SQLite:** have-bitfields (they live in the E6 fastresume files) and per-second stats.
- librqbit's DHT persistence is redirected to `%LOCALAPPDATA%\io.github.localtorrent\dht\`.

### 11.1 Storage API (E6, `crates/engine/src/storage`, owned by storage-engineer)

The API is synchronous. One rusqlite connection sits behind a `std::sync::Mutex`; every call is a small, fast statement. Core never holds the store lock across an `.await`.

```rust
pub struct Store;                                   // Send + Sync
pub enum DesiredState { Running, Paused, Completed }
pub struct StoredTorrent {
    pub id: TorrentId, pub name: String,
    pub metainfo: Option<Vec<u8>>, pub magnet: Option<String>,
    pub save_path: PathBuf, pub desired_state: DesiredState,
    pub only_files: Option<Vec<FileIndex>>, pub owns_files: bool,
    pub added_at: i64, pub completed_at: Option<i64>,
    pub uploaded: u64, pub downloaded: u64,
}
impl Store {
    pub fn open(path: &Path) -> Result<Store, EngineError>;      // create dirs, pragmas, migrate
    pub fn load_settings(&self, defaults: &Settings) -> Result<Option<Settings>, EngineError>; // None = never saved; missing/bad fields fall back to defaults
    pub fn save_settings(&self, s: &Settings) -> Result<(), EngineError>;
    pub fn torrents(&self) -> Result<Vec<StoredTorrent>, EngineError>;
    pub fn upsert_torrent(&self, t: &StoredTorrent) -> Result<(), EngineError>;
    pub fn set_desired_state(&self, id: &TorrentId, s: DesiredState) -> Result<(), EngineError>;
    pub fn set_metainfo(&self, id: &TorrentId, name: &str, metainfo: &[u8]) -> Result<(), EngineError>;
    pub fn set_owns_files(&self, id: &TorrentId, owns: bool) -> Result<(), EngineError>;
    pub fn set_only_files(&self, id: &TorrentId, files: Option<&[FileIndex]>) -> Result<(), EngineError>;
    pub fn add_transfer(&self, id: &TorrentId, uploaded: u64, downloaded: u64) -> Result<(), EngineError>; // deltas
    pub fn mark_completed(&self, id: &TorrentId, at: i64) -> Result<(), EngineError>;
    pub fn delete_torrent(&self, id: &TorrentId) -> Result<(), EngineError>;
    // E7
    pub fn set_queue_pos(..); pub fn set_seed_options(..); pub fn add_seeding_secs(..);
    // E8
    pub fn replace_scans(&self, id: &TorrentId, rows: &[ScanRow]) -> Result<(), EngineError>;   // atomic
    pub fn scans(&self, id: &TorrentId) -> Result<Vec<ScanRow>, EngineError>;                   // empty = never scanned
    pub fn insert_quarantine(&self, torrent: &TorrentId, original: &Path, sha256: &str, reason: &str, at: i64) -> Result<QuarantineId, EngineError>;
    pub fn set_quarantine_sha256(&self, q: QuarantineId, sha256: &str) -> Result<(), EngineError>;
    pub fn delete_quarantine(&self, q: QuarantineId) -> Result<(), EngineError>;              // only after a failed move
    pub fn list_quarantine(&self) -> Result<Vec<QuarantineEntry>, EngineError>;              // not restored
    pub fn quarantine_entry(&self, q: QuarantineId) -> Result<Option<QuarantineEntry>, EngineError>;
    pub fn mark_restored(&self, q: QuarantineId, at: i64) -> Result<(), EngineError>;
}
```

- Errors map to `storage.*` codes; SQLITE_FULL maps to `storage.disk_full`.
- Settings are stored as one JSON value under the key `settings`. Unknown or missing fields fall back to defaults, so old databases keep working.
- Have-bitfields are not stored in SQLite. They are files under `<data_dir>\fastresume\<info-hash>.bitv`, written by the vendored file-backed bitfield factory (E6 patch).

## 12. Network interface binding (VPN kill switch, E7)

Verified facts:
- `bind_device_name` is not supported on Windows. `BindDevice::new_from_name` returns `BindDeviceNotSupported` (librqbit-dualstack-sockets 0.7.0, `bind_device.rs`).
- Outgoing TCP binds to the unspecified address.
- The DHT listen IP is hard-coded to unspecified (`session.rs:630`).
- HTTP trackers (reqwest) do not get an interface on Windows (`session.rs:725-728`).

**Decision (E7 spike, 2026-11-26): option A**, vendor patch 11: `SessionOptions.bind_ip: Option<IpAddr>`.
- Every socket is bound to that IP: peer TCP listener, uTP, outgoing TCP, DHT, UDP trackers, and the reqwest client (HTTP trackers, URL fetches).
- With an IPv4 bind IP the session is IPv4-only.
- Session start fails if the IP is absent, or if LSD, UPnP or a proxy is enabled together with `bind_ip`. When the kill switch is on, Core turns LSD and UPnP off.
- Windows uses the strong host model by default, so packets from the VPN IP can only leave through the VPN interface. If the VPN goes down, the address disappears and every new bind fails (fail closed).
- Option B (`IP_UNICAST_IF`) was rejected: it needs a second vendored crate and unsafe FFI, and still needs option A for reqwest.
- Known limits, to document for users:
  - DNS lookups for tracker and bootstrap hostnames go through the OS resolver, so the hostnames may leave outside the VPN. qBittorrent behaves the same.
  - If a user enables `WeakHostSend` on the physical NIC, traffic can leave through it. Core warns at startup.
- A new VPN IP needs a new `Session`: Core recreates it.
- The watchdog polls adapters through `network-interface`, already in Cargo.lock.

**Fail closed:**
- If an interface is configured and binding is not supported or fails, no torrent starts; we emit `network.bind_not_supported` or `network.bind_failed`.
- A watchdog pauses everything when the interface goes down or its address changes, and emits `network.interface_down`.
- Torrents resume automatically when the interface returns, if the user enabled that.

### 12.1 P2P-blocked detection (E10 prep)

Some VPNs drop BitTorrent traffic silently (owner report 2026-11-27: outbound TCP 6881/6969/51413 fail, 80/443 work). Magnets then sit in FetchingMetadata with 0 peers and no error.

Core checks once per sampler tick (`Engine::watch_p2p`):
- A **window** opens when at least one torrent is FetchingMetadata, Downloading or Seeding on a live session. It closes when none is (all paused, queued, completed or failed) or the session is gone (kill switch offline: `network.interface_down` covers that, and `p2pReachable` becomes `null`). A new session (interface address changed) opens a new window. So start and resume restart the timer.
- **Success** in a window, any one of: a tracker announce got a response since the window opened (HTTP 2xx or a UDP announce reply; vendor patch 21 `Session::tracker_announces_ok`), an outgoing TCP/uTP peer connect succeeded since then (`Session::stats_snapshot().connections`), a peer is live in either direction (`peers.live`, i.e. handshake done), or a DHT node is BEP 5 "good" (answered our query in the last 15 min; nodes loaded from `dht.json` start unknown, so a stale table does not count).
- **Blocked**: no success for `EngineConfig::p2p_blocked_after` (150 s) in the window. Then `network_status.p2pReachable = false` and notice `network.p2p_blocked` (warn) is sent once; pausing and resuming while still blocked does not repeat it. The first later success sets `p2pReachable = true` and sends `network.p2p_ok` (info).
- With DHT turned off only trackers and peers count.

Known limits:
- A tracker reachable on 80/443 counts as success even when peers are unreachable, so a VPN that blocks only peer ports but lets an HTTPS tracker through is not detected (by design: a tracker answer is not proof of blocking).
- A healthy network with DHT off and a trackerless torrent without peers looks blocked (false positive).
- Once a window has a success, blocking that starts later in the same window (VPN switched on mid-session) is not detected until the next pause/resume or restart.

## 13. Settings v1

| Setting | Applies |
|---|---|
| `downloadDir`, `language (system/pl/en)`, `theme (system/light/dark)` | immediately |
| `limits { downKibps?, upKibps? }` | immediately (librqbit limits can change at runtime) |
| `seeding { ratio?, minutes? }`, `queue { maxActiveDownloads, maxActiveSeeds }` (E7) | immediately |
| `deepguard { enabled, autoScan, useAntivirus }` (E8; all `true` by default; `useAntivirus` added in E8 integration) | immediately (read when a scan starts) |
| `listenPort`, `dht`, `upnp`, `network { bindInterface?, killSwitch, encryption }` (E7; `encryption`: `disabled`/`prefer`/`require`, MSE/PE, default `prefer` like qBittorrent) | **next start**: these are read only when the session is created, and restarting the session means a full re-check while fastresume is off. `update_settings` returns them in `restartRequired` and emits a `notice`. |

There is no PEX switch: librqbit has no option for it, and PEX stays on. If a user need appears, it becomes a patch.

## 14. Out of scope here

Cache and dedup (after MVP), statistics history, updater details (E11), YARA rule sourcing (E8).

**Open UI gaps (from `docs/design/ui-v2-spec.md` §11), deferred to a later stage:** (5) renaming `network.killSwitch` (today it means "resume automatically when the interface returns"), (10) previewing a `.torrent` (name, files) before adding it, (11) a trackers list per torrent, (12) a per-torrent "no limit" override for rate limits, (14) a relaunch command so `restartRequired` settings apply without manual restart.
