// Typed wrappers over Tauri commands (contracts.md §5, docs/architecture/ui-api-e7-e8.md) and the
// event channel (§6). Types mirror crates/engine/src/api (camelCase JSON; Rust `Option` = `| null`).
// Outside Tauri (plain browser dev) the calls go to an in-memory mock, loaded lazily so it stays a separate chunk.

export type Language = "system" | "pl" | "en";
export type Theme = "system" | "light" | "dark";

export interface Settings {
  downloadDir: string;
  language: Language;
  theme: Theme;
  limits: { downKibps: number | null; upKibps: number | null };
  /** Applies on next start. */
  listenPort: number;
  dht: boolean;
  upnp: boolean;
  /** Global seeding goals; null = no goal. */
  seeding: { ratio: number | null; minutes: number | null };
  /** 0 = unlimited. */
  queue: { maxActiveDownloads: number; maxActiveSeeds: number };
  /** Applies on next start. `killSwitch` means "resume automatically when the interface returns". */
  network: { bindInterface: string | null; killSwitch: boolean; encryption: "disabled" | "prefer" | "require" };
  deepguard: { enabled: boolean; autoScan: boolean; useAntivirus: boolean };
}

/** Groups (limits, seeding, queue, network, deepguard) are replaced whole. downloadDir must be absolute. */
export type SettingsPatch = Partial<Settings>;
export interface SettingsUpdate {
  settings: Settings;
  restartRequired: string[];
}

/** Error shape every command rejects with. `detail` is for diagnostics only. */
export interface UiError {
  code: string;
  params: Record<string, string>;
  detail: string;
}

export type TorrentState =
  | { kind: "fetchingMetadata" }
  | { kind: "checking"; paused: boolean }
  | { kind: "paused" }
  | { kind: "downloading" }
  | { kind: "seeding" }
  | { kind: "queued" }
  | { kind: "completed" }
  | { kind: "error"; code: string };

export type NotScannedReason =
  | "antivirus_unavailable" | "antivirus_error" | "blocked_by_admin"
  | "defender_unavailable" | "defender_error" | "removed_by_av" | "scan_failed";

/**
 * noFindings means "no known threats found", never "safe". `partial` (incomplete scan) is being added by
 * the backend; its final place is not fixed yet, so it is read defensively wherever it may appear (absent = false).
 */
export type Verdict =
  | { kind: "noFindings"; partial?: boolean }
  | { kind: "low" }
  | { kind: "suspicious" }
  | { kind: "malicious" }
  | { kind: "notScanned"; reason: NotScannedReason };

export interface TorrentSummary {
  id: string;
  name: string;
  state: TorrentState;
  savePath: string;
  totalBytes: number;
  progressBytes: number;
  downBps: number;
  upBps: number;
  peers: number;
  etaSecs: number | null;
  /** A DeepGuard scan is queued or running (verdict keeps the previous result meanwhile). */
  scanning: boolean;
  /** Last scan; null = never scanned. */
  verdict: Verdict | null;
  /** 0-based, one order shared by downloads and seeds. */
  queuePosition: number;
  /** Lifetime uploaded / downloaded. */
  ratio: number;
  /** The last scan did not cover everything (being added by the backend; absent = false). */
  scanPartial?: boolean;
}

export interface StatsEntry {
  id: string;
  /** 0 until a magnet's metadata arrives. */
  totalBytes: number;
  progressBytes: number;
  downBps: number;
  upBps: number;
  peers: number;
  etaSecs: number | null;
  ratio: number;
}

export interface SessionRates {
  downBps: number;
  upBps: number;
}

export type EngineEvent = { seq: number } & (
  | ({ type: "torrentAdded" } & TorrentSummary)
  | { type: "torrentRemoved"; id: string }
  | { type: "torrentState"; id: string; state: TorrentState }
  | { type: "metadataReady"; id: string; name: string; files: string[] }
  | { type: "statsTick"; full: boolean; torrents: StatsEntry[]; session: SessionRates }
  | { type: "scanStarted"; id: string }
  | { type: "scanFinished"; id: string; verdict: Verdict; scanPartial?: boolean; partial?: boolean }
  | { type: "quarantined"; id: string; quarantineId: number; file: string }
  | { type: "resync" }
  | { type: "notice"; level: string; code: string; params: Record<string, string> }
);

export interface Snapshot {
  seq: number;
  torrents: TorrentSummary[];
}

export interface AddOptions {
  savePath: string | null;
  paused: boolean;
  files: number[] | null;
  useExistingFiles: boolean;
}

export interface FileEntry {
  index: number;
  /** Relative path inside the torrent, `/`-separated. */
  path: string;
  lengthBytes: number;
  progressBytes: number;
  selected: boolean;
}

export interface TorrentOptions {
  /** null = use the global setting. */
  seedRatio: number | null;
  seedMinutes: number | null;
}

export interface TorrentDetails extends TorrentSummary {
  /** null while a magnet's metadata is pending. */
  files: FileEntry[] | null;
  /** Current live session only (librqbit resets it on pause). */
  uploadedBytes: number;
  hashFailedPieces: number;
  /** Raw engine message for an Error state; diagnostics only. */
  errorDetail: string | null;
  options: TorrentOptions;
  uploadedTotal: number;
  downloadedTotal: number;
  seedingSecs: number;
}

export interface PeerInfo {
  addr: string;
  client: string | null;
  /** "tcp", "utp" or "socks". */
  connection: string | null;
  downloadedBytes: number;
  uploadedBytes: number;
}

export type LayerStatus =
  | { status: "scanned" }
  | { status: "partial"; note: string }
  | { status: "notScanned"; reason: NotScannedReason; detail: string };

export interface Finding {
  layer: "antivirus" | "yara" | "heuristics";
  severity: "low" | "suspicious" | "high";
  id: string;
  /** Plain English from the engine. */
  description: string;
  /** Path inside an archive, null for the file itself. */
  location: string | null;
}

export interface FileReport {
  /** Absolute. */
  path: string;
  verdict: Verdict;
  findings: Finding[];
  antivirus: LayerStatus;
  yara: LayerStatus;
  heuristics: LayerStatus;
  detectedType: string | null;
  /** Only for suspicious/malicious files. */
  sha256: string | null;
  partial?: boolean;
}

export interface EngineInfo {
  /** null = no usable antivirus (or turned off). */
  antivirus: string | null;
  yaraX: string;
  rules: string;
}

export interface SecurityReport {
  torrentName: string;
  verdict: Verdict;
  files: FileReport[];
  engines: EngineInfo;
  scannedAt: number | null;
  partial?: boolean;
}

export interface TorrentSecurity {
  scanning: boolean;
  /** null = never scanned. */
  report: SecurityReport | null;
  /** The stored report did not cover everything (being added by the backend; absent = false). */
  partial?: boolean;
}

export interface QuarantineEntry {
  id: number;
  torrentId: string | null;
  originalPath: string;
  sha256: string;
  /** Comma-separated finding ids. */
  reason: string;
  createdAt: number;
}

export interface NetInterface {
  id: string;
  name: string;
  addresses: string[];
  up: boolean;
}

export interface NetworkStatus {
  bindInterface: string | null;
  boundAddress: string | null;
  /** false = the bound interface is down and nothing transfers (fail closed). */
  online: boolean;
  /** BitTorrent traffic works: false = no tracker, DHT node or peer answered (network.p2p_blocked); null = not known yet or offline. */
  p2pReachable: boolean | null;
}

export const EVENT_CHANNEL = "engine://event";

type Invoke = <T>(cmd: string, args?: Record<string, unknown>) => Promise<T>;
type Listen = (cb: (ev: EngineEvent) => void) => Promise<() => void>;

const inTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

// Loaded on first use, so importing this module (e.g. in tests) starts nothing.
let loaded: Promise<{ invoke: Invoke; listen: Listen }> | undefined;
const backend = () =>
  (loaded ??= inTauri
    ? Promise.all([import("@tauri-apps/api/core"), import("@tauri-apps/api/event")]).then(([core, event]) => ({
        invoke: core.invoke as Invoke,
        listen: (cb: (ev: EngineEvent) => void) => event.listen<EngineEvent>(EVENT_CHANNEL, (e) => cb(e.payload)),
      }))
    : import("./mock").then((m) => m.mockBackend));

const call = <T>(cmd: string, args?: Record<string, unknown>) => backend().then((b) => b.invoke<T>(cmd, args));

/** Subscribe to `engine://event`. Resolves once the listener is registered. */
export const onEngineEvent: Listen = (cb) => backend().then((b) => b.listen(cb));

// Tauri maps camelCase arg names to the snake_case Rust parameters.
export const addMagnet = (uri: string, opts: AddOptions) => call<string>("add_magnet", { uri, opts });
export const addTorrentFile = (bytes: string, opts: AddOptions) => call<string>("add_torrent_file", { bytes, opts });
export const pause = (id: string) => call<void>("pause", { id });
export const resume = (id: string) => call<void>("resume", { id });
export const remove = (id: string, deleteFiles: boolean) => call<void>("remove", { id, deleteFiles });
export const listTorrents = () => call<Snapshot>("list_torrents");
export const torrentDetails = (id: string) => call<TorrentDetails>("torrent_details", { id });
export const torrentPeers = (id: string) => call<PeerInfo[]>("torrent_peers", { id });
export const getSettings = () => call<Settings>("get_settings");
export const updateSettings = (patch: SettingsPatch) => call<SettingsUpdate>("update_settings", { patch });
/** Rejects an empty list (input.invalid, field files). */
export const setFileSelection = (id: string, files: number[]) => call<void>("set_file_selection", { id, files });
export const setTorrentOptions = (id: string, options: TorrentOptions) =>
  call<void>("set_torrent_options", { id, options });
/** 0-based; past the end = last. No event follows: reload the snapshot to see the new positions. */
export const moveInQueue = (id: string, position: number) => call<void>("move_in_queue", { id, position });
export const listNetworkInterfaces = () => call<NetInterface[]>("list_network_interfaces");
export const networkStatus = () => call<NetworkStatus>("network_status");
export const securityReport = (id: string) => call<TorrentSecurity>("security_report", { id });
export const rescan = (id: string) => call<void>("rescan", { id });
export const listQuarantine = () => call<QuarantineEntry[]>("list_quarantine");
export const quarantineRestore = (quarantineId: number) => call<void>("quarantine_restore", { quarantineId });
/** Probes AMSI; takes a moment, do not call in a loop. */
export const deepguardStatus = () => call<EngineInfo>("deepguard_status");

/** Commands reject with UiError; anything else (a JS bug, IPC failure) is wrapped as `internal`. */
export function asUiError(e: unknown): UiError {
  if (e && typeof e === "object" && "code" in e) return e as UiError;
  return { code: "internal", params: {}, detail: String(e) };
}
