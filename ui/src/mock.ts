// In-memory backend for `npm run dev` in a plain browser (no Tauri). Never loaded inside the app.
// Sample data is legal content only: Linux ISOs and public-domain films. Ids are made up.
import type {
  AddOptions, EngineEvent, PeerInfo, Settings, SettingsPatch, TorrentDetails, TorrentState, TorrentSummary, UiError,
} from "./api";

const GiB = 1024 ** 3, MiB = 1024 ** 2;

const t = (id: string, name: string, totalBytes: number, p: number, state: TorrentState): TorrentSummary => ({
  id: id.padEnd(40, "0"), name, state, savePath: "D:\\Downloads", totalBytes,
  progressBytes: Math.round(totalBytes * p), downBps: 0, upBps: 0, peers: 0, etaSecs: null,
});

const torrents: TorrentSummary[] = [
  t("a1", "ubuntu-26.04-desktop-amd64.iso", 6.1 * GiB, 0.62, { kind: "downloading" }),
  t("b2", "debian-13.2.0-amd64-netinst.iso", 754 * MiB, 1, { kind: "seeding" }),
  t("c3", "Big Buck Bunny (2008) 1080p", 2.3 * GiB, 0.91, { kind: "downloading" }),
  t("d4", "Night of the Living Dead (1968)", 1.4 * GiB, 1, { kind: "seeding" }),
  t("e5", "fedora-workstation-44-x86_64.iso", 2.6 * GiB, 0.33, { kind: "paused" }),
  t("f6", "archlinux-2026.11.01-x86_64.iso", 1.2 * GiB, 0.48, { kind: "checking", paused: false }),
  t("a7", "The General (1926)", 900 * MiB, 0.12, { kind: "error", code: "storage.disk_full" }),
];

let settings: Settings = {
  downloadDir: "D:\\Downloads", language: "system", theme: "system",
  limits: { downKibps: null, upKibps: null }, listenPort: 50413, dht: true, upnp: true,
};

let seq = 0;
let tick = 0;
const listeners = new Set<(e: EngineEvent) => void>();
type Unseq<E> = E extends unknown ? Omit<E, "seq"> : never;
const emit = (e: Unseq<EngineEvent>) => {
  const ev = { ...e, seq: ++seq } as EngineEvent;
  listeners.forEach((l) => l(ev));
};

const fail = (code: string, params: Record<string, string> = {}, detail = code): UiError => ({ code, params, detail });
const find = (id: string) => {
  const x = torrents.find((x) => x.id === id);
  if (!x) throw fail("torrent.not_found", { id });
  return x;
};
const setState = (x: TorrentSummary, state: TorrentState) => {
  x.state = state;
  emit({ type: "torrentState", id: x.id, state });
};

function add(name: string, id: string, opts: AddOptions, magnet: boolean) {
  if (torrents.some((x) => x.id === id)) throw fail("torrent.already_exists", { id });
  const x = t(id, name, magnet ? 0 : 700 * MiB, 0, magnet ? { kind: "fetchingMetadata" } : opts.paused ? { kind: "paused" } : { kind: "downloading" });
  x.id = id;
  x.savePath = opts.savePath ?? settings.downloadDir;
  torrents.push(x);
  emit({ type: "torrentAdded", ...x });
  if (magnet)
    setTimeout(() => {
      if (!torrents.includes(x)) return;
      x.name = "magnet-resolved-sample.iso";
      x.totalBytes = 1.5 * GiB;
      emit({ type: "metadataReady", id, name: x.name, files: [x.name] });
      setState(x, opts.paused ? { kind: "paused" } : { kind: "downloading" });
    }, 3000);
  return id;
}

const randomId = () => Array.from({ length: 40 }, () => "0123456789abcdef"[Math.floor(Math.random() * 16)]).join("");

const handlers: Record<string, (a: any) => unknown> = {
  add_magnet: ({ uri, opts }: { uri: string; opts: AddOptions }) => {
    const m = /^magnet:\?xt=urn:btih:([0-9a-f]{40}|[a-z2-7]{32})/i.exec(uri.trim()) ?? /^([0-9a-f]{40})$/i.exec(uri.trim());
    if (!m) throw fail("input.invalid", { field: "uri", reason: "not a v1 magnet link" });
    const name = /[?&]dn=([^&]+)/.exec(uri)?.[1];
    return add(name ? decodeURIComponent(name.replace(/\+/g, " ")) : m[1], m[1].length === 40 ? m[1].toLowerCase() : randomId(), opts, true);
  },
  add_torrent_file: ({ opts }: { opts: AddOptions }) => add("added-from-file.iso", randomId(), opts, false),
  pause: ({ id }) => {
    const x = find(id);
    if (x.state.kind !== "paused") setState(x, { kind: "paused" });
  },
  resume: ({ id }) => {
    const x = find(id);
    if (x.state.kind === "paused" || x.state.kind === "error")
      setState(x, x.progressBytes >= x.totalBytes && x.totalBytes > 0 ? { kind: "seeding" } : { kind: "downloading" });
  },
  remove: ({ id }) => {
    torrents.splice(torrents.indexOf(find(id)), 1);
    emit({ type: "torrentRemoved", id });
  },
  list_torrents: () => ({ seq, torrents: structuredClone(torrents) }),
  torrent_details: ({ id }): TorrentDetails => {
    const x = find(id);
    return {
      ...x,
      files: x.state.kind === "fetchingMetadata" ? null : [
        { index: 0, path: x.name, lengthBytes: x.totalBytes * 0.97, progressBytes: x.progressBytes * 0.97, selected: true },
        { index: 1, path: "SHA256SUMS", lengthBytes: 412, progressBytes: x.progressBytes > 0 ? 412 : 0, selected: true },
        { index: 2, path: "extras/README.txt", lengthBytes: x.totalBytes * 0.03, progressBytes: 0, selected: false },
      ],
      hashFailedPieces: x.id.startsWith("c3") ? 2 : 0,
      uploadedBytes: Math.round(x.progressBytes * 0.4),
      errorDetail: x.state.kind === "error" ? "mock: There is not enough space on the disk. (os error 112)" : null,
    };
  },
  torrent_peers: ({ id }): PeerInfo[] => {
    const x = find(id);
    return Array.from({ length: Math.min(x.peers, 8) }, (_, i) => ({
      addr: `203.0.113.${10 + i}:${51000 + i * 7}`,
      client: ["qBittorrent 5.1", "Transmission 4.0", "rqbit 9.1", null][i % 4],
      connection: i % 3 ? "tcp" : "utp",
      downloadedBytes: Math.round(x.progressBytes / (i + 4)),
      uploadedBytes: Math.round(x.progressBytes / (i + 9)),
    }));
  },
  get_settings: () => settings,
  update_settings: ({ patch }: { patch: SettingsPatch }) => {
    const restartRequired = (["listenPort", "dht", "upnp"] as const).filter((k) => k in patch && patch[k] !== settings[k]);
    settings = { ...settings, ...patch };
    return { settings, restartRequired };
  },
};

setInterval(() => {
  tick++;
  const full = tick % 10 === 0;
  for (const x of torrents) {
    const active = x.state.kind === "downloading" || x.state.kind === "seeding";
    const wobble = 0.7 + Math.random() * 0.6;
    x.downBps = x.state.kind === "downloading" ? Math.round((x.id.startsWith("a1") ? 12.8 : 5.6) * MiB * wobble) : 0;
    x.upBps = active ? Math.round(400 * 1024 * wobble) : 0;
    x.peers = active ? 10 + (x.name.length % 30) : 0;
    if (x.state.kind === "downloading") {
      x.progressBytes = Math.min(x.totalBytes, x.progressBytes + x.downBps);
      x.etaSecs = x.downBps ? Math.round((x.totalBytes - x.progressBytes) / x.downBps) : null;
      if (x.progressBytes >= x.totalBytes) setState(x, { kind: "seeding" });
    } else x.etaSecs = null;
    if (x.state.kind === "checking" && tick % 8 === 0) setState(x, { kind: "downloading" });
  }
  emit({
    type: "statsTick",
    full,
    torrents: torrents.map(({ id, totalBytes, progressBytes, downBps, upBps, peers, etaSecs }) => ({ id, totalBytes, progressBytes, downBps, upBps, peers, etaSecs })),
    session: {
      downBps: torrents.reduce((a, x) => a + x.downBps, 0),
      upBps: torrents.reduce((a, x) => a + x.upBps, 0),
    },
  });
}, 1000);

const delay = <T,>(v: () => T) => new Promise<T>((res, rej) => setTimeout(() => { try { res(v()); } catch (e) { rej(e); } }, 120));

export const mockBackend = {
  invoke: <T,>(cmd: string, args: Record<string, unknown> = {}) => {
    const h = handlers[cmd];
    return h ? delay(() => structuredClone(h(args)) as T) : Promise.reject(fail("internal", {}, `mock: unknown command ${cmd}`));
  },
  listen: async (cb: (e: EngineEvent) => void) => {
    listeners.add(cb);
    return () => void listeners.delete(cb);
  },
};
