// Right-hand drawer (spec §6): shown only while something is selected.
import { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import * as api from "./api";
import type {
  FileReport, Finding, LayerStatus, PeerInfo, QuarantineEntry, Settings, TorrentDetails, TorrentSecurity, TorrentSummary,
  UiError, Verdict,
} from "./api";
import { ErrorText } from "./Dialogs";
import { formatBytes, formatCount, formatDate, formatEta, formatPercent, formatRatio, formatSpeed } from "./format";
import {
  anyPartial, badgeOf, filePartial, type Badge, draftChanged, draftIndices, fraction, isComplete, isLastSelected, isSameFile, needsAttention,
  quarantinedIndices, selectedCount, toggleAll, toggleFile,
} from "./logic";
import { DgBadge, Icon, ProgressBar, StateChip } from "./ui";

export const TABS = ["overview", "files", "peers", "security", "options"] as const;
export type Tab = (typeof TABS)[number];
const POLL_MS = 2000;

/** Polls `fetch` for the selected torrent while mounted; details and peers have no events. */
function usePoll<T>(id: string, fetch: (id: string) => Promise<T>) {
  const [data, setData] = useState<T | null>(null);
  const [error, setError] = useState<UiError | null>(null);
  const [nonce, setNonce] = useState(0);
  useEffect(() => {
    let live = true;
    const load = () =>
      fetch(id).then(
        (d) => live && (setData(d), setError(null)),
        (e) => live && setError(api.asUiError(e)),
      );
    load();
    const timer = setInterval(load, POLL_MS);
    return () => {
      live = false;
      clearInterval(timer);
    };
  }, [id, fetch, nonce]);
  const refresh = useCallback(() => setNonce((n) => n + 1), []);
  return { data, error, refresh };
}

export interface DrawerCtx {
  settings: Settings | null;
  quarantine: QuarantineEntry[];
  security: { id: string; seq: number } | null;
  /** Active downloads now, for the "waiting for a slot" hint. */
  activeDownloads: number;
  toast: (msg: string) => void;
  onResume: () => void;
  onPause: () => void;
  onRemove: () => void;
  onMove: (dir: "up" | "down") => void;
  onMenu: (x: number, y: number) => void;
  onCopy: (id: string) => void;
  onRescan: (id: string) => void;
  onOpenQuarantine: () => void;
  onClose: () => void;
}

export function Drawer({
  torrents, tab, setTab, ctx,
}: { torrents: TorrentSummary[]; tab: Tab; setTab: (t: Tab) => void; ctx: DrawerCtx }) {
  const { t } = useTranslation();
  if (torrents.length > 1) return <Multi torrents={torrents} ctx={ctx} />;
  const x = torrents[0];
  const k = x.state.kind;
  const badge = badgeOf(x);

  function onKey(e: React.KeyboardEvent) {
    const i = TABS.indexOf(tab);
    const next = e.key === "ArrowRight" ? i + 1 : e.key === "ArrowLeft" ? i - 1 : null;
    if (next === null) return;
    const n = TABS[(next + TABS.length) % TABS.length];
    setTab(n);
    document.getElementById(`tab-${n}`)?.focus();
  }

  return (
    <>
      <div className="dhead">
        <div className="row1">
          <h2 id="dtitle">{x.name}</h2>
          <button className="btn ghost icon" onClick={ctx.onClose} aria-label={t("details/close")} title={t("details/close")}>
            <Icon name="i-x" />
          </button>
        </div>
        <div className="row2">
          <StateChip t={x} />
          <DgBadge badge={badge} />
          <span className="spacer" />
          {k === "paused" || k === "error" || k === "queued" ? (
            <button className="btn sm" onClick={ctx.onResume}>
              <Icon name="i-play" sm /> {t("actions/resume")}
            </button>
          ) : (
            <button className="btn sm" onClick={ctx.onPause} disabled={k === "completed"}>
              <Icon name="i-pause" sm /> {t("actions/pause")}
            </button>
          )}
          <button
            className="btn sm icon"
            aria-label={t("actions/more")}
            title={t("actions/more")}
            aria-haspopup="menu"
            onClick={(e) => {
              const r = e.currentTarget.getBoundingClientRect();
              ctx.onMenu(r.left - 200, r.bottom + 4);
            }}
          >
            <Icon name="i-dots" sm />
          </button>
        </div>
      </div>
      <div className="tabs" role="tablist" aria-labelledby="dtitle" onKeyDown={onKey}>
        {TABS.map((n) => (
          <button
            key={n}
            id={`tab-${n}`}
            role="tab"
            className="tab"
            aria-selected={tab === n}
            aria-controls="pane"
            tabIndex={tab === n ? 0 : -1}
            onClick={() => setTab(n)}
          >
            {t(`details/${n}`)}
            {n === "security" && needsAttention(badge) && (
              <span
                className="dot"
                style={{ "--c": `var(${badge === "malicious" ? "--c-err" : badge === "notScanned" ? "--fg-3" : "--c-warn"})` } as React.CSSProperties}
                aria-hidden="true"
              />
            )}
          </button>
        ))}
      </div>
      <Pane key={x.id} torrent={x} tab={tab} ctx={ctx} />
    </>
  );
}

function Pane({ torrent, tab, ctx }: { torrent: TorrentSummary; tab: Tab; ctx: DrawerCtx }) {
  const details = usePoll(torrent.id, api.torrentDetails);
  return (
    <div className="pane" id="pane" role="tabpanel" aria-labelledby={`tab-${tab}`}>
      {details.error && <ErrorText error={details.error} />}
      {tab === "overview" ? (
        <Overview torrent={torrent} d={details.data} ctx={ctx} />
      ) : tab === "files" ? (
        <Files torrent={torrent} d={details.data} refresh={details.refresh} ctx={ctx} />
      ) : tab === "peers" ? (
        <Peers torrent={torrent} />
      ) : tab === "security" ? (
        <Security torrent={torrent} d={details.data} refresh={details.refresh} ctx={ctx} />
      ) : (
        <Options torrent={torrent} d={details.data} ctx={ctx} />
      )}
    </div>
  );
}

function Multi({ torrents, ctx }: { torrents: TorrentSummary[]; ctx: DrawerCtx }) {
  const { t, i18n } = useTranslation();
  const lang = i18n.language;
  const sum = (f: (x: TorrentSummary) => number) => torrents.reduce((a, x) => a + f(x), 0);
  return (
    <>
      <div className="dhead">
        <div className="row1">
          <h2 id="dtitle">{t("details/multiTitle", { n: torrents.length })}</h2>
          <button className="btn ghost icon" onClick={ctx.onClose} aria-label={t("details/close")} title={t("details/close")}>
            <Icon name="i-x" />
          </button>
        </div>
      </div>
      <div className="pane multi">
        <div className="stats">
          <div className="stat">
            <span className="k">{t("details/totalSize")}</span>
            <span className="v num">{formatBytes(sum((x) => x.totalBytes), lang)}</span>
          </div>
          <div className="stat">
            <span className="k">{t("details/speedNow")}</span>
            <span className="v num">
              {formatSpeed(sum((x) => x.downBps), lang)} <small>/ {formatSpeed(sum((x) => x.upBps), lang)}</small>
            </span>
          </div>
        </div>
        <div className="card">
          <div className="acts">
            <button className="btn" onClick={ctx.onResume}>
              <Icon name="i-play" /> {t("details/resumeAll")}
            </button>
            <button className="btn" onClick={ctx.onPause}>
              <Icon name="i-pause" /> {t("details/pauseAll")}
            </button>
            <button className="btn" onClick={ctx.onRemove}>
              <Icon name="i-trash" /> {t("actions/removeDots")}
            </button>
          </div>
          <p className="hint">{t("details/bulkHint")}</p>
        </div>
      </div>
    </>
  );
}

// ---------- Overview ----------

function Overview({ torrent: x, d, ctx }: { torrent: TorrentSummary; d: TorrentDetails | null; ctx: DrawerCtx }) {
  const { t, i18n } = useTranslation();
  const lang = i18n.language;
  const frac = fraction(x);
  const k = x.state.kind;
  const s = ctx.settings;
  const goalRatio = d?.options.seedRatio ?? s?.seeding.ratio ?? null;
  const goalMin = d?.options.seedMinutes ?? s?.seeding.minutes ?? null;
  const maxDl = s?.queue.maxActiveDownloads ?? 0;
  const context =
    k === "downloading" && x.etaSecs != null
      ? t("details/etaAt", { eta: formatEta(x.etaSecs, lang), speed: formatSpeed(x.downBps, lang) })
      : k === "checking"
        ? t("details/checkingHint")
        : k === "queued"
          ? maxDl
            ? t("details/queuedHint", { n: ctx.activeDownloads, max: maxDl })
            : t("details/queuedHintNoMax")
          : k === "completed"
            ? t("details/completedHint")
            : "";
  return (
    <>
      {x.state.kind === "error" && (
        <div className="card err" role="alert">
          <div className="t">
            <Icon name="i-alert" /> {t(`errorShort/${x.state.code}`, { defaultValue: t("state/error") })}
          </div>
          <p>{t(`errors/${x.state.code}`, { path: x.savePath, defaultValue: t("errors/internal") })}</p>
          <div className="acts">
            <button className="btn sm" onClick={ctx.onResume}>
              {t("details/retry")}
            </button>
          </div>
          <details className="tech">
            <summary>{t("common/technicalDetails")}</summary>
            <code>
              {x.state.code}
              {d?.errorDetail ? `\n${d.errorDetail}` : ""}
            </code>
          </details>
        </div>
      )}
      {k === "fetchingMetadata" && (
        <div className="card">
          <div className="t">
            <Icon name="i-dots" /> {t("details/metaTitle")}
          </div>
          <p className="hint">{t("details/metaHint", { n: x.peers })}</p>
        </div>
      )}
      <div className="hero">
        <div className="big">
          {k === "fetchingMetadata" ? "—" : formatPercent(frac, lang)}{" "}
          <small className="num">
            {x.totalBytes
              ? t("details/ofSize", { done: formatBytes(x.progressBytes, lang), total: formatBytes(x.totalBytes, lang) })
              : ""}
          </small>
        </div>
        <ProgressBar frac={frac} state={x.state} large />
        {context && <div className="hint">{context}</div>}
      </div>
      <div className="stats">
        <div className="stat">
          <span className="k">{t("details/ratio")}</span>
          <span className="v num">
            {formatRatio(x.ratio, lang)}{" "}
            {goalRatio != null && (
              <small>
                {t("details/goal", { v: formatRatio(goalRatio, lang, 1) })}
                {d && d.options.seedRatio == null ? ` ${t("details/global")}` : ""}
              </small>
            )}
          </span>
          {goalRatio ? (
            <div className="goal" aria-hidden="true">
              <i style={{ width: `${Math.min(100, (x.ratio / goalRatio) * 100)}%` }} />
            </div>
          ) : null}
        </div>
        <div className="stat">
          <span className="k">{t("details/seedTime")}</span>
          <span className="v num">
            {d?.seedingSecs ? formatEta(d.seedingSecs, lang) : "—"}{" "}
            {goalMin != null && <small>/ {formatEta(goalMin * 60, lang)}</small>}
          </span>
          {goalMin && d?.seedingSecs ? (
            <div className="goal" aria-hidden="true">
              <i style={{ width: `${Math.min(100, (d.seedingSecs / 60 / goalMin) * 100)}%` }} />
            </div>
          ) : null}
        </div>
        <div className="stat">
          <span className="k">{t("details/downloadedTotal")}</span>
          <span className="v num">{d ? formatBytes(d.downloadedTotal, lang) : "—"}</span>
        </div>
        <div className="stat">
          <span className="k">{t("details/uploadedTotal")}</span>
          <span className="v num">{d ? formatBytes(d.uploadedTotal, lang) : "—"}</span>
        </div>
        <div className="stat">
          <span className="k">↓ {t("details/downSpeed")}</span>
          <span className="v num">{x.downBps ? formatSpeed(x.downBps, lang) : "—"}</span>
        </div>
        <div className="stat">
          <span className="k">↑ {t("details/upSpeed")}</span>
          <span className="v num">{x.upBps ? formatSpeed(x.upBps, lang) : "—"}</span>
        </div>
      </div>
      <dl className="kv">
        <dt>{t("details/savePath")}</dt>
        <dd className="mono">{x.savePath}</dd>
        <dt>{t("details/peers")}</dt>
        <dd className="num">{x.peers || "—"}</dd>
        <dt>{t("details/queuePosition")}</dt>
        <dd className="num">
          {x.queuePosition + 1}{" "}
          <button className="btn ghost icon sm" onClick={() => ctx.onMove("up")} aria-label={t("actions/up")} title={t("actions/up")}>
            <Icon name="i-chevup" sm />
          </button>
          <button className="btn ghost icon sm" onClick={() => ctx.onMove("down")} aria-label={t("actions/down")} title={t("actions/down")}>
            <Icon name="i-chevdown" sm />
          </button>
        </dd>
        <dt>{t("details/hashFailed")}</dt>
        <dd className="num">{d ? formatCount(d.hashFailedPieces, lang) : "—"}</dd>
        <dt>{t("details/infoHash")}</dt>
        <dd className="mono">
          {x.id}{" "}
          <button className="btn ghost icon sm" onClick={() => ctx.onCopy(x.id)} aria-label={t("actions/copyHash")} title={t("actions/copyHash")}>
            <Icon name="i-copy" sm />
          </button>
        </dd>
      </dl>
    </>
  );
}

// ---------- Files ----------

function Files({
  torrent, d, refresh, ctx,
}: { torrent: TorrentSummary; d: TorrentDetails | null; refresh: () => void; ctx: DrawerCtx }) {
  const { t, i18n } = useTranslation();
  const lang = i18n.language;
  const [draft, setDraft] = useState<boolean[] | null>(null);
  const [error, setError] = useState<UiError | null>(null);
  const [busy, setBusy] = useState(false);
  const files = d?.files ?? null;
  // A changed file list (metadata just arrived) invalidates the draft.
  useEffect(() => setDraft(null), [files?.length]);

  if (!d) return <p className="hint">{t("common/loading")}</p>;
  if (!files) return <div className="empty compact"><p>{t("details/noMetadata")}</p></div>;
  if (!files.length) return <div className="empty compact"><p>{t("details/noFiles")}</p></div>;

  const quarantined = quarantinedIndices(ctx.quarantine, torrent.id, files);
  const locked = files.map((f) => quarantined.has(f.index));
  const cur = draft ?? files.map((f) => f.selected);
  const n = selectedCount(cur);
  const bytes = files.reduce((a, f, i) => a + (cur[i] ? f.lengthBytes : 0), 0);
  const unlocked = cur.filter((_, i) => !locked[i]);
  const all = unlocked.every(Boolean);
  const some = unlocked.some(Boolean);
  const changed = draftChanged(files, cur);

  async function apply() {
    setBusy(true);
    try {
      await api.setFileSelection(torrent.id, draftIndices(files!, cur));
      setDraft(null);
      setError(null);
      refresh();
      ctx.toast(t("files/saved"));
    } catch (e) {
      setError(api.asUiError(e)); // the draft stays
    } finally {
      setBusy(false);
    }
  }

  return (
    <>
      <div className="filesum">
        <label className="check">
          <input
            type="checkbox"
            checked={all}
            ref={(el) => {
              if (el) el.indeterminate = !all && some;
            }}
            onChange={(e) => setDraft(toggleAll(cur, locked, e.target.checked))}
            aria-label={t("files/selectAll")}
          />{" "}
          {t("files/all")}
        </label>
        <span className="spacer" />
        <span className="num">{t("files/summary", { n, m: files.length, size: formatBytes(bytes, lang) })}</span>
      </div>
      <div className="files" role="group" aria-label={t("files/label")}>
        <div className="frow head">
          <span />
          <span>{t("files/file")}</span>
          <span className="r">{t("files/size")}</span>
          <span className="r">{t("files/progress")}</span>
        </div>
        {files.map((f, i) => {
          const parts = f.path.split("/");
          const base = parts.pop();
          const dir = parts.length ? parts.join("/") + "/" : "";
          const last = isLastSelected(cur, i);
          return (
            <div key={f.index} className={`frow${cur[i] ? "" : " off"}`}>
              <input
                type="checkbox"
                checked={cur[i]}
                disabled={last || locked[i]}
                title={last ? t("files/lastTitle") : locked[i] ? t("files/quarantinedTitle") : undefined}
                aria-label={t("files/download", { path: f.path })}
                onChange={(e) => setDraft(toggleFile(cur, locked, i, e.target.checked))}
              />
              <div className="path">
                <div className="ellip" title={f.path}>
                  <span className="dir">{dir}</span>
                  {base}
                </div>
                {locked[i] && (
                  <span className="tag">
                    <Icon name="i-lock" sm /> {t("files/quarantined")}
                  </span>
                )}
              </div>
              <span className="r num">{formatBytes(f.lengthBytes, lang)}</span>
              <span className="r num">
                {cur[i] || f.progressBytes ? formatPercent(f.lengthBytes ? f.progressBytes / f.lengthBytes : 1, lang) : "—"}
              </span>
            </div>
          );
        })}
      </div>
      {n === 1 && (
        <p className="hint">
          <Icon name="i-info" sm /> {t("files/lastHint")}
        </p>
      )}
      {(changed || error) && (
        <div className="applybar" role="status">
          <p>{t("files/changed")}</p>
          <button className="btn sm" onClick={() => (setDraft(null), setError(null))} disabled={busy}>
            {t("files/undo")}
          </button>
          <button className="btn primary sm" onClick={apply} disabled={busy || !changed}>
            {t("files/apply")}
          </button>
        </div>
      )}
      {error && <ErrorText error={error} />}
    </>
  );
}

// ---------- Peers ----------

function Peers({ torrent }: { torrent: TorrentSummary }) {
  const { t, i18n } = useTranslation();
  const lang = i18n.language;
  const { data, error } = usePoll<PeerInfo[]>(torrent.id, api.torrentPeers);
  if (error) return <ErrorText error={error} />;
  if (!data) return <p className="hint">{t("common/loading")}</p>;
  const k = torrent.state.kind;
  if (!data.length)
    return (
      <div className="empty compact">
        <p>{t(k === "paused" || k === "completed" || k === "queued" || k === "error" ? "peers/inactive" : "peers/none")}</p>
      </div>
    );
  const rows = [...data].sort((a, b) => b.downloadedBytes + b.uploadedBytes - a.downloadedBytes - a.uploadedBytes).slice(0, 50);
  return (
    <>
      <p className="hint">
        {t("peers/hint", { n: data.length })}
        {data.length > rows.length ? ` ${t("peers/shown", { n: rows.length })}` : ""}
      </p>
      <table className="simple">
        <thead>
          <tr>
            <th>{t("peers/address")}</th>
            <th>{t("peers/client")}</th>
            <th>{t("peers/connection")}</th>
            <th className="r">{t("peers/received")}</th>
            <th className="r">{t("peers/sent")}</th>
          </tr>
        </thead>
        <tbody>
          {rows.map((p) => (
            <tr key={p.addr}>
              <td className="mono">{p.addr}</td>
              <td>{p.client ?? <span className="dim">{t("peers/unknown")}</span>}</td>
              <td>{p.connection === "utp" ? "uTP" : (p.connection?.toUpperCase() ?? "—")}</td>
              <td className="r num">{formatBytes(p.downloadedBytes, lang)}</td>
              <td className="r num">{formatBytes(p.uploadedBytes, lang)}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </>
  );
}

// ---------- Security ----------

const VERDICT_LOOK: Record<string, [shield: string, color: string]> = {
  noFindings: ["sh-none", "--c-seed"],
  noFindingsPartial: ["sh-part", "--fg-2"],
  low: ["sh-sus", "--c-warn"],
  suspicious: ["sh-sus", "--c-warn"],
  malicious: ["sh-mal", "--c-err"],
  notScanned: ["sh-ns", "--fg-3"],
  scanning: ["sh-scan", "--c-check"],
  pending: ["sh-pend", "--fg-3"],
  unscanned: ["sh-pend", "--fg-3"],
};

function VerdictCard({ kind, body }: { kind: string; body: string }) {
  const { t } = useTranslation();
  const [shield, color] = VERDICT_LOOK[kind];
  return (
    <div className="verdict" style={{ "--c": `var(${color})` } as React.CSSProperties} role="status">
      <Icon name={shield} />
      <div>
        <h3>{t(`verdict/${kind}/title`)}</h3>
        <p>{body}</p>
      </div>
    </div>
  );
}

function Security({
  torrent, d, refresh, ctx,
}: { torrent: TorrentSummary; d: TorrentDetails | null; refresh: () => void; ctx: DrawerCtx }) {
  const { t, i18n } = useTranslation();
  const lang = i18n.language;
  const [sec, setSec] = useState<TorrentSecurity | null>(null);
  const [error, setError] = useState<UiError | null>(null);
  const evSeq = ctx.security?.id === torrent.id ? ctx.security.seq : 0;

  useEffect(() => {
    let live = true;
    api.securityReport(torrent.id).then(
      (s) => live && (setSec(s), setError(null)),
      (e) => live && setError(api.asUiError(e)),
    );
    return () => {
      live = false;
    };
  }, [torrent.id, evSeq, torrent.scanning]);

  const dgOn = ctx.settings?.deepguard.enabled ?? true;
  const complete = isComplete(torrent);
  const scanning = torrent.scanning || !!sec?.scanning;
  const rescanBtn = (
    <button
      className="btn sm"
      onClick={() => ctx.onRescan(torrent.id)}
      disabled={!complete || scanning || !dgOn}
      title={!dgOn ? t("sec/dgOff") : !complete ? t("sec/notComplete") : undefined}
    >
      <Icon name="i-sync" sm /> {t("actions/rescan")}
    </button>
  );

  if (error) return <ErrorText error={error} />;
  if (!sec) return <p className="hint">{t("common/loading")}</p>;
  const r = sec.report;
  const engines = <Engines info={r?.engines ?? null} />;

  if (!r) {
    const kind = scanning ? "scanning" : complete ? "unscanned" : "pending";
    return (
      <>
        <VerdictCard kind={kind} body={t(`verdict/${kind}/body`)} />
        {complete && <div className="inline">{rescanBtn}</div>}
        {engines}
      </>
    );
  }

  const count = (k: Verdict["kind"]) => r.files.filter((f) => f.verdict.kind === k).length;
  // "No known threats" from an incomplete scan must say so (flag or any layer that did not fully run).
  const shown = r.verdict.kind === "noFindings" && (anyPartial(sec, r, r.verdict) || r.files.some(filePartial))
    ? "noFindingsPartial"
    : r.verdict.kind;
  const body =
    r.verdict.kind === "notScanned"
      ? `${t("verdict/notScanned/body", { n: count("notScanned") })} ${t(`reason/${r.verdict.reason}`)}`
      : t(`verdict/${shown}/body`, { n: count(r.verdict.kind) });

  async function deselect(index: number) {
    const sel = d!.files!.filter((f) => f.selected && f.index !== index).map((f) => f.index);
    try {
      await api.setFileSelection(torrent.id, sel);
      refresh();
      ctx.toast(t("sec/deselected"));
    } catch (e) {
      setError(api.asUiError(e));
    }
  }

  return (
    <>
      <VerdictCard kind={shown} body={body} />
      <div className="inline">
        {rescanBtn}
        {r.verdict.kind === "malicious" && (
          <button className="btn sm" onClick={ctx.onOpenQuarantine}>
            <Icon name="i-box" sm /> {t("sec/openQuarantine")}
          </button>
        )}
        {scanning ? (
          <span className="hint">{t("verdict/scanning/title")}</span>
        ) : (
          r.scannedAt != null && <span className="hint">{t("sec/scannedAt", { date: formatDate(r.scannedAt, lang) })}</span>
        )}
      </div>
      <div>
        {r.files.map((f, i) => {
          const entry = d?.files?.find((e) => isSameFile(f.path, e.path));
          const lastSel = !!d?.files && d.files.filter((e) => e.selected).length <= 1;
          return (
            <FileScan
              key={f.path}
              f={f}
              av={r.engines.antivirus}
              open={f.verdict.kind !== "noFindings" || filePartial(f) || (i === 0 && shown === "noFindings")}
              onDeselect={
                f.verdict.kind === "suspicious" && entry?.selected ? () => deselect(entry.index) : undefined
              }
              deselectDisabled={lastSel}
            />
          );
        })}
      </div>
      {engines}
    </>
  );
}

const ARCHIVES = ["zip", "rar", "sevenZip"];

function FileScan({
  f, av, open, onDeselect, deselectDisabled,
}: { f: FileReport; av: string | null; open: boolean; onDeselect?: () => void; deselectDisabled: boolean }) {
  const { t } = useTranslation();
  const name = f.path.split(/[\\/]/).pop() ?? f.path;
  const own = (layer: Finding["layer"]) => f.findings.filter((x) => x.layer === layer && !x.location);
  const inArchive = f.findings.filter((x) => x.location);
  const isArchive = ARCHIVES.includes(f.detectedType ?? "");
  const badge: Badge = f.verdict.kind === "noFindings" && filePartial(f) ? "noFindingsPartial" : f.verdict.kind;
  return (
    <details className="fscan" open={open}>
      <summary>
        <Icon name="i-chev" className="chev" />
        <span className="ellip" title={f.path}>
          {name}
        </span>
        <DgBadge badge={badge} />
      </summary>
      <div className="layers">
        <Layer name={t("sec/type")} st={f.detectedType ? "ok" : "no"}>
          {f.detectedType ? t(`fileKind/${f.detectedType}`, { defaultValue: f.detectedType }) : t("sec/typeUnknown")}
        </Layer>
        <LayerRow name={t("sec/heuristics")} status={f.heuristics} findings={own("heuristics")} />
        {isArchive || inArchive.length ? (
          <LayerRow name={t("sec/archives")} status={{ status: "scanned" }} findings={inArchive} />
        ) : (
          <Layer name={t("sec/archives")} st="no">
            {t("sec/notArchive")}
          </Layer>
        )}
        <LayerRow name="YARA" status={f.yara} findings={own("yara")} />
        <LayerRow name={t("sec/antivirus")} status={f.antivirus} findings={own("antivirus")} engine={av ?? t("sec/noAv")} />
        {f.sha256 && (
          <Layer name="SHA-256" st={null}>
            <span className="mono" style={{ overflowWrap: "anywhere" }}>
              {f.sha256}
            </span>
          </Layer>
        )}
        {onDeselect && (
          <Layer name={t("sec/decision")} st={null}>
            <button
              className="btn sm"
              onClick={onDeselect}
              disabled={deselectDisabled}
              title={deselectDisabled ? t("files/lastTitle") : undefined}
            >
              {t("sec/deselect")}
            </button>
          </Layer>
        )}
      </div>
    </details>
  );
}

const ST_ICON = { ok: "i-check", part: "i-alert", no: "i-x", hit: "i-alert" } as const;

function Layer({ name, st, children }: { name: string; st: keyof typeof ST_ICON | null; children: React.ReactNode }) {
  return (
    <div className="layer">
      <span className="ln">{name}</span>
      <span className={st ?? undefined}>{st && <Icon name={ST_ICON[st]} sm />}</span>
      <div>{children}</div>
    </div>
  );
}

function LayerRow({
  name, status, findings, engine,
}: { name: string; status: LayerStatus; findings: Finding[]; engine?: string }) {
  const { t } = useTranslation();
  const prefix = engine ? `${engine}: ` : "";
  // Red only for high-severity findings; lower ones use the warning color.
  const st = findings.length ? (findings.some((x) => x.severity === "high") ? "hit" : "part") : status.status === "scanned" ? "ok" : status.status === "partial" ? "part" : "no";
  const text =
    findings.length
      ? `${prefix}${t("sec/found", { n: findings.length })}`
      : status.status === "scanned"
        ? `${prefix}${t("sec/nothing")}`
        : status.status === "partial"
          ? `${prefix}${t("sec/partial")}: ${status.note}`
          : `${prefix}${t("sec/notScanned")}: ${t(`reason/${status.reason}`)}`;
  return (
    <Layer name={name} st={st}>
      <span>{text}</span>
      {status.status === "notScanned" && status.detail && <div className="hint">{status.detail}</div>}
      {findings.map((x, i) => (
        <div key={i} className="finding" style={{ "--c": `var(${x.severity === "high" ? "--c-err" : "--c-warn"})` } as React.CSSProperties}>
          <div>
            {x.description}
            {x.location ? <span className="hint"> · {x.location}</span> : null}
          </div>
          <span className="id">{x.id}</span>
        </div>
      ))}
    </Layer>
  );
}

function Engines({ info }: { info: { antivirus: string | null; yaraX: string; rules: string } | null }) {
  const { t } = useTranslation();
  return (
    <div className="engines">
      {info && (
        <span>
          {t("sec/engines")}: <b>{info.antivirus ?? t("sec/noAv")}</b> · <b>yara-x {info.yaraX}</b> · <b>{info.rules}</b>
        </span>
      )}
      <span>{t("sec/neverRun")}</span>
    </div>
  );
}

// ---------- Options ----------

function Options({ torrent, d, ctx }: { torrent: TorrentSummary; d: TorrentDetails | null; ctx: DrawerCtx }) {
  const { t, i18n } = useTranslation();
  const lang = i18n.language;
  const [draft, setDraft] = useState<{ custom: boolean; ratio: string; minutes: string } | null>(null);
  const [error, setError] = useState<UiError | null>(null);
  const [busy, setBusy] = useState(false);
  if (!d) return <p className="hint">{t("common/loading")}</p>;
  const o = d.options;
  const g = ctx.settings?.seeding;
  const cur = draft ?? {
    custom: o.seedRatio != null || o.seedMinutes != null,
    ratio: o.seedRatio != null ? String(o.seedRatio) : "",
    minutes: o.seedMinutes != null ? String(o.seedMinutes) : "",
  };
  const ratioNum = cur.ratio.trim() === "" ? null : Number(cur.ratio);
  const minNum = cur.minutes.trim() === "" ? null : Number(cur.minutes);
  // Client hints only; the backend validates for real.
  const ratioBad = ratioNum != null && !(Number.isFinite(ratioNum) && ratioNum >= 0);
  const minBad = minNum != null && !(Number.isInteger(minNum) && minNum >= 1);
  const globalText = !g
    ? ""
    : g.ratio != null && g.minutes != null
      ? t("options/globalBoth", { ratio: formatRatio(g.ratio, lang, 1), time: formatEta(g.minutes * 60, lang) })
      : g.ratio != null
        ? t("options/globalRatio", { ratio: formatRatio(g.ratio, lang, 1) })
        : g.minutes != null
          ? t("options/globalTime", { time: formatEta(g.minutes * 60, lang) })
          : t("options/globalNone");

  async function save() {
    setBusy(true);
    try {
      await api.setTorrentOptions(
        torrent.id,
        cur.custom ? { seedRatio: ratioNum, seedMinutes: minNum } : { seedRatio: null, seedMinutes: null },
      );
      setError(null);
      setDraft(null);
      ctx.toast(t("options/saved"));
    } catch (e) {
      setError(api.asUiError(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <>
      <fieldset className="card">
        <legend className="cap">{t("options/goal")}</legend>
        <label className="check">
          <input type="radio" name="sg" checked={!cur.custom} onChange={() => setDraft({ ...cur, custom: false })} />
          <span>
            {t("options/global")}
            <small>{globalText}</small>
          </span>
        </label>
        <label className="check">
          <input type="radio" name="sg" checked={cur.custom} onChange={() => setDraft({ ...cur, custom: true })} />
          <span>{t("options/custom")}</span>
        </label>
        <div className="inline indent">
          <label className="field">
            <span className="lab">{t("options/ratio")}</span>
            <input
              className="input w-num num"
              type="number"
              min={0}
              step={0.1}
              value={cur.ratio}
              disabled={!cur.custom}
              aria-invalid={ratioBad || undefined}
              onChange={(e) => setDraft({ ...cur, ratio: e.target.value })}
            />
          </label>
          <label className="field">
            <span className="lab">{t("options/minutes")}</span>
            <input
              className="input w-num num"
              type="number"
              min={1}
              step={10}
              value={cur.minutes}
              disabled={!cur.custom}
              aria-invalid={minBad || undefined}
              onChange={(e) => setDraft({ ...cur, minutes: e.target.value })}
            />
          </label>
        </div>
        <p className="hint">{t("options/hint")}</p>
        {error && <ErrorText error={error} />}
        <div className="acts">
          <button className="btn primary sm" onClick={save} disabled={busy || !draft || (cur.custom && (ratioBad || minBad))}>
            {t("common/save")}
          </button>
        </div>
      </fieldset>
      <div className="card">
        <div className="t">{t("options/removal")}</div>
        <div className="acts">
          <button className="btn sm" onClick={ctx.onRemove}>
            <Icon name="i-trash" sm /> {t("options/removeFromList")}
          </button>
        </div>
        <p className="hint">{t("options/removeHint")}</p>
      </div>
    </>
  );
}
