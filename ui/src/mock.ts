// In-memory backend for `npm run dev` in a plain browser (no Tauri) and for tests. Never loaded inside the app.
// Wire shapes follow docs/architecture/ui-api-e7-e8.md. Sample data is legal content only (Linux ISOs,
// public-domain films, the EICAR test file); ids are made up.
import type {
  AddOptions, EngineEvent, EngineInfo, FileEntry, FileReport, LayerStatus, NetInterface, PeerInfo, QuarantineEntry,
  SecurityReport, Settings, SettingsPatch, TorrentDetails, TorrentOptions, TorrentState, TorrentSummary, UiError, Verdict,
} from "./api";

const GiB = 1024 ** 3, MiB = 1024 ** 2, KiB = 1024;
const DL = "C:\\Users\\Jan\\Downloads\\LocalTorrent";

interface MockTorrent extends TorrentSummary {
  files: [path: string, bytes: number, selected: boolean][] | null;
  options: TorrentOptions;
  seedingSecs: number;
  report: SecurityReport | null;
}

let pos = 0;
const t = (
  id: string, name: string, totalBytes: number, p: number, state: TorrentState,
  extra: Partial<MockTorrent> = {},
): MockTorrent => ({
  id: id.padEnd(40, "0"), name, state, savePath: DL, totalBytes: Math.round(totalBytes), progressBytes: Math.round(Math.round(totalBytes) * p),
  downBps: 0, upBps: 0, peers: 0, etaSecs: null, scanning: false, verdict: null, queuePosition: pos++,
  ratio: 0, files: [[name, totalBytes, true]], options: { seedRatio: null, seedMinutes: null }, seedingSecs: 0, report: null,
  ...extra,
});

const ENGINES: EngineInfo = { antivirus: "AMSI: Windows Defender", yaraX: "1.9.0", rules: "LocalTorrent rules 2026.11.2" };
const OK: LayerStatus = { status: "scanned" };
const file = (path: string, verdict: Verdict, extra: Partial<FileReport> = {}): FileReport => ({
  path, verdict, findings: [], antivirus: OK, yara: OK, heuristics: OK, detectedType: null, sha256: null, ...extra,
});
const report = (x: MockTorrent, verdict: Verdict, files: FileReport[]): SecurityReport => ({
  torrentName: x.name, verdict, files, engines: ENGINES, scannedAt: Math.floor(Date.now() / 1000) - 3600,
});
const abs = (x: MockTorrent, rel: string) => `${x.savePath}\\${x.name}\\${rel.replace(/\//g, "\\")}`;
const EICAR_SHA = "275a021bbfb6489e54d471899f7db9d1663fc695ec2fe2a2c4538aabf651fd0f";

const torrents: MockTorrent[] = [
  t("3b24", "ubuntu-26.04-desktop-amd64.iso", 6.1 * GiB, 0.62, { kind: "downloading" }, { ratio: 0.08 }),
  t("9c41", "magnet-pending-sample", 0, 0, { kind: "fetchingMetadata" }, { files: null }),
  t("c7a1", "fedora-workstation-44-x86_64.iso", 2.6 * GiB, 0, { kind: "queued" }, {
    files: [["Fedora-Workstation-Live-x86_64-44.iso", 2.6 * GiB, true], ["Fedora-Workstation-44-x86_64-CHECKSUM", 1.1 * KiB, true]],
  }),
  t("a88f", "Sintel (2010) 4K — Blender Open Movie", 5.2 * GiB, 0.33, { kind: "paused" }, {
    savePath: "D:\\Filmy", ratio: 0.02,
    files: [["Sintel.2010.4K.mkv", 4.9 * GiB, true], ["Sintel.2010.1080p.mkv", 0.29 * GiB, false], ["subtitles/sintel_pl.srt", 18 * KiB, true], ["subtitles/sintel_en.srt", 17 * KiB, true], ["poster.jpg", 2.1 * MiB, true]],
  }),
  t("5e3f", "archlinux-2026.11.01-x86_64.iso", 1.2 * GiB, 0.48, { kind: "checking", paused: false }),
  t("e1b2", "Night of the Living Dead (1968)", 1.4 * GiB, 0.71, { kind: "error", code: "storage.path_missing" }, { savePath: "E:\\Filmy", ratio: 0.11 }),
  t("d016", "debian-13.2.0-amd64-netinst.iso", 754 * MiB, 1, { kind: "seeding" }, { ratio: 1.42, seedingSecs: 5 * 3600 + 2400, verdict: { kind: "noFindings" } }),
  t("dd82", "Big Buck Bunny (2008) 1080p", 2.3 * GiB, 1, { kind: "completed" }, {
    savePath: "D:\\Filmy", ratio: 2, seedingSecs: 19 * 3600, verdict: { kind: "noFindings" }, options: { seedRatio: 2, seedMinutes: null },
    files: [["Big.Buck.Bunny.2008.1080p.mp4", 2.27 * GiB, true], ["Big.Buck.Bunny.poster.png", 1.4 * MiB, true], ["LICENSE.txt", 2 * KiB, true]],
  }),
  t("0f9e", "LibreOffice_26.2.1_Win_x86-64", 362 * MiB, 1, { kind: "seeding" }, {
    ratio: 0.64, seedingSecs: 7500, verdict: { kind: "notScanned", reason: "antivirus_error" },
    files: [["LibreOffice_26.2.1_Win_x86-64.msi", 361 * MiB, true], ["LibreOffice_26.2.1_Win_x86-64.msi.sha256", 100, true]],
  }),
  t("4a5b", "The General (1926) 720p", 1.1 * GiB, 1, { kind: "completed" }, {
    savePath: "D:\\Filmy", ratio: 0.37, seedingSecs: 2400, verdict: { kind: "suspicious" },
    files: [["The.General.1926.720p.mp4", 1.08 * GiB, true], ["The.General.1926.720p.mp4.exe", 1.9 * MiB, true], ["readme.txt", 1 * KiB, true]],
  }),
  t("7b8c", "OpenDocument-Templates-Pack-2026", 84 * MiB, 1, { kind: "seeding" }, {
    ratio: 0.21, seedingSecs: 1500, verdict: { kind: "malicious" },
    files: [["templates/letters.zip", 31 * MiB, true], ["templates/invoices.zip", 52 * MiB, true], ["Templates-Installer.exe", 0.7 * MiB, false]],
  }),
  t("b3c4", "Tears of Steel (2012) 4K", 6.3 * GiB, 1, { kind: "seeding" }, {
    ratio: 0.9, seedingSecs: 3000, verdict: { kind: "noFindings" }, scanPartial: true,
  }),
];

// Reports for the scanned torrents.
for (const x of torrents) {
  const v = x.verdict;
  if (!v) continue;
  const fs = x.files!;
  if (v.kind === "noFindings")
    x.report = report(x, v, fs.map(([p]) =>
      file(abs(x, p), { kind: "noFindings" }, {
        detectedType: p.endsWith(".iso") ? "iso9660" : p.endsWith(".mp4") ? "mp4" : p.endsWith(".png") ? "png" : null,
        ...(x.scanPartial ? { yara: { status: "partial", note: "6.3 GiB file: only the first and last 64 MiB were read" } as LayerStatus } : {}),
      })));
  if (v.kind === "notScanned")
    x.report = report(x, v, [
      file(abs(x, fs[0][0]), v, { detectedType: "ole", antivirus: { status: "notScanned", reason: "antivirus_error", detail: "AMSI HRESULT 0x80070005" } }),
      file(abs(x, fs[1][0]), { kind: "noFindings" }),
    ]);
  if (v.kind === "suspicious")
    x.report = report(x, v, [
      file(abs(x, fs[1][0]), v, {
        detectedType: "pe", sha256: "8b1a9953c4611296a827abf8c47804d7a2c3f1e0b9d8e7f6a5b4c3d2e1f0a9b8",
        findings: [
          { layer: "heuristics", severity: "suspicious", id: "heuristic.double_extension", description: "Double extension \".mp4.exe\": a program pretending to be a video", location: null },
          { layer: "heuristics", severity: "suspicious", id: "heuristic.exec_in_media", description: "Executable inside a video torrent", location: null },
        ],
      }),
      file(abs(x, fs[0][0]), { kind: "noFindings" }, { detectedType: "mp4" }),
    ]);
  if (v.kind === "malicious")
    x.report = report(x, v, [
      file(abs(x, fs[2][0]), v, {
        detectedType: "pe", sha256: EICAR_SHA,
        findings: [
          { layer: "yara", severity: "high", id: "yara.EICAR_Test_File", description: "EICAR antivirus test file", location: null },
          { layer: "antivirus", severity: "high", id: "antivirus.amsi", description: "Detected: EICAR-Test-File", location: null },
        ],
      }),
      file(abs(x, fs[0][0]), { kind: "noFindings" }, { detectedType: "zip" }),
      file(abs(x, fs[1][0]), { kind: "noFindings" }, { detectedType: "zip" }),
    ]);
}

let quarantine: QuarantineEntry[] = [
  { id: 14, torrentId: torrents[10].id, originalPath: abs(torrents[10], "Templates-Installer.exe"), sha256: EICAR_SHA, reason: "yara.EICAR_Test_File,antivirus.amsi", createdAt: Math.floor(Date.now() / 1000) - 7200 },
  { id: 9, torrentId: "f".repeat(40), originalPath: `${DL}\\Office-Forms-Bundle\\invoice_viewer.scr`, sha256: "9f2d4e1a7b3c5d6e8f0a1b2c3d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2e", reason: "antivirus.amsi", createdAt: Math.floor(Date.now() / 1000) - 6 * 86400 },
];

const IFACES: NetInterface[] = [
  { id: "NordLynx", name: "NordLynx", addresses: ["10.5.0.2"], up: true },
  { id: "Ethernet", name: "Ethernet", addresses: ["192.168.1.20", "fe80::1c2b:3a4d:5e6f:7081"], up: true },
  { id: "Wi-Fi", name: "Wi-Fi", addresses: [], up: false },
];

let settings: Settings = {
  downloadDir: DL, language: "system", theme: "system",
  limits: { downKibps: null, upKibps: 5120 }, listenPort: 50413, dht: true, upnp: true,
  seeding: { ratio: 2, minutes: 1440 }, queue: { maxActiveDownloads: 2, maxActiveSeeds: 5 },
  network: { bindInterface: null, killSwitch: true, encryption: "prefer" },
  deepguard: { enabled: true, autoScan: true, useAntivirus: true },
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
const summary = ({ files: _f, options: _o, seedingSecs: _s, report: _r, ...s }: MockTorrent): TorrentSummary => s;
const renumber = () => [...torrents].sort((a, b) => a.queuePosition - b.queuePosition).forEach((x, i) => (x.queuePosition = i));

function add(name: string, id: string, opts: AddOptions, magnet: boolean) {
  if (torrents.some((x) => x.id === id)) throw fail("torrent.already_exists", { id });
  const x = t(id, name, magnet ? 0 : 700 * MiB, 0, magnet ? { kind: "fetchingMetadata" } : opts.paused ? { kind: "paused" } : { kind: "downloading" });
  x.id = id;
  x.queuePosition = torrents.length;
  x.savePath = opts.savePath ?? settings.downloadDir;
  if (magnet) x.files = null;
  torrents.push(x);
  emit({ type: "torrentAdded", ...summary(x) });
  if (magnet)
    setTimeout(() => {
      if (!torrents.includes(x)) return;
      x.name = "debian-edu-13.2.0-amd64-netinst";
      x.totalBytes = 864 * MiB;
      x.files = [["debian-edu-13.2.0-amd64-netinst.iso", 864 * MiB, true], ["SHA256SUMS", 400, true], ["SHA256SUMS.sign", 800, true]];
      emit({ type: "metadataReady", id, name: x.name, files: x.files.map((f) => f[0]) });
      setState(x, opts.paused ? { kind: "paused" } : { kind: "downloading" });
    }, 3000);
  return id;
}

const randomId = () => Array.from({ length: 40 }, () => "0123456789abcdef"[Math.floor(Math.random() * 16)]).join("");

function scan(x: MockTorrent) {
  x.scanning = true;
  emit({ type: "scanStarted", id: x.id });
  setTimeout(() => {
    if (!torrents.includes(x)) return;
    x.scanning = false;
    const v: Verdict = x.verdict ?? { kind: "noFindings" };
    x.verdict = v;
    x.report ??= report(x, v, (x.files ?? []).map(([p]) => file(abs(x, p), { kind: "noFindings" })));
    x.report.scannedAt = Math.floor(Date.now() / 1000);
    emit({ type: "scanFinished", id: x.id, verdict: v });
  }, 2500);
}

const handlers: Record<string, (a: any) => unknown> = {
  add_magnet: ({ uri, opts }: { uri: string; opts: AddOptions }) => {
    const m = /^magnet:\?xt=urn:btih:([0-9a-f]{40}|[a-z2-7]{32})/i.exec(uri.trim()) ?? /^([0-9a-f]{40})$/i.exec(uri.trim());
    if (!m) throw fail("input.invalid", { field: "uri", reason: "not a v1 magnet link" });
    const name = /[?&]dn=([^&]+)/.exec(uri)?.[1];
    return add(name ? decodeURIComponent(name.replace(/\+/g, " ")) : m[1], m[1].length === 40 ? m[1].toLowerCase() : randomId(), opts, true);
  },
  add_torrent_file: ({ opts }: { opts: AddOptions }) => {
    if (!opts.useExistingFiles && opts.savePath?.toLowerCase().includes("exists"))
      throw fail("storage.file_exists", { path: `${opts.savePath}\\added-from-file.iso` });
    return add("added-from-file.iso", randomId(), opts, false);
  },
  pause: ({ id }) => {
    const x = find(id);
    if (x.state.kind !== "paused") setState(x, { kind: "paused" });
  },
  resume: ({ id }) => {
    const x = find(id);
    if (x.state.kind === "error" && x.state.code === "storage.path_missing")
      throw fail("storage.path_missing", { path: x.savePath }, "mock: The system cannot find the path specified. (os error 3)");
    if (["paused", "error", "queued", "completed"].includes(x.state.kind))
      setState(x, x.totalBytes > 0 && x.progressBytes >= x.totalBytes ? { kind: "seeding" } : { kind: "downloading" });
  },
  remove: ({ id }) => {
    torrents.splice(torrents.indexOf(find(id)), 1);
    renumber();
    emit({ type: "torrentRemoved", id });
  },
  list_torrents: () => ({ seq, torrents: torrents.map(summary) }),
  torrent_details: ({ id }): TorrentDetails => {
    const x = find(id);
    const files: FileEntry[] | null = x.files?.map(([path, len, selected], index) => ({
      index, path, lengthBytes: len, selected,
      progressBytes: Math.round(len * (x.totalBytes ? x.progressBytes / x.totalBytes : 0)),
    })) ?? null;
    return {
      ...summary(x), files, options: x.options, seedingSecs: x.seedingSecs,
      hashFailedPieces: x.id.startsWith("3b") ? 2 : 0,
      uploadedBytes: Math.round(x.progressBytes * 0.1),
      uploadedTotal: Math.round(x.totalBytes * x.ratio),
      downloadedTotal: x.progressBytes,
      errorDetail: x.state.kind === "error" ? "mock: The system cannot find the path specified. (os error 3)" : null,
    };
  },
  torrent_peers: ({ id }): PeerInfo[] => {
    const x = find(id);
    return Array.from({ length: Math.min(x.peers, 60) }, (_, i) => ({
      addr: `203.0.113.${10 + i}:${51000 + i * 7}`,
      client: ["qBittorrent 5.1.2", "Transmission 4.0.6", "rqbit 9.1.0", null][i % 4],
      connection: i % 3 ? "tcp" : "utp",
      downloadedBytes: Math.round(x.progressBytes / (i + 4)),
      uploadedBytes: Math.round(x.progressBytes / (i + 9)),
    }));
  },
  get_settings: () => settings,
  update_settings: ({ patch }: { patch: SettingsPatch }) => {
    if (patch.downloadDir != null && !/^[a-z]:\\/i.test(patch.downloadDir))
      throw fail("input.invalid", { field: "downloadDir", reason: "must be an absolute path" });
    const restartRequired = (["listenPort", "dht", "upnp", "network"] as const).filter(
      (k) => k in patch && JSON.stringify(patch[k]) !== JSON.stringify(settings[k]),
    );
    settings = { ...settings, ...patch };
    return { settings, restartRequired };
  },
  set_file_selection: ({ id, files }: { id: string; files: number[] }) => {
    const x = find(id);
    if (!files.length) throw fail("input.invalid", { field: "files", reason: "select at least one file" });
    if (!x.files) throw fail("input.invalid", { field: "files", reason: "metadata is not known yet" });
    x.files = x.files.map(([p, b], i) => [p, b, files.includes(i)]);
  },
  set_torrent_options: ({ id, options }: { id: string; options: TorrentOptions }) => {
    if (options.seedRatio != null && !(options.seedRatio >= 0)) throw fail("input.invalid", { field: "seedRatio", reason: "must be ≥ 0" });
    find(id).options = options;
  },
  move_in_queue: ({ id, position }: { id: string; position: number }) => {
    const x = find(id);
    const order = [...torrents].sort((a, b) => a.queuePosition - b.queuePosition).filter((y) => y !== x);
    order.splice(Math.min(position, order.length), 0, x);
    order.forEach((y, i) => (y.queuePosition = i));
  },
  list_network_interfaces: () => IFACES,
  network_status: () => ({
    bindInterface: settings.network.bindInterface,
    boundAddress: IFACES.find((i) => i.id === settings.network.bindInterface)?.addresses[0] ?? null,
    online: true,
    p2pReachable: P2P_BLOCKED ? (tick < 3 ? null : false) : true,
  }),
  security_report: ({ id }) => {
    const x = find(id);
    return { scanning: x.scanning, report: x.report, partial: !!x.scanPartial };
  },
  rescan: ({ id }) => {
    const x = find(id);
    if (!settings.deepguard.enabled) throw fail("input.invalid", { field: "deepguard", reason: "DeepGuard is turned off" });
    if (!(x.totalBytes > 0 && x.progressBytes >= x.totalBytes)) throw fail("input.invalid", { field: "id", reason: "torrent is not complete" });
    if (!x.scanning) scan(x);
  },
  list_quarantine: () => quarantine,
  quarantine_restore: ({ quarantineId }: { quarantineId: number }) => {
    const e = quarantine.find((q) => q.id === quarantineId);
    if (!e) throw fail("input.invalid", { field: "quarantineId", reason: "unknown or already restored" });
    quarantine = quarantine.filter((q) => q !== e);
  },
  deepguard_status: (): EngineInfo => ({ ...ENGINES, antivirus: settings.deepguard.useAntivirus ? ENGINES.antivirus : null }),
};

// `?p2pBlocked` in the URL simulates a network that blocks BitTorrent (notice after 3 s).
const P2P_BLOCKED = typeof location !== "undefined" && new URLSearchParams(location.search).has("p2pBlocked");

setInterval(() => {
  tick++;
  if (P2P_BLOCKED && tick === 3) emit({ type: "notice", level: "warn", code: "network.p2p_blocked", params: { seconds: "150", bound: "false" } });
  const full = tick % 10 === 0;
  for (const x of torrents) {
    const active = x.state.kind === "downloading" || x.state.kind === "seeding";
    const wobble = 0.7 + Math.random() * 0.6;
    x.downBps = x.state.kind === "downloading" ? Math.round((x.id.startsWith("3b") ? 11.8 : 5.6) * MiB * wobble) : 0;
    x.upBps = active ? Math.round(400 * 1024 * wobble) : 0;
    x.peers = active ? 10 + (x.name.length % 50) : x.state.kind === "fetchingMetadata" ? 3 : 0;
    if (x.state.kind === "downloading") {
      x.progressBytes = Math.min(x.totalBytes, x.progressBytes + x.downBps);
      x.etaSecs = x.downBps ? Math.round((x.totalBytes - x.progressBytes) / x.downBps) : null;
      if (x.totalBytes && x.progressBytes >= x.totalBytes) {
        setState(x, { kind: "seeding" });
        if (settings.deepguard.enabled && settings.deepguard.autoScan) scan(x);
      }
    } else x.etaSecs = null;
    if (x.state.kind === "seeding") x.seedingSecs++;
    if (x.state.kind === "checking" && tick % 8 === 0) setState(x, { kind: "downloading" });
  }
  emit({
    type: "statsTick",
    full,
    torrents: torrents.map(({ id, totalBytes, progressBytes, downBps, upBps, peers, etaSecs, ratio }) => ({ id, totalBytes, progressBytes, downBps, upBps, peers, etaSecs, ratio })),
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
