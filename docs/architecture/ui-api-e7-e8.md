# UI API: E7 and E8 additions

For the UI agent. These are the exact wire shapes the backend sends (`src-tauri/src/main.rs`, types in `crates/engine/src/api`). `contracts.md` §5–§7, §9 and §13 hold the reasoning behind them.

Conventions (unchanged): `invoke(command, args)`. Command names are snake_case, argument names camelCase. Every command rejects with `UiError { code, params, detail }`. `?` marks a field that can be `null`. A `TorrentId` is 40 lowercase hex chars. Times are Unix seconds.

## Commands

| Command | Args | Resolves to |
|---|---|---|
| `set_file_selection` | `{ id, files: number[] }` | `null` |
| `set_torrent_options` | `{ id, options: { seedRatio?: number, seedMinutes?: number } }` | `null` |
| `move_in_queue` | `{ id, position: number }` | `null` |
| `list_network_interfaces` | none | `NetInterface[]` |
| `network_status` | none | `NetworkStatus` (never rejects) |
| `security_report` | `{ id }` | `TorrentSecurity` |
| `rescan` | `{ id }` | `null` |
| `list_quarantine` | none | `QuarantineEntry[]` |
| `quarantine_restore` | `{ quarantineId: number }` | `null` |
| `deepguard_status` | none | `EngineInfo` |

Details:
- `set_file_selection`: `files` holds file indices from `torrent_details().files[].index`. An empty list is rejected (`input.invalid`, field `files`), so offer pause instead. It is also rejected while the metadata is unknown or during a check.
- `set_torrent_options`: both fields `null` mean "use the global seeding setting". A negative or non-finite `seedRatio` is rejected. Unknown fields are rejected.
- `move_in_queue`: `position` is **0-based** in **one** order shared by downloads and seeds. Download and seed slots are still counted separately (`settings.queue`). A position past the end moves the torrent to the end. The current position is `TorrentSummary.queuePosition`.
- `rescan`: runs only on a completely downloaded torrent; otherwise it rejects with `input.invalid` (field `id`). It rejects with `input.invalid` (field `deepguard`) when DeepGuard is turned off. It resolves once the scan is queued, and results arrive as events. Calling it while a scan runs does nothing.
- `quarantine_restore`: rejects with `input.invalid` (field `quarantineId`) if the id is unknown or already restored, with `storage.file_exists` if another file now sits at the original path, and with `storage.io` if the stored file no longer matches its sha256. On success the file is back and selected again in its torrent, which is re-checked.
- `deepguard_status`: probes which antivirus DeepGuard would use right now. It takes up to a moment (AMSI init), so do not call it in a loop.

## Types

```ts
type NetInterface = { id: string; name: string; addresses: string[]; up: boolean };

type NetworkStatus = {
  bindInterface?: string;   // settings.network.bindInterface as read at start
  boundAddress?: string;    // address in use; null when unbound or offline
  online: boolean;          // false = bound interface is down, nothing transfers (fail closed)
  p2pReachable: boolean | null; // false = no tracker, DHT node or peer answered (network.p2p_blocked);
                                // true = something answered; null = not known yet, or offline
};
// UI wording: when bindInterface is set, show "pinned to <bindInterface>". There is no VPN flag.

type Verdict =
  | { kind: "noFindings" }   // show as "no known threats found", NEVER "safe"
  | { kind: "low" }
  | { kind: "suspicious" }
  | { kind: "malicious" }
  | { kind: "notScanned"; reason: NotScannedReason };

type NotScannedReason =
  | "antivirus_unavailable" | "antivirus_error" | "blocked_by_admin"
  | "defender_unavailable" | "defender_error"     // MpCmdRun fallback
  | "removed_by_av" | "scan_failed";

type LayerStatus =
  | { status: "scanned" }
  | { status: "partial"; note: string }
  | { status: "notScanned"; reason: NotScannedReason; detail: string };

type Finding = {
  layer: "antivirus" | "yara" | "heuristics";
  severity: "low" | "suspicious" | "high";
  id: string;            // e.g. "yara.EICAR_Test_File", "heuristic.double_extension", "antivirus.amsi"
  description: string;   // plain English from the engine
  location?: string;     // path inside an archive, e.g. "extras.zip/setup.exe"
};

type FileKind = "pe" | "elf" | "zip" | "rar" | "sevenZip" | "pdf" | "matroska" | "mp4" | "avi"
  | "wav" | "webp" | "mp3" | "flac" | "ogg" | "jpeg" | "png" | "gif" | "iso9660" | "lnk" | "ole";

type FileReport = {
  path: string;          // absolute
  verdict: Verdict;
  findings: Finding[];
  antivirus: LayerStatus;
  yara: LayerStatus;
  heuristics: LayerStatus;
  detectedType?: FileKind;
  sha256?: string;       // only for suspicious/malicious files
};

type EngineInfo = { antivirus?: string; yaraX: string; rules: string };
// antivirus e.g. "AMSI: Norton ..." or "Windows Defender MpCmdRun 4.18..."; null = none usable or turned off

type SecurityReport = {
  torrentName: string;
  verdict: Verdict;      // worst file verdict; notScanned ranks above noFindings
  files: FileReport[];
  engines: EngineInfo;
  scannedAt?: number;    // set on stored reports
};

type TorrentSecurity = {
  scanning: boolean;          // a scan is queued or running
  report?: SecurityReport;    // latest stored report; null = never scanned
  partial: boolean;           // the report did not cover everything: some layer of some file is
                              // "partial" or "notScanned" (no antivirus, file > 64 MiB read in part,
                              // ZIP limits, RAR/7z not inspected); false when never scanned
};
// Example: { "scanning": false, "partial": true, "report": { "torrentName": "x", "verdict": { "kind": "noFindings" }, ... } }

type QuarantineEntry = {
  id: number;                 // quarantineId
  torrentId?: string;         // the torrent may already be removed; the entry stays
  originalPath: string;
  sha256: string;
  reason: string;             // comma-separated finding ids, e.g. "yara.EICAR_Test_File"
  createdAt: number;
};
```

### Changed: `TorrentSummary` (list_torrents, torrentAdded, details)

New fields:

```ts
scanning: boolean;        // DeepGuard scan queued or running
verdict?: Verdict;        // last scan; null = never scanned
scanPartial: boolean;     // last scan did not cover everything (same rule as TorrentSecurity.partial); false when never scanned
queuePosition: number;    // 0-based, see move_in_queue
ratio: number;            // lifetime uploaded / downloaded
```

Security badge mapping (the backend has no separate badge field):

| Badge | Condition |
|---|---|
| scanning (covers "pending": queued for a slot) | `scanning` |
| none (not scanned yet, e.g. still downloading) | `!scanning && verdict == null` |
| clean, shown as "no known threats found" | `verdict.kind == "noFindings" && !scanPartial` |
| clean but partial, shown as "no known threats found (partial scan)" | `verdict.kind == "noFindings" && scanPartial` |
| low / suspicious / malicious | `verdict.kind` |
| not scanned (with reason) | `verdict.kind == "notScanned"` |

While a rescan runs, `scanning` is true and `verdict` is still the previous result.

### Changed: `Settings` / `SettingsPatch`

```ts
deepguard: { enabled: boolean; autoScan: boolean; useAntivirus: boolean }   // defaults: all true
```

All three fields are required inside a patch (`{ deepguard: {...} }` replaces the group). They apply immediately and are never in `restartRequired`. `seeding`, `queue` and `network` round-trip as before; `network` is in `restartRequired` when changed.

## Events (`engine://event`)

New:

```ts
{ seq, type: "scanStarted",  id }
{ seq, type: "quarantined",  id, quarantineId: number, file: string }   // one per moved file
{ seq, type: "scanFinished", id, verdict: Verdict, partial: boolean }  // after the report is stored and quarantine is done; partial = new scanPartial
```

Order for one scan: `scanStarted` → zero or more `quarantined` → `scanFinished`. After `scanFinished`, refresh `security_report(id)` and, if there were `quarantined` events, `list_quarantine()`. A quarantine re-adds the torrent, so `torrentState` events (Checking, then Seeding or Paused) follow too.

Changed:

```ts
{ seq, type: "notice", level: "info" | "warn" | "error", code: string, params: Record<string, string> }
// params examples: { interface: "NordLynx" } for network.interface_down / network.interface_up / network.bind_failed,
// { path } for storage.file_exists / storage.path_missing, {} when nothing applies,
// { seconds: "150", bound: "true" | "false", interface? } for network.p2p_blocked (warn), {} for network.p2p_ok (info).

{ seq, type: "statsTick", full, torrents: [{ id, totalBytes, progressBytes, downBps, upBps, peers, etaSecs?, ratio }], session: { downBps, upBps } }
// `ratio` is new.
```

## Codes

Renamed (keys in `ui/src/locales/{en,pl}.json` already updated by core):

- `security.defender_unavailable` → `security.antivirus_unavailable`
- `security.defender_error` → `security.antivirus_error`

New codes (notice only, `NOTICE_CODES`, contracts §12.1): `network.p2p_blocked` (warn banner + status-bar item "No P2P connections – check your VPN" / "Brak połączeń P2P – sprawdź VPN" linking to Settings → Network; re-read `network_status` on it) and `network.p2p_ok` (info, replaces the blocked banner, hides after 8 s). Texts in `errors/<code>`. Codes the UI may now see more often: `security.scan_failed` (notice, when a scan crashes), `storage.*` in notices when a quarantine move fails, and `input.invalid` with fields `files`, `seedRatio`, `deepguard`, `id`, `quarantineId`. `resume` of a torrent whose files are all quarantined fails with `input.invalid` (field `files`, "all files are quarantined; restore one first"). `quarantine_restore` can fail with `storage.path_invalid` (original path fails the path policy or goes through a symlink/junction) and `storage.file_exists` (something else is at the original path).

## Not available yet (open)

- `network.killSwitch` keeps its name (it means "resume automatically when the interface returns").
- Preview of a `.torrent` before adding it, a trackers list, a per-torrent "no limit" override, and a relaunch command are not implemented.
