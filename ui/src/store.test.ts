import { describe, expect, it } from "vitest";
import type { EngineEvent, TorrentSummary } from "./api";
import { initialState, reducer, type EngineState } from "./store";

const t = (id: string): TorrentSummary => ({
  id, name: id, state: { kind: "downloading" }, savePath: "C:\d", totalBytes: 100,
  progressBytes: 0, downBps: 0, upBps: 0, peers: 0, etaSecs: null,
});
const tick = (seq: number, progressBytes: number): EngineEvent => ({
  seq, type: "statsTick", full: false,
  torrents: [{ id: "a", totalBytes: 100, progressBytes, downBps: 1, upBps: 0, peers: 1, etaSecs: 5 }],
  session: { downBps: 1, upBps: 0 },
});
const ev = (s: EngineState, event: EngineEvent) => reducer(s, { type: "event", event });
const loaded = (seq = 10) => reducer(initialState, { type: "snapshot", snapshot: { seq, torrents: [t("a")] } });

describe("event reducer", () => {
  it("replays buffered events newer than the snapshot", () => {
    let s = ev(initialState, tick(9, 10)); // already in the snapshot
    s = ev(s, tick(11, 50));
    s = reducer(s, { type: "snapshot", snapshot: { seq: 10, torrents: [t("a")] } });
    expect(s.seq).toBe(11);
    expect(s.torrents[0].progressBytes).toBe(50);
    expect(s.history.down).toEqual([1]);
  });

  it("applies in-order events and drops old ones", () => {
    let s = ev(loaded(), tick(11, 30));
    s = ev(s, tick(11, 99)); // duplicate
    s = ev(s, tick(5, 99)); // stale
    expect(s.seq).toBe(11);
    expect(s.torrents[0].progressBytes).toBe(30);
    s = ev(s, { seq: 12, type: "torrentState", id: "a", state: { kind: "checking", paused: true } });
    s = ev(s, { seq: 13, type: "torrentRemoved", id: "a" });
    expect(s.torrents).toEqual([]);
  });

  it("requests a reload on a seq gap", () => {
    const s = ev(loaded(), tick(13, 30));
    expect(s.seq).toBeNull();
    expect(s.reloads).toBe(1);
    expect(s.torrents[0].progressBytes).toBe(0); // gap event not applied
  });

  it("requests a reload on resync", () => {
    const s = ev(loaded(), { seq: 11, type: "resync" });
    expect(s.seq).toBeNull();
    expect(s.reloads).toBe(1);
  });

  it("honours the adapter's resync (seq 0) even below the snapshot seq or while loading", () => {
    expect(ev(loaded(10), { seq: 0, type: "resync" }).reloads).toBe(1);
    // Events buffered before the resync are stale: the reload must not replay them.
    const loading = ev(initialState, tick(3, 10));
    const s = ev(loading, { seq: 0, type: "resync" });
    expect(s.reloads).toBe(1);
    expect(s.pending).toEqual([]);
  });

  it("ignores a stale snapshot from an overlapping reload", () => {
    const s = reducer(loaded(20), { type: "snapshot", snapshot: { seq: 15, torrents: [] } });
    expect(s.torrents).toHaveLength(1);
  });
});
