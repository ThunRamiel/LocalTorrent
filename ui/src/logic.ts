// Pure view logic (no React): filters, sorting, badges, selection drafts, queue moves, notice text.
// Business rules stay in the backend; these only decide what to show and which commands to send.
import type { i18n as I18n } from "i18next";
import type { FileEntry, FileReport, QuarantineEntry, TorrentState, TorrentSummary, Verdict } from "./api";
import type { Notice } from "./store";

export const isComplete = (t: Pick<TorrentSummary, "totalBytes" | "progressBytes">) =>
  t.totalBytes > 0 && t.progressBytes >= t.totalBytes;
export const fraction = (t: Pick<TorrentSummary, "totalBytes" | "progressBytes">) =>
  t.totalBytes ? Math.min(1, t.progressBytes / t.totalBytes) : 0;

// ---------- Security badge (ui-api-e7-e8.md "Security badge mapping") ----------

export type Badge =
  | "scanning" | "pending" | "unscanned" | "noFindings" | "noFindingsPartial" | "low" | "suspicious" | "malicious" | "notScanned";

/** True when any of the given objects carries `partial: true` (field read defensively, absent = false). */
export const anyPartial = (...xs: unknown[]) => xs.some((x) => !!x && (x as { partial?: unknown }).partial === true);

/** Incomplete-scan check for one file: the flag, or any layer that did not fully run. */
export const filePartial = (f: Pick<FileReport, "antivirus" | "yara" | "heuristics"> & { partial?: boolean }) =>
  anyPartial(f) || [f.antivirus, f.yara, f.heuristics].some((l) => l.status !== "scanned");

/** Verdict kind for display: noFindings becomes noFindingsPartial when the scan was incomplete. */
export function verdictBadge(v: Verdict, ...partialSources: unknown[]): Badge {
  return v.kind === "noFindings" && anyPartial(v, ...partialSources) ? "noFindingsPartial" : v.kind;
}

export function badgeOf(t: Pick<TorrentSummary, "scanning" | "verdict" | "totalBytes" | "progressBytes" | "scanPartial">): Badge {
  if (t.scanning) return "scanning";
  if (!t.verdict) return isComplete(t) ? "unscanned" : "pending";
  return verdictBadge(t.verdict, { partial: t.scanPartial === true });
}

/** Shield symbol and color class per badge; every badge also carries a word (never color alone). */
export const BADGE_LOOK: Record<Badge, { shield: string; cls: string }> = {
  scanning: { shield: "sh-scan", cls: "dg-scan" },
  pending: { shield: "sh-pend", cls: "dg-pend" },
  unscanned: { shield: "sh-pend", cls: "dg-pend" },
  noFindings: { shield: "sh-none", cls: "dg-none" },
  noFindingsPartial: { shield: "sh-part", cls: "dg-part" },
  low: { shield: "sh-sus", cls: "dg-sus" },
  suspicious: { shield: "sh-sus", cls: "dg-sus" },
  malicious: { shield: "sh-mal", cls: "dg-mal" },
  notScanned: { shield: "sh-ns", cls: "dg-ns" },
};

/** Badges that deserve attention (Security filter, tab dot). */
export const needsAttention = (b: Badge) => b === "low" || b === "suspicious" || b === "malicious" || b === "notScanned";

// ---------- Filters (spec §5.1) ----------

export const FILTERS = ["all", "downloading", "seeding", "queued", "completed", "paused", "errors", "security"] as const;
export type Filter = (typeof FILTERS)[number];

export function matchesFilter(t: TorrentSummary, f: Filter): boolean {
  const k = t.state.kind;
  switch (f) {
    case "all":
      return true;
    case "downloading":
      return k === "downloading" || k === "fetchingMetadata" || k === "checking";
    case "seeding":
      return k === "seeding";
    case "queued":
      return k === "queued";
    case "completed":
      return k === "completed" || (k === "seeding" && isComplete(t));
    case "paused":
      return k === "paused";
    case "errors":
      return k === "error";
    case "security":
      return t.verdict != null && needsAttention(t.verdict.kind);
  }
}

// ---------- Sorting (spec §5.2) ----------

export type SortKey = "q" | "name" | "progress" | "state" | "down" | "up" | "eta" | "ratio" | "peers" | "dg";
const STATE_ORDER: TorrentState["kind"][] = ["error", "fetchingMetadata", "checking", "downloading", "queued", "seeding", "paused", "completed"];
const BADGE_ORDER: Badge[] = ["malicious", "suspicious", "notScanned", "low", "noFindingsPartial", "scanning", "unscanned", "pending", "noFindings"];

const sortValue = (t: TorrentSummary, k: SortKey): number | string => {
  switch (k) {
    case "q": return t.queuePosition;
    case "name": return t.name.toLowerCase();
    case "progress": return fraction(t);
    case "state": return STATE_ORDER.indexOf(t.state.kind);
    case "down": return t.downBps;
    case "up": return t.upBps;
    case "eta": return t.etaSecs ?? Number.MAX_SAFE_INTEGER;
    case "ratio": return t.ratio;
    case "peers": return t.peers;
    case "dg": return BADGE_ORDER.indexOf(badgeOf(t));
  }
};

export function sortTorrents(list: TorrentSummary[], key: SortKey, dir: 1 | -1): TorrentSummary[] {
  return [...list].sort((a, b) => {
    const x = sortValue(a, key), y = sortValue(b, key);
    return (x > y ? 1 : x < y ? -1 : a.queuePosition - b.queuePosition) * dir;
  });
}

// ---------- Row selection (spec §5.3) ----------

export function clickSelect(
  visible: string[], sel: string[], anchor: string | null, id: string, mods: { ctrl?: boolean; shift?: boolean },
): { sel: string[]; anchor: string | null } {
  if (mods.shift && anchor && visible.includes(anchor)) {
    const [a, b] = [visible.indexOf(anchor), visible.indexOf(id)].sort((x, y) => x - y);
    const range = visible.slice(a, b + 1);
    return { sel: mods.ctrl ? [...new Set([...sel, ...range])] : range, anchor };
  }
  if (mods.ctrl) return { sel: sel.includes(id) ? sel.filter((x) => x !== id) : [...sel, id], anchor: id };
  return { sel: [id], anchor: id };
}

// ---------- File selection draft (spec §6.2; the backend rejects an empty selection) ----------

export const selectedCount = (draft: boolean[]) => draft.filter(Boolean).length;
export const isLastSelected = (draft: boolean[], i: number) => draft[i] && selectedCount(draft) === 1;

/** Unchecking the last selected file is refused; locked (quarantined) files never change. */
export function toggleFile(draft: boolean[], locked: boolean[], i: number, checked: boolean): boolean[] {
  if (locked[i] || (!checked && isLastSelected(draft, i))) return draft;
  return draft.map((v, j) => (j === i ? checked : v));
}

/** "All" on selects every unlocked file; off keeps only the first unlocked file. */
export function toggleAll(draft: boolean[], locked: boolean[], checked: boolean): boolean[] {
  const first = locked.indexOf(false);
  if (first < 0) return draft;
  return draft.map((v, j) => (locked[j] ? v : checked || j === first));
}

export const draftChanged = (files: FileEntry[], draft: boolean[]) => files.some((f, i) => f.selected !== draft[i]);
export const draftIndices = (files: FileEntry[], draft: boolean[]) => files.filter((_, i) => draft[i]).map((f) => f.index);

const norm = (p: string) => p.replace(/[\\/]+/g, "/").toLowerCase();

/** Whether an absolute path (report, quarantine) is the torrent file `rel` (`/`-separated, relative). */
export const isSameFile = (abs: string, rel: string) => {
  const a = norm(abs), r = norm(rel);
  return a === r || a.endsWith("/" + r);
};

/** File indices of a torrent that sit in quarantine (FileEntry has no flag; match by path). */
export function quarantinedIndices(entries: QuarantineEntry[], torrentId: string, files: FileEntry[]): Set<number> {
  const mine = entries.filter((e) => e.torrentId === torrentId);
  return new Set(files.filter((f) => mine.some((e) => isSameFile(e.originalPath, f.path))).map((f) => f.index));
}

// ---------- Queue (move_in_queue is 0-based, one order for downloads and seeds) ----------

export type QueueMove = "top" | "up" | "down" | "bottom";

/**
 * The `move_in_queue(id, position)` calls, in order, that move `picked` one step (or to an end)
 * while keeping their relative order. Positions are indices in the whole queue.
 */
export function queueMoves(
  torrents: Pick<TorrentSummary, "id" | "queuePosition">[], picked: string[], move: QueueMove,
): { id: string; position: number }[] {
  const order = [...torrents].sort((a, b) => a.queuePosition - b.queuePosition).map((t) => t.id);
  const sel = order.filter((id) => picked.includes(id));
  const out: { id: string; position: number }[] = [];
  if (move === "top") sel.forEach((id, i) => order.indexOf(id) !== i && out.push({ id, position: i }));
  else if (move === "bottom") {
    // Each goes to the end in turn, so the first picked ends up first among them.
    // Skipping only some would be wrong: a later move shifts the ones already at the end.
    const tail = order.slice(order.length - sel.length);
    if (sel.some((id, i) => tail[i] !== id)) sel.forEach((id) => out.push({ id, position: order.length - 1 }));
  } else {
    const d = move === "up" ? -1 : 1;
    for (const id of d < 0 ? sel : [...sel].reverse()) {
      const i = order.indexOf(id), j = i + d;
      if (j < 0 || j >= order.length || picked.includes(order[j])) continue;
      [order[i], order[j]] = [order[j], order[i]];
      out.push({ id, position: j });
    }
  }
  return out;
}

// ---------- Notices ----------

/**
 * Banner text for a `notice` event. `notice/<code>` variants name the interface or folder from
 * `params`; without the needed params the generic `errors/<code>` catalog text is used.
 */
export function noticeText(i18n: Pick<I18n, "t" | "exists">, n: Pick<Notice, "code" | "params">): string {
  const key = `notice/${n.code}`;
  const needs: Record<string, string> = {
    "network.interface_down": "interface",
    "network.interface_up": "interface",
    "network.bind_failed": "interface",
    "storage.path_missing": "path",
  };
  if (needs[n.code] && n.params[needs[n.code]] && i18n.exists(key)) return i18n.t(key, n.params);
  return i18n.t(`errors/${n.code}`, { ...n.params, defaultValue: i18n.t("errors/internal") });
}
