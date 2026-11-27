// Torrent list state fed by one snapshot (`list_torrents`) plus the ordered event stream (contracts.md §6).
import { useEffect, useReducer } from "react";
import { listTorrents, onEngineEvent, type EngineEvent, type Snapshot, type TorrentSummary } from "./api";

export interface Notice {
  key: number;
  level: string;
  code: string;
  params: Record<string, string>;
}

export interface EngineState {
  torrents: TorrentSummary[];
  /** seq of the last applied snapshot or event; null while (re)loading. */
  seq: number | null;
  /** Events received while loading, replayed on top of the snapshot. */
  pending: EngineEvent[];
  /** Bumped whenever a reload via `list_torrents` is needed. */
  reloads: number;
  session: { downBps: number; upBps: number };
  notices: Notice[];
  noticeKey: number;
  /** Last scanFinished/quarantined event: the drawer refetches `security_report` when it names its torrent. */
  security: { id: string; seq: number } | null;
  /** Bumped on quarantined/scanFinished so the quarantine list is refetched. */
  quarantineTick: number;
}

export type Action =
  | { type: "snapshot"; snapshot: Snapshot }
  | { type: "event"; event: EngineEvent }
  | { type: "dismissNotice"; key: number }
  /** Queue moves emit no event, so the UI asks for a fresh snapshot. */
  | { type: "reload" };

export const initialState: EngineState = {
  torrents: [],
  seq: null,
  pending: [],
  reloads: 0,
  session: { downBps: 0, upBps: 0 },
  notices: [],
  noticeKey: 0,
  security: null,
  quarantineTick: 0,
};

const reload = (s: EngineState): EngineState => ({ ...s, seq: null, pending: [], reloads: s.reloads + 1 });

// Each pair replaces itself: interface up replaces down and vice versa, P2P ok replaces blocked.
const PAIRS = [
  ["network.interface_down", "network.interface_up"],
  ["network.p2p_blocked", "network.p2p_ok"],
];

function addNotice(s: EngineState, n: Omit<Notice, "key">): EngineState {
  const pair = PAIRS.find((p) => p.includes(n.code));
  const same = (x: Notice) =>
    pair
      ? pair.includes(x.code)
      : x.code === n.code && JSON.stringify(x.params) === JSON.stringify(n.params);
  const key = s.noticeKey + 1;
  return { ...s, noticeKey: key, notices: [...s.notices.filter((x) => !same(x)), { ...n, key }] };
}

function apply(s: EngineState, ev: EngineEvent): EngineState {
  const patch = (id: string, f: (t: TorrentSummary) => TorrentSummary) => ({
    ...s,
    torrents: s.torrents.map((t) => (t.id === id ? f(t) : t)),
  });
  switch (ev.type) {
    case "torrentAdded": {
      const { seq: _seq, type: _type, ...t } = ev;
      return { ...s, torrents: [...s.torrents.filter((x) => x.id !== t.id), t] };
    }
    case "torrentRemoved":
      return { ...s, torrents: s.torrents.filter((t) => t.id !== ev.id) };
    case "torrentState":
      return patch(ev.id, (t) => ({ ...t, state: ev.state }));
    case "metadataReady":
      return patch(ev.id, (t) => ({ ...t, name: ev.name }));
    case "statsTick": {
      const byId = new Map(ev.torrents.map((e) => [e.id, e]));
      return {
        ...s,
        torrents: s.torrents.map((t) => {
          const e = byId.get(t.id);
          return e ? { ...t, ...e } : t;
        }),
        session: ev.session,
      };
    }
    case "scanStarted":
      return patch(ev.id, (t) => ({ ...t, scanning: true }));
    case "scanFinished":
      return {
        // scanPartial is only known if the event carries it; otherwise the next snapshot brings it.
        ...patch(ev.id, (t) => ({
          ...t, scanning: false, verdict: ev.verdict,
          scanPartial: ev.scanPartial ?? ev.partial ?? (ev.verdict.kind === t.verdict?.kind ? t.scanPartial : undefined),
        })),
        security: { id: ev.id, seq: ev.seq },
        quarantineTick: s.quarantineTick + 1,
      };
    case "quarantined":
      return { ...s, security: { id: ev.id, seq: ev.seq }, quarantineTick: s.quarantineTick + 1 };
    case "notice":
      return addNotice(s, { level: ev.level, code: ev.code, params: ev.params ?? {} });
    case "resync":
      return s; // handled by the caller
  }
}

export function reducer(s: EngineState, a: Action): EngineState {
  switch (a.type) {
    case "dismissNotice":
      return { ...s, notices: s.notices.filter((n) => n.key !== a.key) };
    case "reload":
      return reload(s);
    case "snapshot": {
      // A stale snapshot from an overlapping reload must not roll the list back.
      if (s.seq !== null && a.snapshot.seq < s.seq) return s;
      let next: EngineState = { ...s, torrents: a.snapshot.torrents, seq: a.snapshot.seq, pending: [] };
      for (const ev of s.pending) next = reducer(next, { type: "event", event: ev });
      return next;
    }
    case "event": {
      const ev = a.event;
      // The adapter emits resync (with seq 0) when it dropped events; it must never be filtered by seq.
      if (ev.type === "resync") return reload(s);
      if (s.seq === null) return { ...s, pending: [...s.pending, ev] };
      if (ev.seq <= s.seq) return s;
      if (ev.seq !== s.seq + 1) return reload(s);
      return { ...apply(s, ev), seq: ev.seq };
    }
  }
}

/** Subscribes first, then loads the snapshot (contracts.md §6 startup order). */
export function useEngine() {
  const [state, dispatch] = useReducer(reducer, initialState);
  const [loadError, setLoadError] = useReducer((_: unknown, e: unknown) => e, null);
  // A later successful snapshot clears an earlier load error banner.
  const onSnapshot = (snapshot: Snapshot) => {
    setLoadError(null);
    dispatch({ type: "snapshot", snapshot });
  };

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    onEngineEvent((event) => dispatch({ type: "event", event })).then((u) => {
      if (cancelled) return u();
      unlisten = u;
      listTorrents().then(onSnapshot, setLoadError);
    }, setLoadError);
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);

  useEffect(() => {
    if (state.reloads === 0) return;
    listTorrents().then(onSnapshot, setLoadError);
  }, [state.reloads]);

  return { state, dispatch, loadError };
}
