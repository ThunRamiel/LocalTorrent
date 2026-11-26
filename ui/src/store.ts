// Torrent list state fed by one snapshot (`list_torrents`) plus the ordered event stream (contracts.md §6).
import { useEffect, useReducer } from "react";
import { listTorrents, onEngineEvent, type EngineEvent, type Snapshot, type TorrentSummary } from "./api";

export const HISTORY = 60;

export interface EngineState {
  torrents: TorrentSummary[];
  /** seq of the last applied snapshot or event; null while (re)loading. */
  seq: number | null;
  /** Events received while loading, replayed on top of the snapshot. */
  pending: EngineEvent[];
  /** Bumped whenever a reload via `list_torrents` is needed. */
  reloads: number;
  session: { downBps: number; upBps: number };
  history: { down: number[]; up: number[] };
  notice: { level: string; code: string } | null;
}

export type Action =
  | { type: "snapshot"; snapshot: Snapshot }
  | { type: "event"; event: EngineEvent }
  | { type: "dismissNotice" };

export const initialState: EngineState = {
  torrents: [],
  seq: null,
  pending: [],
  reloads: 0,
  session: { downBps: 0, upBps: 0 },
  history: { down: [], up: [] },
  notice: null,
};

const reload = (s: EngineState): EngineState => ({ ...s, seq: null, pending: [], reloads: s.reloads + 1 });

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
      const push = (a: number[], v: number) => [...a, v].slice(-HISTORY);
      return {
        ...s,
        torrents: s.torrents.map((t) => {
          const e = byId.get(t.id);
          return e ? { ...t, ...e } : t;
        }),
        session: ev.session,
        history: { down: push(s.history.down, ev.session.downBps), up: push(s.history.up, ev.session.upBps) },
      };
    }
    case "notice":
      return { ...s, notice: { level: ev.level, code: ev.code } };
    case "resync":
      return s; // handled by the caller
  }
}

export function reducer(s: EngineState, a: Action): EngineState {
  switch (a.type) {
    case "dismissNotice":
      return { ...s, notice: null };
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
