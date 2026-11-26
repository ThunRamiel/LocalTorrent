// Typed wrappers over Tauri commands (contracts.md §5) and the event channel (§6).
// Types mirror crates/engine/src/api (camelCase JSON). Outside Tauri (plain browser dev)
// the calls go to an in-memory mock, loaded lazily so it stays a separate chunk.

export type Language = "system" | "pl" | "en";
export type Theme = "system" | "light" | "dark";

export interface Settings {
  downloadDir: string;
  language: Language;
  theme: Theme;
  limits: { downKibps: number | null; upKibps: number | null };
  listenPort: number;
  dht: boolean;
  upnp: boolean;
}

// mirrors contracts.md; reconcile with Rust in integration
// downloadDir is not changeable at runtime (the backend rejects unknown fields).
export type SettingsPatch = Partial<Omit<Settings, "downloadDir">>;
// mirrors contracts.md; reconcile with Rust in integration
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
  | { type: "resync" }
  | { type: "notice"; level: string; code: string }
);

export interface Snapshot {
  seq: number;
  torrents: TorrentSummary[];
}

// mirrors contracts.md; reconcile with Rust in integration
export interface AddOptions {
  savePath: string | null;
  paused: boolean;
  files: number[] | null;
  useExistingFiles: boolean;
}

// The next three mirror crates/engine/src/api/torrent.rs as drafted (uncommitted) during E5;
// mirrors contracts.md; reconcile with Rust in integration
export interface FileEntry {
  index: number;
  /** Relative path inside the torrent, `/`-separated. */
  path: string;
  lengthBytes: number;
  progressBytes: number;
  selected: boolean;
}

// mirrors contracts.md; reconcile with Rust in integration
export interface TorrentDetails extends TorrentSummary {
  /** null while a magnet's metadata is pending. */
  files: FileEntry[] | null;
  /** Current live session only (librqbit resets it on pause). */
  uploadedBytes: number;
  hashFailedPieces: number;
  /** Raw engine message for an Error state; diagnostics only. */
  errorDetail: string | null;
}

// mirrors contracts.md; reconcile with Rust in integration
export interface PeerInfo {
  addr: string;
  client: string | null;
  /** "tcp", "utp" or "socks". */
  connection: string | null;
  downloadedBytes: number;
  uploadedBytes: number;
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

/** Commands reject with UiError; anything else (a JS bug, IPC failure) is wrapped as `internal`. */
export function asUiError(e: unknown): UiError {
  if (e && typeof e === "object" && "code" in e) return e as UiError;
  return { code: "internal", params: {}, detail: String(e) };
}
