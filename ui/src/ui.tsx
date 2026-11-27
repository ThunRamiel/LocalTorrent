// Small shared components (spec §4). Icons are one inline SVG sprite rendered once by App.
import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";
import type { TorrentState, TorrentSummary } from "./api";
import { BADGE_LOOK, type Badge } from "./logic";

const SHIELD = "M8 1.8 13.2 3.6v4.1c0 3.1-2.2 5.4-5.2 6.5-3-1.1-5.2-3.4-5.2-6.5V3.6z";

/** Symbols copied from docs/design/mockup-v2.html. */
export function IconSprite() {
  return (
    <svg width="0" height="0" style={{ position: "absolute" }} aria-hidden="true">
      <symbol id="i-down" viewBox="0 0 16 16"><path d="M8 2.5v10M3.5 8 8 12.5 12.5 8" /></symbol>
      <symbol id="i-up" viewBox="0 0 16 16"><path d="M8 13.5v-10M3.5 8 8 3.5 12.5 8" /></symbol>
      <symbol id="i-check" viewBox="0 0 16 16"><path d="m3 8.5 3.2 3L13 4.5" /></symbol>
      <symbol id="i-clock" viewBox="0 0 16 16"><circle cx="8" cy="8" r="5.5" /><path d="M8 5v3.2l2 1.3" /></symbol>
      <symbol id="i-pause" viewBox="0 0 16 16"><path d="M5.5 3.5v9M10.5 3.5v9" /></symbol>
      <symbol id="i-play" viewBox="0 0 16 16"><path d="M5 3.2v9.6L12.5 8z" /></symbol>
      <symbol id="i-sync" viewBox="0 0 16 16"><path d="M13 7.5A5 5 0 0 0 4 4.8M3 8.5a5 5 0 0 0 9 2.7" /><path d="M4 2v3h3M12 14v-3H9" /></symbol>
      <symbol id="i-dots" viewBox="0 0 16 16"><path d="M3.5 8h.01M8 8h.01M12.5 8h.01" strokeWidth="2.6" /></symbol>
      <symbol id="i-alert" viewBox="0 0 16 16"><path d="M8 2 14.5 13.5h-13z" /><path d="M8 6.5v3M8 11.6h.01" /></symbol>
      <symbol id="i-x" viewBox="0 0 16 16"><path d="m4 4 8 8M12 4l-8 8" /></symbol>
      <symbol id="i-plus" viewBox="0 0 16 16"><path d="M8 3v10M3 8h10" /></symbol>
      <symbol id="i-trash" viewBox="0 0 16 16"><path d="M3 4.5h10M6.5 4.5V3h3v1.5M4.5 4.5l.6 8.5h5.8l.6-8.5" /></symbol>
      <symbol id="i-search" viewBox="0 0 16 16"><circle cx="7" cy="7" r="4.5" /><path d="m10.5 10.5 3 3" /></symbol>
      <symbol id="i-gear" viewBox="0 0 16 16"><circle cx="8" cy="8" r="2.2" /><path d="M8 1.8v1.6M8 12.6v1.6M1.8 8h1.6M12.6 8h1.6M3.6 3.6l1.1 1.1M11.3 11.3l1.1 1.1M3.6 12.4l1.1-1.1M11.3 4.7l1.1-1.1" /></symbol>
      <symbol id="i-list" viewBox="0 0 16 16"><path d="M5.5 4h8M5.5 8h8M5.5 12h8M2.5 4h.01M2.5 8h.01M2.5 12h.01" /></symbol>
      <symbol id="i-stack" viewBox="0 0 16 16"><path d="M2.5 5h11M2.5 8h11M2.5 11h7" /><path d="m12 10 1.5 1.5L12 13" /></symbol>
      <symbol id="i-box" viewBox="0 0 16 16"><path d="M2.5 5 8 2.5 13.5 5v6L8 13.5 2.5 11z" /><path d="M2.5 5 8 7.5 13.5 5M8 7.5v6" /></symbol>
      <symbol id="i-chev" viewBox="0 0 16 16"><path d="m6 3.5 4.5 4.5L6 12.5" /></symbol>
      <symbol id="i-chevup" viewBox="0 0 16 16"><path d="M3.5 10 8 5.5l4.5 4.5" /></symbol>
      <symbol id="i-chevdown" viewBox="0 0 16 16"><path d="M3.5 6 8 10.5 12.5 6" /></symbol>
      <symbol id="i-top" viewBox="0 0 16 16"><path d="M3.5 3h9M4 10 8 6l4 4" /></symbol>
      <symbol id="i-bottom" viewBox="0 0 16 16"><path d="M3.5 13h9M4 6l4 4 4-4" /></symbol>
      <symbol id="i-folder" viewBox="0 0 16 16"><path d="M2 4.5h4l1.3 1.5H14v6.5H2z" /></symbol>
      <symbol id="i-file" viewBox="0 0 16 16"><path d="M4 2h5l3 3v9H4z" /><path d="M9 2v3h3" /></symbol>
      <symbol id="i-link" viewBox="0 0 16 16"><path d="M6.5 9.5 9.5 6.5M7 4.5l1-1a2.8 2.8 0 0 1 4 4l-1 1M9 11.5l-1 1a2.8 2.8 0 0 1-4-4l1-1" /></symbol>
      <symbol id="i-net" viewBox="0 0 16 16"><path d="M8 13.5V9M4.5 13.5h7M5 9h6V3H5z" /></symbol>
      <symbol id="i-lock" viewBox="0 0 16 16"><rect x="3.5" y="7" width="9" height="6.5" rx="1" /><path d="M5.5 7V5a2.5 2.5 0 0 1 5 0v2" /></symbol>
      <symbol id="i-info" viewBox="0 0 16 16"><circle cx="8" cy="8" r="6" /><path d="M8 7.5V11M8 5h.01" /></symbol>
      <symbol id="i-copy" viewBox="0 0 16 16"><rect x="5.5" y="5.5" width="8" height="8" rx="1" /><path d="M10.5 3.5v-1h-8v8h1" /></symbol>
      <symbol id="sh-none" viewBox="0 0 16 16"><path d={SHIELD} /><path d="m5.6 8 1.7 1.7 3.2-3.4" /></symbol>
      <symbol id="sh-sus" viewBox="0 0 16 16"><path d={SHIELD} /><path d="M8 5v3.4M8 10.6h.01" strokeWidth="2" /></symbol>
      <symbol id="sh-mal" viewBox="0 0 16 16"><path d={SHIELD} fill="currentColor" /><path d="m6 6 4 4M10 6l-4 4" stroke="var(--surface)" strokeWidth="1.8" /></symbol>
      <symbol id="sh-part" viewBox="0 0 16 16"><path d={SHIELD} strokeDasharray="2 1.6" /><path d="m5.6 8 1.7 1.7 3.2-3.4" /></symbol>
      <symbol id="sh-ns" viewBox="0 0 16 16"><path d={SHIELD} strokeDasharray="2 1.6" /><path d="M5.5 8h5" /></symbol>
      <symbol id="sh-pend" viewBox="0 0 16 16"><path d={SHIELD} strokeDasharray="2 1.6" /><path d="M8 5.5v2.7l1.6 1" /></symbol>
      <symbol id="sh-scan" viewBox="0 0 16 16"><path d={SHIELD} /><path d="M5 7.5h6M5 9.5h6" /></symbol>
    </svg>
  );
}

export function Icon({ name, sm, className = "" }: { name: string; sm?: boolean; className?: string }) {
  return (
    <svg className={`i${sm ? " sm" : ""} ${className}`} aria-hidden="true">
      <use href={`#${name}`} />
    </svg>
  );
}

export function Brand() {
  return (
    <svg viewBox="0 0 1024 1024" aria-hidden="true">
      <rect width="1024" height="1024" rx="224" fill="#14171c" />
      <g fill="#e9ecef">
        <rect x="452" y="214" width="120" height="100" rx="22" />
        <rect x="452" y="338" width="120" height="100" rx="22" />
        <rect x="164" y="462" width="120" height="100" rx="22" />
        <rect x="452" y="462" width="120" height="100" rx="22" />
        <rect x="740" y="462" width="120" height="100" rx="22" />
        <rect x="308" y="586" width="120" height="100" rx="22" />
        <rect x="452" y="586" width="120" height="100" rx="22" />
        <rect x="596" y="586" width="120" height="100" rx="22" />
      </g>
      <rect x="452" y="710" width="120" height="100" rx="22" fill="#f5a524" />
    </svg>
  );
}

// ---------- State chip and progress bar (spec §2) ----------

const STATE_LOOK: Record<TorrentState["kind"], [icon: string, cls: string, bar: string]> = {
  fetchingMetadata: ["i-dots", "st-meta", "--c-meta"],
  checking: ["i-sync", "st-checking", "--c-check"],
  downloading: ["i-down", "st-downloading", "--c-down"],
  seeding: ["i-up", "st-seeding", "--c-seed"],
  completed: ["i-check", "st-completed outline", "--c-seed"],
  queued: ["i-clock", "st-queued outline", "--c-queue"],
  paused: ["i-pause", "st-paused outline", "--c-pause"],
  error: ["i-alert", "st-error", "--c-err"],
};

export function StateChip({ t: torrent }: { t: Pick<TorrentSummary, "state" | "queuePosition"> }) {
  const { t } = useTranslation();
  const s = torrent.state;
  const [icon, cls] = STATE_LOOK[s.kind];
  const full = s.kind === "error" ? t(`errors/${s.code}`, { defaultValue: t("state/error") }) : t(`state/${s.kind}`);
  const label =
    s.kind === "error"
      ? t(`errorShort/${s.code}`, { defaultValue: t("state/error") })
      : s.kind === "queued"
        ? t("state/queuedAt", { n: torrent.queuePosition + 1 })
        : s.kind === "checking" && s.paused
          ? `${full} · ${t("state/pausedHint")}`
          : full;
  return (
    <span className={`chip ${cls}`} title={full}>
      <Icon name={icon} sm />
      <span>{label}</span>
    </span>
  );
}

export function ProgressBar({ frac, state, large }: { frac: number; state: TorrentState; large?: boolean }) {
  const { t } = useTranslation();
  const meta = state.kind === "fetchingMetadata";
  const hatch = meta || state.kind === "checking";
  return (
    <div
      className={`bar${large ? " lg" : ""}${hatch ? " hatch" : ""}`}
      style={{ "--p": `${meta ? 100 : frac * 100}%`, "--c": `var(${STATE_LOOK[state.kind][2]})` } as React.CSSProperties}
      role="progressbar"
      aria-label={t("table/progress")}
      aria-valuenow={Math.floor(frac * 100)}
      aria-valuemin={0}
      aria-valuemax={100}
    >
      <i />
    </div>
  );
}

// ---------- DeepGuard badge ----------

export function DgBadge({ badge, compact }: { badge: Badge; compact?: boolean }) {
  const { t } = useTranslation();
  const { shield, cls } = BADGE_LOOK[badge];
  const long = t(`dg/${badge}/long`);
  return (
    <span className={`dg ${cls}`} title={`DeepGuard: ${long}`}>
      <Icon name={shield} />
      {!compact && <span className="lbl">{t(`dg/${badge}/short`)}</span>}
      <span className="sr">DeepGuard: {long}</span>
    </span>
  );
}

// ---------- Form controls ----------

export function Toggle({
  checked, onChange, label, hint, disabled,
}: { checked: boolean; onChange: (v: boolean) => void; label: string; hint?: ReactNode; disabled?: boolean }) {
  return (
    <label className={`toggle${disabled ? " disabled" : ""}`}>
      <input type="checkbox" checked={checked} disabled={disabled} onChange={(e) => onChange(e.target.checked)} />
      <span className="sw" aria-hidden="true" />
      <span>
        {label}
        {hint && <small>{hint}</small>}
      </span>
    </label>
  );
}

export function Segmented<V extends string>({
  value, options, onChange, label,
}: { value: V; options: [V, ReactNode][]; onChange: (v: V) => void; label: string }) {
  const i = options.findIndex(([v]) => v === value);
  // Radio group keyboard: arrows move and select.
  const onKey = (e: React.KeyboardEvent<HTMLDivElement>) => {
    const d = e.key === "ArrowRight" || e.key === "ArrowDown" ? 1 : e.key === "ArrowLeft" || e.key === "ArrowUp" ? -1 : 0;
    if (!d) return;
    e.preventDefault();
    const j = (i + d + options.length) % options.length;
    onChange(options[j][0]);
    (e.currentTarget.children[j] as HTMLElement).focus();
  };
  return (
    <div className="seg" role="radiogroup" aria-label={label} onKeyDown={onKey}>
      {options.map(([v, l], j) => (
        <button
          key={v}
          type="button"
          role="radio"
          aria-checked={v === value}
          tabIndex={j === Math.max(i, 0) ? 0 : -1}
          onClick={() => onChange(v)}
        >
          {l}
        </button>
      ))}
    </div>
  );
}

export function Banner({
  level, icon, children, actions, onDismiss,
}: { level: "err" | "warn" | "info"; icon: string; children: ReactNode; actions?: ReactNode; onDismiss?: () => void }) {
  const { t } = useTranslation();
  return (
    <div className={`banner ${level}`} role={level === "err" ? "alert" : "status"}>
      <Icon name={icon} />
      <p>{children}</p>
      {actions}
      {onDismiss && (
        <button className="btn ghost icon sm" onClick={onDismiss} aria-label={t("common/dismiss")} title={t("common/dismiss")}>
          <Icon name="i-x" sm />
        </button>
      )}
    </div>
  );
}
