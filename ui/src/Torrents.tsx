// Torrent list (spec §5.2-5.3) and the context menu (§4).
import { useEffect, useLayoutEffect, useRef } from "react";
import { useTranslation } from "react-i18next";
import type { TorrentSummary } from "./api";
import { formatBytes, formatEta, formatPercent, formatRatio, formatSpeed, shortHash } from "./format";
import { badgeOf, fraction, type SortKey } from "./logic";
import { DgBadge, Icon, ProgressBar, StateChip } from "./ui";

export type RowKeyAction = "remove" | "pause" | "resume" | "up" | "down" | "enter" | "menu" | "selectAll";

const COLUMNS: [SortKey, string, string][] = [
  ["q", "c-q r", "table/queue"],
  ["name", "c-name", "table/name"],
  ["progress", "c-prog", "table/progress"],
  ["state", "c-state", "table/state"],
  ["down", "c-down r", "table/down"],
  ["up", "c-up r", "table/up"],
  ["eta", "c-eta r", "table/eta"],
  ["ratio", "c-ratio r", "table/ratio"],
  ["peers", "c-peers r", "table/peers"],
  ["dg", "c-dg", "table/deepguard"],
];
// Short visible header text; the full name is the aria-label.
const SHORT: Partial<Record<SortKey, string>> = { q: "#", down: "↓", up: "↑", eta: "ETA" };

export function TorrentTable({
  rows, sel, focusId, sort, label, defaultDir, onSort, onSelect, onAction, onMenu,
}: {
  rows: TorrentSummary[];
  sel: string[];
  focusId: string | null;
  sort: { key: SortKey; dir: 1 | -1 };
  label: string;
  defaultDir: string;
  onSort: (k: SortKey) => void;
  onSelect: (id: string, mods: { ctrl?: boolean; shift?: boolean; focusOnly?: boolean }) => void;
  onAction: (a: RowKeyAction) => void;
  onMenu: (x: number, y: number, id: string) => void;
}) {
  const { t, i18n } = useTranslation();
  const lang = i18n.language;
  const body = useRef<HTMLTableSectionElement>(null);
  const focusIndex = Math.max(0, rows.findIndex((x) => x.id === focusId));

  function onKey(e: React.KeyboardEvent<HTMLTableRowElement>, i: number) {
    const key = e.key, ctrl = e.ctrlKey || e.metaKey;
    const go = (j: number) => {
      j = Math.min(Math.max(j, 0), rows.length - 1);
      onSelect(rows[j].id, e.shiftKey ? { shift: true } : ctrl ? { focusOnly: true } : {});
      (body.current?.rows[j] as HTMLElement | undefined)?.focus();
    };
    const act = (a: RowKeyAction) => (e.preventDefault(), onAction(a));
    if (e.altKey && key === "ArrowUp") return act("up");
    if (e.altKey && key === "ArrowDown") return act("down");
    if (key === "ArrowDown") return e.preventDefault(), go(i + 1);
    if (key === "ArrowUp") return e.preventDefault(), go(i - 1);
    if (key === "Home") return e.preventDefault(), go(0);
    if (key === "End") return e.preventDefault(), go(rows.length - 1);
    if (key === " ") return e.preventDefault(), onSelect(rows[i].id, { ctrl: true });
    if (key === "Enter") return act("enter");
    if (key === "Delete") return act("remove");
    if (key === "ContextMenu" || (e.shiftKey && key === "F10")) {
      e.preventDefault();
      const r = e.currentTarget.getBoundingClientRect();
      return onMenu(r.left + 160, r.bottom, rows[i].id);
    }
    if (ctrl && key.toLowerCase() === "a") return act("selectAll");
    if (ctrl && key.toLowerCase() === "p") return act("pause");
    if (ctrl && key.toLowerCase() === "r") return act("resume");
  }

  return (
    <table className="list" role="grid" aria-multiselectable="true" aria-label={label} aria-rowcount={rows.length}>
      <thead>
        <tr>
          {COLUMNS.map(([k, cls, key]) => (
            <th
              key={k}
              className={cls}
              aria-sort={sort.key === k ? (sort.dir > 0 ? "ascending" : "descending") : undefined}
            >
              <button type="button" onClick={() => onSort(k)} aria-label={SHORT[k] || k === "dg" ? t(key) : undefined}>
                {k === "dg" ? (
                  <>
                    <Icon name="sh-none" sm />
                    <span className="lbl">DeepGuard</span>
                  </>
                ) : (
                  SHORT[k] ?? t(key)
                )}
                {sort.key === k && (
                  <span className="arrow" aria-hidden="true">
                    {sort.dir > 0 ? "▲" : "▼"}
                  </span>
                )}
              </button>
            </th>
          ))}
        </tr>
      </thead>
      <tbody ref={body}>
        {rows.map((x, i) => {
          const frac = fraction(x);
          const s = sel.includes(x.id);
          const k = x.state.kind;
          return (
            <tr
              key={x.id}
              aria-selected={s}
              tabIndex={i === focusIndex ? 0 : -1}
              onClick={(e) => onSelect(x.id, { ctrl: e.ctrlKey || e.metaKey, shift: e.shiftKey })}
              onContextMenu={(e) => {
                e.preventDefault();
                if (!s) onSelect(x.id, {});
                onMenu(e.clientX, e.clientY, x.id);
              }}
              onKeyDown={(e) => onKey(e, i)}
            >
              <td className="c-q r">
                <span className="qpos">{x.queuePosition + 1}</span>
              </td>
              <td className="c-name">
                <div className="tname ellip" title={x.name}>
                  {x.name}
                </div>
                <div className="tsub">
                  <span className="num">{x.totalBytes ? formatBytes(x.totalBytes, lang) : `magnet · ${shortHash(x.id)}`}</span>
                  {x.savePath !== defaultDir && <span className="ellip">· {x.savePath}</span>}
                </div>
              </td>
              <td className="c-prog">
                <div className="prog">
                  <div className="pct num">
                    <span>{k === "fetchingMetadata" ? "—" : formatPercent(frac, lang)}</span>
                    <span className="dim">
                      {frac < 1 && ["downloading", "paused", "error", "checking"].includes(k)
                        ? formatBytes(x.progressBytes, lang)
                        : ""}
                    </span>
                  </div>
                  <ProgressBar frac={frac} state={x.state} />
                </div>
              </td>
              <td className="c-state">
                <StateChip t={x} />
              </td>
              <td className="c-down r num">{x.downBps ? formatSpeed(x.downBps, lang) : "—"}</td>
              <td className="c-up r num">{x.upBps ? formatSpeed(x.upBps, lang) : "—"}</td>
              <td className="c-eta r num">{x.etaSecs != null ? formatEta(x.etaSecs, lang) : "—"}</td>
              <td className="c-ratio r num">{x.totalBytes ? formatRatio(x.ratio, lang) : "—"}</td>
              <td className="c-peers r num">{x.peers || "—"}</td>
              <td className="c-dg">
                <DgBadge badge={badgeOf(x)} />
              </td>
            </tr>
          );
        })}
      </tbody>
    </table>
  );
}

export type MenuItem =
  | { label: string; icon: string; kb?: string; danger?: boolean; disabled?: boolean; onSelect: () => void }
  | "sep";

/** role=menu at a point: ↑/↓ move, Esc closes, focus returns to the caller via onClose. */
export function ContextMenu({ x, y, items, onClose }: { x: number; y: number; items: MenuItem[]; onClose: () => void }) {
  const ref = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const m = ref.current!;
    const r = m.getBoundingClientRect();
    m.style.left = `${Math.max(8, Math.min(x, innerWidth - r.width - 8))}px`;
    m.style.top = `${Math.max(8, Math.min(y, innerHeight - r.height - 8))}px`;
    m.querySelector<HTMLButtonElement>("button:not(:disabled)")?.focus();
  }, [x, y]);
  useEffect(() => {
    const down = (e: MouseEvent) => !ref.current?.contains(e.target as Node) && onClose();
    document.addEventListener("mousedown", down);
    return () => document.removeEventListener("mousedown", down);
  }, [onClose]);

  function onKey(e: React.KeyboardEvent) {
    const btns = [...ref.current!.querySelectorAll<HTMLButtonElement>("button:not(:disabled)")];
    const i = btns.indexOf(document.activeElement as HTMLButtonElement);
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      onClose();
    } else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      btns[(i + (e.key === "ArrowDown" ? 1 : -1) + btns.length) % btns.length]?.focus();
    } else if (e.key === "Tab") e.preventDefault();
  }

  return (
    <div ref={ref} className="menu" role="menu" onKeyDown={onKey} style={{ left: x, top: y }}>
      {items.map((it, i) =>
        it === "sep" ? (
          <hr key={i} />
        ) : (
          <button
            key={i}
            role="menuitem"
            className={it.danger ? "danger" : undefined}
            disabled={it.disabled}
            onClick={() => {
              onClose();
              it.onSelect();
            }}
          >
            <Icon name={it.icon} /> {it.label}
            {it.kb && <span className="kb">{it.kb}</span>}
          </button>
        ),
      )}
    </div>
  );
}
