import { useRef } from "react";
import { useTranslation } from "react-i18next";
import type { TorrentState, TorrentSummary } from "./api";
import { formatBytes, formatCount, formatEta, formatPercent, formatSpeed } from "./format";
import { HISTORY } from "./store";

export const FILTERS = ["all", "downloading", "seeding", "paused", "checking", "errors"] as const;
export type Filter = (typeof FILTERS)[number];

export function category(s: TorrentState): Exclude<Filter, "all"> {
  switch (s.kind) {
    case "fetchingMetadata":
    case "downloading":
    case "queued":
      return "downloading";
    case "seeding":
    case "completed":
      return "seeding";
    case "paused":
      return "paused";
    case "checking":
      return "checking";
    case "error":
      return "errors";
  }
}

const TONE: Record<Exclude<Filter, "all">, string> = {
  downloading: "s-down",
  seeding: "s-seed",
  paused: "s-pause",
  checking: "s-check",
  errors: "s-err",
};

export function StateLabel({ state }: { state: TorrentState }) {
  const { t } = useTranslation();
  const text =
    state.kind === "error" ? t(`errors/${state.code}`, { defaultValue: t("state/error") }) : t(`state/${state.kind}`);
  return (
    <span className={`state ${TONE[category(state)]}`} title={text}>
      <span className="state-text">{text}</span>
      {state.kind === "checking" && state.paused && <span className="sub"> · {t("state/pausedHint")}</span>}
    </span>
  );
}

const SEGMENTS = 40;

// shortcut: proportional fill from progressBytes/totalBytes; a real per-piece map needs a backend bitfield command later.
export function PieceStrip({ fraction, active }: { fraction: number; active: boolean }) {
  const have = Math.floor(fraction * SEGMENTS);
  return (
    <span className="strip" aria-hidden="true">
      {Array.from({ length: SEGMENTS }, (_, i) => (
        <i key={i} className={i < have ? "h" : i === have && active ? "n" : undefined} />
      ))}
    </span>
  );
}

export function TorrentTable({
  torrents,
  selectedId,
  onSelect,
  onRemove,
}: {
  torrents: TorrentSummary[];
  selectedId: string | null;
  onSelect: (id: string) => void;
  onRemove: (id: string) => void;
}) {
  const { t, i18n } = useTranslation();
  const lang = i18n.language;
  const body = useRef<HTMLTableSectionElement>(null);
  const focusIndex = Math.max(0, torrents.findIndex((x) => x.id === selectedId));

  function onKey(e: React.KeyboardEvent, i: number) {
    const target =
      e.key === "ArrowDown" ? i + 1 : e.key === "ArrowUp" ? i - 1 : e.key === "Home" ? 0 : e.key === "End" ? torrents.length - 1 : null;
    if (target !== null) {
      e.preventDefault();
      const j = Math.min(Math.max(target, 0), torrents.length - 1);
      onSelect(torrents[j].id);
      (body.current?.rows[j] as HTMLElement | undefined)?.focus();
    } else if (e.key === "Delete") {
      e.preventDefault();
      onRemove(torrents[i].id);
    }
  }

  return (
    <table role="grid" aria-label={t("table/label")} aria-rowcount={torrents.length}>
      <thead>
        <tr>
          <th>{t("table/name")}</th>
          <th>{t("table/progress")}</th>
          <th>{t("table/state")}</th>
          <th className="r" aria-label={t("table/down")}>↓</th>
          <th className="r" aria-label={t("table/up")}>↑</th>
          <th className="r">{t("table/eta")}</th>
          <th className="r">{t("table/peers")}</th>
        </tr>
      </thead>
      <tbody ref={body}>
        {torrents.map((x, i) => {
          const frac = x.totalBytes ? x.progressBytes / x.totalBytes : 0;
          const sel = x.id === selectedId;
          return (
            <tr
              key={x.id}
              className={sel ? "sel" : undefined}
              aria-selected={sel}
              tabIndex={i === focusIndex ? 0 : -1}
              onClick={() => onSelect(x.id)}
              onFocus={() => !sel && onSelect(x.id)}
              onKeyDown={(e) => onKey(e, i)}
            >
              <td>
                <div className="name" title={x.name}>{x.name}</div>
                <div className="sub num">{x.totalBytes ? formatBytes(x.totalBytes, lang) : t("state/fetchingMetadata")}</div>
              </td>
              <td>
                <div className="prog">
                  <PieceStrip fraction={frac} active={x.state.kind === "downloading"} />
                  <span className="pct num">{formatPercent(frac, lang)}</span>
                </div>
              </td>
              <td className="state-cell">
                <StateLabel state={x.state} />
              </td>
              <td className="r num">{x.downBps ? formatSpeed(x.downBps, lang) : "—"}</td>
              <td className="r num">{x.upBps ? formatSpeed(x.upBps, lang) : "—"}</td>
              <td className="r num">{x.etaSecs != null ? formatEta(x.etaSecs, lang) : "—"}</td>
              <td className="r num">{formatCount(x.peers, lang)}</td>
            </tr>
          );
        })}
      </tbody>
    </table>
  );
}

export function Sparkline({ down, up }: { down: number[]; up: number[] }) {
  const max = Math.max(1, ...down, ...up);
  // Right-aligned, so the newest sample is always at the right edge.
  const pts = (a: number[]) =>
    a.map((v, i) => `${180 - ((a.length - 1 - i) / (HISTORY - 1)) * 180},${34 - (v / max) * 32}`).join(" ");
  return (
    <svg className="spark" viewBox="0 0 180 36" preserveAspectRatio="none" aria-hidden="true">
      <polyline fill="none" stroke="var(--info)" strokeWidth="1.5" vectorEffect="non-scaling-stroke" points={pts(down)} />
      <polyline fill="none" stroke="var(--ok)" strokeWidth="1.5" vectorEffect="non-scaling-stroke" points={pts(up)} />
    </svg>
  );
}
