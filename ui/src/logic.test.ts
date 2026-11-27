import { describe, expect, it } from "vitest";
import type { FileEntry, TorrentSummary, Verdict } from "./api";
import i18n from "./i18n";
import {
  badgeOf, clickSelect, draftIndices, filePartial, isLastSelected, matchesFilter, noticeText, quarantinedIndices,
  queueMoves, sortTorrents, toggleAll, toggleFile, verdictBadge,
} from "./logic";

const tor = (id: string, extra: Partial<TorrentSummary> = {}): TorrentSummary => ({
  id, name: id, state: { kind: "downloading" }, savePath: "C:\\d", totalBytes: 100, progressBytes: 0, downBps: 0, upBps: 0,
  peers: 0, etaSecs: null, scanning: false, verdict: null, queuePosition: 0, ratio: 0, ...extra,
});

describe("security badge", () => {
  it("maps scanning / verdict to the badge, never hiding an incomplete scan", () => {
    expect(badgeOf(tor("a"))).toBe("pending"); // incomplete, never scanned
    expect(badgeOf(tor("a", { progressBytes: 100 }))).toBe("unscanned");
    // A rescan keeps the old verdict but shows scanning.
    expect(badgeOf(tor("a", { scanning: true, verdict: { kind: "malicious" } }))).toBe("scanning");
    for (const kind of ["noFindings", "low", "suspicious", "malicious"] as const)
      expect(badgeOf(tor("a", { verdict: { kind } }))).toBe(kind);
    expect(badgeOf(tor("a", { verdict: { kind: "notScanned", reason: "antivirus_error" } }))).toBe("notScanned");
  });

  it("marks noFindings from a partial scan, reading the flag defensively", () => {
    expect(badgeOf(tor("a", { verdict: { kind: "noFindings" }, scanPartial: true }))).toBe("noFindingsPartial");
    expect(badgeOf(tor("a", { verdict: { kind: "noFindings", partial: true } }))).toBe("noFindingsPartial");
    expect(verdictBadge({ kind: "noFindings" }, { partial: false }, null, undefined)).toBe("noFindings");
    // Only noFindings changes; a malicious verdict stays malicious.
    expect(verdictBadge({ kind: "malicious" } as Verdict, { partial: true })).toBe("malicious");
    const ok = { status: "scanned" } as const;
    expect(filePartial({ antivirus: ok, yara: ok, heuristics: ok })).toBe(false);
    expect(filePartial({ antivirus: ok, yara: { status: "partial", note: "head/tail" }, heuristics: ok })).toBe(true);
    expect(filePartial({ antivirus: { status: "notScanned", reason: "antivirus_unavailable", detail: "" }, yara: ok, heuristics: ok })).toBe(true);
  });
});

describe("filters and sorting", () => {
  it("applies the rail predicates", () => {
    const seedDone = tor("s", { state: { kind: "seeding" }, progressBytes: 100 });
    expect(matchesFilter(seedDone, "completed")).toBe(true);
    expect(matchesFilter(seedDone, "seeding")).toBe(true);
    expect(matchesFilter(tor("m", { state: { kind: "fetchingMetadata" } }), "downloading")).toBe(true);
    expect(matchesFilter(tor("q", { state: { kind: "queued" } }), "downloading")).toBe(false);
    expect(matchesFilter(tor("n", { verdict: { kind: "noFindings" } }), "security")).toBe(false);
    expect(matchesFilter(tor("x", { verdict: { kind: "notScanned", reason: "scan_failed" } }), "security")).toBe(true);
  });

  it("sorts by a column and reverses; ties keep queue order", () => {
    const list = [tor("b", { queuePosition: 1, downBps: 5 }), tor("a", { queuePosition: 0, downBps: 5 }), tor("c", { queuePosition: 2, downBps: 9 })];
    expect(sortTorrents(list, "q", 1).map((x) => x.id)).toEqual(["a", "b", "c"]);
    expect(sortTorrents(list, "down", -1).map((x) => x.id)).toEqual(["c", "b", "a"]);
    expect(sortTorrents(list, "down", 1).map((x) => x.id)).toEqual(["a", "b", "c"]);
  });

  it("click / ctrl / shift selection", () => {
    const v = ["a", "b", "c", "d"];
    expect(clickSelect(v, [], null, "b", {})).toEqual({ sel: ["b"], anchor: "b" });
    expect(clickSelect(v, ["b"], "b", "d", { shift: true }).sel).toEqual(["b", "c", "d"]);
    expect(clickSelect(v, ["b"], "b", "d", { ctrl: true })).toEqual({ sel: ["b", "d"], anchor: "d" });
    expect(clickSelect(v, ["b", "d"], "d", "b", { ctrl: true }).sel).toEqual(["d"]);
  });
});

describe("file selection draft", () => {
  const files = (sel: boolean[]): FileEntry[] =>
    sel.map((selected, index) => ({ index, path: `dir/f${index}`, lengthBytes: 10, progressBytes: 0, selected }));
  const none = [false, false, false];

  it("never lets the last selected file be cleared", () => {
    let d = [true, true, false];
    d = toggleFile(d, none, 0, false);
    expect(d).toEqual([false, true, false]);
    expect(isLastSelected(d, 1)).toBe(true);
    expect(toggleFile(d, none, 1, false)).toEqual([false, true, false]);
    expect(toggleFile(d, none, 2, true)).toEqual([false, true, true]);
  });

  it("'all' off keeps the first unlocked file; locked (quarantined) files never change", () => {
    const locked = [true, false, false];
    expect(toggleAll([false, true, true], locked, false)).toEqual([false, true, false]);
    expect(toggleAll([false, true, false], locked, true)).toEqual([false, true, true]);
    expect(toggleFile([false, true, true], locked, 0, true)).toEqual([false, true, true]);
  });

  it("sends file indices, not row positions", () => {
    const fs = files([true, false, true]).map((f) => ({ ...f, index: f.index + 10 }));
    expect(draftIndices(fs, [true, false, true])).toEqual([10, 12]);
  });

  it("finds quarantined files of this torrent by path", () => {
    const fs = files([true, false]);
    const q = [
      { id: 1, torrentId: "t", originalPath: "C:\\Down\\Pack\\dir\\f1", sha256: "", reason: "", createdAt: 0 },
      { id: 2, torrentId: "other", originalPath: "C:\\Down\\Pack\\dir\\f0", sha256: "", reason: "", createdAt: 0 },
    ];
    expect([...quarantinedIndices(q, "t", fs)]).toEqual([1]);
  });
});

describe("queue moves (0-based, one shared order)", () => {
  const q = ["a", "b", "c", "d", "e"].map((id, i) => ({ id, queuePosition: i }));

  it("up/down send the 0-based neighbour position and keep picked rows together", () => {
    expect(queueMoves(q, ["c"], "up")).toEqual([{ id: "c", position: 1 }]);
    expect(queueMoves(q, ["c"], "down")).toEqual([{ id: "c", position: 3 }]);
    expect(queueMoves(q, ["a"], "up")).toEqual([]); // already first
    expect(queueMoves(q, ["b", "c"], "up")).toEqual([{ id: "b", position: 0 }, { id: "c", position: 1 }]);
    expect(queueMoves(q, ["a", "b"], "up")).toEqual([]); // blocked at the top
    expect(queueMoves(q, ["c", "d"], "down")).toEqual([{ id: "d", position: 4 }, { id: "c", position: 3 }]);
  });

  it("top/bottom keep the relative order of the picked rows", () => {
    expect(queueMoves(q, ["d", "b"], "top")).toEqual([{ id: "b", position: 0 }, { id: "d", position: 1 }]);
    expect(queueMoves(q, ["a", "c"], "bottom")).toEqual([{ id: "a", position: 4 }, { id: "c", position: 4 }]);
    expect(queueMoves(q, ["d", "e"], "bottom")).toEqual([]);
  });

  it("uses the queue order, not the array order", () => {
    const shuffled = [{ id: "x", queuePosition: 2 }, { id: "y", queuePosition: 0 }, { id: "z", queuePosition: 1 }];
    expect(queueMoves(shuffled, ["x"], "up")).toEqual([{ id: "x", position: 1 }]);
  });
});

describe("notice text", () => {
  it("names the interface or folder from params, and falls back to the catalog text without them", async () => {
    await i18n.changeLanguage("en");
    expect(noticeText(i18n, { code: "network.interface_down", params: { interface: "NordLynx" } })).toBe(
      "Interface NordLynx is unavailable. All transfers are paused (kill switch).",
    );
    expect(noticeText(i18n, { code: "network.interface_down", params: {} })).toBe(
      "The selected network interface is down. Transfers are paused.",
    );
    expect(noticeText(i18n, { code: "storage.partial_delete", params: { count: "3" } })).toBe("3 file(s) could not be deleted.");
    expect(noticeText(i18n, { code: "no.such_code", params: {} })).toBe("Unexpected error. Details are in the log.");
    await i18n.changeLanguage("pl");
    expect(noticeText(i18n, { code: "storage.path_missing", params: { path: "E:\\Filmy" } })).toBe(
      "Brak folderu E:\\Filmy. Podłącz dysk ponownie, a potem wznów torrent.",
    );
    await i18n.changeLanguage("en");
  });

  it("explains network.p2p_blocked (VPN without P2P) in both languages; params do not change the text", async () => {
    const n = { code: "network.p2p_blocked", params: { seconds: "150", bound: "false" } };
    await i18n.changeLanguage("pl");
    expect(noticeText(i18n, n)).toBe(
      "Od kilku minut nie udało się połączyć z żadnym trackerem, węzłem DHT ani peerem. " +
        "Najczęstsza przyczyna to VPN bez obsługi P2P. Przełącz się na serwer P2P swojego VPN-a albo wyłącz VPN " +
        "(wtedy Twój adres IP będzie widoczny dla innych).",
    );
    expect(i18n.t("status/p2pBlocked")).toBe("Brak połączeń P2P – sprawdź VPN");
    await i18n.changeLanguage("en");
    expect(noticeText(i18n, { ...n, params: { seconds: "150", bound: "true", interface: "NordLynx" } })).toMatch(
      /^For several minutes no tracker.*VPN without P2P support.*IP address will then be visible/,
    );
    expect(noticeText(i18n, { code: "network.p2p_ok", params: {} })).toBe("BitTorrent connections work again.");
    expect(i18n.t("status/p2pBlocked")).toBe("No P2P connections – check your VPN");
  });
});
