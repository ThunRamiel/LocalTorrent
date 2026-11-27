import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import * as api from "./api";
import type { EngineInfo, NetworkStatus, QuarantineEntry, Settings, SettingsPatch, UiError } from "./api";
import { Drawer, type Tab } from "./Details";
import { AddDialog, RemoveDialog, RestoreDialog, looksLikeMagnet, type AddRequest } from "./Dialogs";
import { formatBytes, formatSpeed } from "./format";
import { resolveLanguage } from "./i18n";
import {
  FILTERS, clickSelect, isComplete, matchesFilter, noticeText, queueMoves, sortTorrents, type Filter, type QueueMove,
  type SortKey,
} from "./logic";
import { QuarantineView, QueueView, SettingsView, type Section } from "./Pages";
import { useEngine } from "./store";
import { ContextMenu, TorrentTable, type MenuItem, type RowKeyAction } from "./Torrents";
import { Banner, Brand, Icon, IconSprite } from "./ui";

type View = "torrents" | "queue" | "quarantine" | "settings";
type Modal =
  | { kind: "add"; file?: File; magnet?: string }
  | { kind: "remove"; ids: string[] }
  | { kind: "restore"; entry: QuarantineEntry }
  | null;
interface ActionError {
  key: number;
  name?: string;
  error: UiError;
}

const FILTER_ICON: Record<Filter, string> = {
  all: "i-list", downloading: "i-down", seeding: "i-up", queued: "i-clock", completed: "i-check", paused: "i-pause",
  errors: "i-alert", security: "sh-sus",
};
const MAX_BANNERS = 3;

function applySettings(s: Settings, changeLanguage: (l: string) => unknown) {
  const lang = resolveLanguage(s.language);
  changeLanguage(lang);
  document.documentElement.lang = lang;
  document.documentElement.dataset.theme = s.theme; // CSS resolves "system" via prefers-color-scheme
}

export function App() {
  const { t, i18n } = useTranslation();
  const lang = i18n.language;
  const { state, dispatch, loadError } = useEngine();
  const [settings, setSettings] = useState<Settings | null>(null);
  const [view, setView] = useState<View>("torrents");
  const [filter, setFilter] = useState<Filter>("all");
  const [query, setQuery] = useState("");
  const [sort, setSort] = useState<{ key: SortKey; dir: 1 | -1 }>({ key: "q", dir: 1 });
  const [sel, setSel] = useState<string[]>([]);
  const [focusId, setFocusId] = useState<string | null>(null);
  const [anchor, setAnchor] = useState<string | null>(null);
  const [tab, setTab] = useState<Tab>("overview");
  const [section, setSection] = useState<Section>("general");
  const [modal, setModal] = useState<Modal>(null);
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null);
  const [errors, setErrors] = useState<ActionError[]>([]);
  const [toastMsg, setToastMsg] = useState<string | null>(null);
  const [dragging, setDragging] = useState(false);
  const [restartPending, setRestartPending] = useState(false);
  const [net, setNet] = useState<NetworkStatus | null>(null);
  const [dgInfo, setDgInfo] = useState<EngineInfo | null>(null);
  const [quarantine, setQuarantine] = useState<QuarantineEntry[]>([]);
  const [quarantineError, setQuarantineError] = useState<UiError | null>(null);
  const [dismissedPaths, setDismissedPaths] = useState<string[]>([]);
  const errKey = useRef(0);
  const tableWrap = useRef<HTMLDivElement>(null);

  const addError = useCallback((error: unknown, name?: string) => {
    setErrors((es) => [...es, { key: ++errKey.current, name, error: api.asUiError(error) }]);
  }, []);
  const toastTimer = useRef<ReturnType<typeof setTimeout>>(undefined);
  const toast = useCallback((msg: string) => {
    setToastMsg(msg);
    clearTimeout(toastTimer.current);
    toastTimer.current = setTimeout(() => setToastMsg(null), 2600);
  }, []);

  // ---------- Loading ----------
  useEffect(() => {
    api.getSettings().then((s) => {
      setSettings(s);
      applySettings(s, i18n.changeLanguage);
    }, addError);
    api.networkStatus().then(setNet, () => {});
  }, [i18n, addError]);

  const lastNotice = state.notices.at(-1);
  // A network notice means the binding state changed: re-read it (notices are transient).
  useEffect(() => {
    if (lastNotice?.code.startsWith("network.")) api.networkStatus().then(setNet, () => {});
  }, [lastNotice?.key, lastNotice?.code]);

  // "interface back" and "BitTorrent works again" hide themselves after 8 s.
  useEffect(() => {
    const up = state.notices.filter((n) => n.code === "network.interface_up" || n.code === "network.p2p_ok");
    const timers = up.map((n) => setTimeout(() => dispatch({ type: "dismissNotice", key: n.key }), 8000));
    return () => timers.forEach(clearTimeout);
  }, [state.notices, dispatch]);

  const refreshQuarantine = useCallback(
    () => api.listQuarantine().then((q) => (setQuarantine(q), setQuarantineError(null)), (e) => setQuarantineError(api.asUiError(e))),
    [],
  );
  useEffect(() => void refreshQuarantine(), [state.quarantineTick, refreshQuarantine]);

  const dgKey = settings ? JSON.stringify(settings.deepguard) : null;
  useEffect(() => {
    if (dgKey) api.deepguardStatus().then(setDgInfo, () => setDgInfo(null));
  }, [dgKey]);

  async function updateSettings(patch: SettingsPatch) {
    const prev = settings!;
    const optimistic = { ...prev, ...patch };
    setSettings(optimistic);
    applySettings(optimistic, i18n.changeLanguage);
    try {
      const r = await api.updateSettings(patch);
      setSettings(r.settings);
      applySettings(r.settings, i18n.changeLanguage);
      if (r.restartRequired.length) setRestartPending(true); // stays until the app restarts
      return r;
    } catch (e) {
      setSettings(prev);
      applySettings(prev, i18n.changeLanguage);
      throw e;
    }
  }

  // ---------- Window-level input: drop, paste, shortcuts ----------
  // Drop a .torrent anywhere on the window. Needs `dragDropEnabled: false` on the Tauri window,
  // otherwise WebView2 never delivers file drops to the page.
  useEffect(() => {
    const hasFiles = (e: DragEvent) => e.dataTransfer?.types.includes("Files") ?? false;
    const over = (e: DragEvent) => {
      if (!hasFiles(e)) return;
      e.preventDefault();
      setDragging(true);
    };
    const leave = (e: DragEvent) => e.relatedTarget === null && setDragging(false);
    const drop = (e: DragEvent) => {
      if (!hasFiles(e)) return;
      e.preventDefault();
      setDragging(false);
      const file = Array.from(e.dataTransfer!.files).find((f) => f.name.toLowerCase().endsWith(".torrent"));
      if (file) setModal({ kind: "add", file });
      else addError({ code: "input.invalid", params: { field: "file", reason: t("add/dropOnlyTorrent") }, detail: "" });
    };
    const isField = (el: EventTarget | null) => el instanceof HTMLElement && !!el.closest("input, textarea, select");
    const paste = (e: ClipboardEvent) => {
      if (isField(e.target) || document.querySelector("dialog[open]")) return;
      const text = e.clipboardData?.getData("text")?.trim() ?? "";
      if (looksLikeMagnet(text)) setModal({ kind: "add", magnet: text });
    };
    window.addEventListener("dragover", over);
    window.addEventListener("dragleave", leave);
    window.addEventListener("drop", drop);
    window.addEventListener("paste", paste);
    return () => {
      window.removeEventListener("dragover", over);
      window.removeEventListener("dragleave", leave);
      window.removeEventListener("drop", drop);
      window.removeEventListener("paste", paste);
    };
  }, [t, addError]);

  // ---------- Derived lists ----------
  const torrents = state.torrents;
  const counts = useMemo(
    () => Object.fromEntries(FILTERS.map((f) => [f, torrents.filter((x) => matchesFilter(x, f)).length])) as Record<Filter, number>,
    [torrents],
  );
  const q = query.trim().toLowerCase();
  const visible = useMemo(
    () => sortTorrents(torrents.filter((x) => matchesFilter(x, filter) && (!q || x.name.toLowerCase().includes(q))), sort.key, sort.dir),
    [torrents, filter, q, sort],
  );
  const selected = torrents.filter((x) => sel.includes(x.id));
  const selIds = selected.map((x) => x.id);
  const one = selected.length === 1 ? selected[0] : null;
  const name = (id: string) => torrents.find((x) => x.id === id)?.name;

  // Escape / menu close: focus returns to the list row that holds the roving tabindex.
  const focusRow = useCallback(
    () => requestAnimationFrame(() => tableWrap.current?.querySelector<HTMLElement>("tbody tr[tabindex='0']")?.focus()),
    [],
  );

  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (modal || menu || document.querySelector("dialog[open]")) return;
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "n") {
        e.preventDefault();
        setModal({ kind: "add" });
      } else if (e.key === "Escape" && view === "torrents" && sel.length) {
        e.preventDefault();
        setSel([]);
        focusRow();
      }
    };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [modal, menu, view, sel.length, focusRow]);

  // ---------- Actions ----------
  /** Bulk actions call the per-torrent command for each id in sequence; errors name the torrent. */
  async function runEach(ids: string[], f: (id: string) => Promise<unknown>) {
    for (const id of ids) {
      try {
        await f(id);
      } catch (e) {
        addError(e, name(id));
      }
    }
  }
  async function moveQueue(dir: QueueMove, ids = selIds) {
    try {
      for (const m of queueMoves(torrents, ids, dir)) await api.moveInQueue(m.id, m.position);
    } catch (e) {
      addError(e);
    }
    dispatch({ type: "reload" }); // positions arrive only with a snapshot
  }
  async function moveTo(id: string, position: number) {
    try {
      await api.moveInQueue(id, position);
    } catch (e) {
      addError(e, name(id));
    }
    dispatch({ type: "reload" });
  }
  const pauseSel = () => runEach(selIds, api.pause);
  const resumeSel = () => runEach(selIds, api.resume);
  const removeSel = () => selIds.length && setModal({ kind: "remove", ids: selIds });
  const copyHash = (id: string) =>
    navigator.clipboard?.writeText(id).then(() => toast(t("toast/copied")), (e) => addError(e)) ??
    addError({ code: "internal", params: {}, detail: "clipboard unavailable" });
  const rescan = (id: string) => api.rescan(id).then(() => toast(t("toast/rescan")), (e) => addError(e, name(id)));
  const openSecurity = (id: string) => {
    setView("torrents");
    setFilter("all");
    setQuery("");
    setSel([id]);
    setFocusId(id);
    setAnchor(id);
    setTab("security");
  };

  function select(id: string, mods: { ctrl?: boolean; shift?: boolean; focusOnly?: boolean }) {
    setFocusId(id);
    if (mods.focusOnly) return;
    const r = clickSelect(visible.map((x) => x.id), sel, anchor, id, mods);
    setSel(r.sel);
    setAnchor(r.anchor);
  }

  function onRowAction(a: RowKeyAction) {
    if (a === "remove") removeSel();
    else if (a === "pause") pauseSel();
    else if (a === "resume") resumeSel();
    else if (a === "up" || a === "down") moveQueue(a);
    else if (a === "selectAll") setSel(visible.map((x) => x.id));
    else if (a === "enter") {
      if (focusId && !sel.includes(focusId)) select(focusId, {});
      requestAnimationFrame(() => document.querySelector<HTMLElement>(".drawer [role=tab][aria-selected=true]")?.focus());
    }
  }

  const menuItems: MenuItem[] = [
    { label: t("actions/resume"), icon: "i-play", kb: "Ctrl+R", onSelect: resumeSel },
    { label: t("actions/pause"), icon: "i-pause", kb: "Ctrl+P", onSelect: pauseSel },
    "sep",
    { label: t("queue/topFull"), icon: "i-top", onSelect: () => moveQueue("top") },
    { label: t("actions/up"), icon: "i-chevup", kb: "Alt+↑", onSelect: () => moveQueue("up") },
    { label: t("actions/down"), icon: "i-chevdown", kb: "Alt+↓", onSelect: () => moveQueue("down") },
    { label: t("queue/bottomFull"), icon: "i-bottom", onSelect: () => moveQueue("bottom") },
    "sep",
    ...(one
      ? ([
          {
            label: t("actions/rescan"),
            icon: "i-sync",
            disabled: !isComplete(one) || one.scanning || settings?.deepguard.enabled === false,
            onSelect: () => rescan(one.id),
          },
          { label: t("actions/securityReport"), icon: "sh-none", onSelect: () => setTab("security") },
          { label: t("actions/copyHash"), icon: "i-copy", onSelect: () => copyHash(one.id) },
          "sep",
        ] as MenuItem[])
      : []),
    { label: t("actions/removeDots"), icon: "i-trash", kb: "Delete", danger: true, onSelect: removeSel },
  ];

  // ---------- Banners (spec §5.5) ----------
  const banners: React.ReactNode[] = [];
  if (loadError != null) banners.push(<Banner key="load" level="err" icon="i-alert">{t(`errors/${api.asUiError(loadError).code}`, { defaultValue: t("errors/internal") })}</Banner>);
  const netBtn = (
    <button className="btn sm" onClick={() => (setView("settings"), setSection("network"))}>
      {t("banner/netSettings")}
    </button>
  );
  const missing = new Map<string, string[]>();
  for (const x of torrents)
    if (x.state.kind === "error" && x.state.code === "storage.path_missing" && !dismissedPaths.includes(x.savePath))
      missing.set(x.savePath, [...(missing.get(x.savePath) ?? []), x.id]);
  for (const n of [...state.notices].reverse()) {
    if (n.code === "storage.path_missing" && missing.has(n.params.path)) continue; // the folder banner below covers it
    const isNet = n.code.startsWith("network.");
    const down = n.code === "network.interface_down";
    banners.push(
      <Banner
        key={`n${n.key}`}
        level={n.level === "error" ? "err" : n.level === "info" ? "info" : "warn"}
        icon={isNet ? "i-net" : "i-alert"}
        actions={isNet && n.code !== "network.interface_up" && n.code !== "network.p2p_ok" ? netBtn : undefined}
        onDismiss={down ? undefined : () => dispatch({ type: "dismissNotice", key: n.key })}
      >
        <b>{noticeText(i18n, n)}</b>
        {down && settings && ` ${t(settings.network.killSwitch ? "banner/autoResume" : "banner/manualResume")}`}
      </Banner>,
    );
  }
  for (const [path, ids] of missing)
    banners.push(
      <Banner
        key={`p${path}`}
        level="warn"
        icon="i-folder"
        actions={<button className="btn sm" onClick={() => runEach(ids, api.resume)}>{t("actions/resume")}</button>}
        onDismiss={() => setDismissedPaths((d) => [...d, path])}
      >
        <b>{t("banner/pathMissing", { path })}</b> {t("banner/pathMissingBody", { n: ids.length })}
      </Banner>,
    );
  for (const e of [...errors].reverse())
    banners.push(
      <Banner key={`e${e.key}`} level="err" icon="i-alert" onDismiss={() => setErrors((es) => es.filter((x) => x.key !== e.key))}>
        {e.name && <b>{e.name}: </b>}
        {t(`errors/${e.error.code}`, { ...e.error.params, defaultValue: t("errors/internal") })}
      </Banner>,
    );
  const hiddenBanners = Math.max(0, banners.length - MAX_BANNERS);

  // ---------- Render ----------
  const filterLabel = t(`filter/${filter}`);
  const navBtn = (id: string, label: string, icon: string, current: boolean, onClick: () => void, count?: number, cls = "") => (
    <button key={id} className="nav" aria-current={current} onClick={onClick}>
      <Icon name={icon} />
      <span className="lbl">{label}</span>
      {count != null && <span className={`count ${cls}`}>{count}</span>}
    </button>
  );
  const limit = settings?.limits;
  const bound = net?.bindInterface;

  return (
    <div className="app">
      <IconSprite />
      <nav className="rail" aria-label={t("nav/label")}>
        <div className="brand">
          <Brand />
          LocalTorrent
        </div>
        <button className="btn primary add-btn" onClick={() => setModal({ kind: "add" })} title={`${t("nav/add")} (Ctrl+N)`}>
          <Icon name="i-plus" /> {t("nav/add")}
        </button>
        <div className="cap" id="cap-t">
          {t("nav/torrents")}
        </div>
        <div role="group" aria-labelledby="cap-t">
          {FILTERS.map((f) =>
            navBtn(
              f,
              t(`filter/${f}`),
              FILTER_ICON[f],
              view === "torrents" && filter === f,
              () => (setView("torrents"), setFilter(f)),
              counts[f],
              f === "errors" && counts[f] ? "alert" : f === "security" && counts[f] ? "warn" : "",
            ),
          )}
        </div>
        <div className="cap" id="cap-x">
          {t("nav/manage")}
        </div>
        <div role="group" aria-labelledby="cap-x">
          {navBtn("queue", t("nav/queue"), "i-stack", view === "queue", () => setView("queue"))}
          {navBtn("quarantine", t("nav/quarantine"), "i-box", view === "quarantine", () => setView("quarantine"), quarantine.length, quarantine.length ? "warn" : "")}
          {navBtn("settings", t("nav/settings"), "i-gear", view === "settings", () => setView("settings"))}
        </div>
      </nav>

      <main className="main">
        {view === "torrents" ? (
          <>
            <div className="content">
              <div className="toolbar" role="toolbar" aria-label={t("toolbar/label")}>
                <h1>{filterLabel}</h1>
                <span className="selinfo" aria-live="polite">
                  {selIds.length ? t("toolbar/selected", { n: selIds.length }) : t("toolbar/onList", { n: visible.length })}
                </span>
                <span className="sep" />
                {(
                  [
                    ["i-play", "actions/resume", "Ctrl+R", resumeSel],
                    ["i-pause", "actions/pause", "Ctrl+P", pauseSel],
                    ["i-chevup", "actions/up", "Alt+↑", () => moveQueue("up")],
                    ["i-chevdown", "actions/down", "Alt+↓", () => moveQueue("down")],
                    ["i-trash", "actions/remove", "Delete", removeSel],
                  ] as const
                ).map(([icon, key, kb, f]) => (
                  <button key={key} className="btn icon" disabled={!selIds.length} title={`${t(key)} (${kb})`} aria-label={t(key)} onClick={() => f()}>
                    <Icon name={icon} />
                  </button>
                ))}
                <span className="spacer" />
                <label className="search">
                  <Icon name="i-search" />
                  <input type="search" placeholder={t("toolbar/search")} aria-label={t("toolbar/search")} value={query} onChange={(e) => setQuery(e.target.value)} />
                </label>
              </div>
              {banners.slice(0, MAX_BANNERS)}
              <div className="table-wrap" ref={tableWrap}>
                {visible.length ? (
                  <TorrentTable
                    rows={visible}
                    sel={selIds}
                    focusId={focusId}
                    sort={sort}
                    label={`${t("table/label")}, ${filterLabel}`}
                    defaultDir={settings?.downloadDir ?? ""}
                    onSort={(key) => setSort((s) => ({ key, dir: s.key === key ? (-s.dir as 1 | -1) : 1 }))}
                    onSelect={select}
                    onAction={onRowAction}
                    onMenu={(x, y) => setMenu({ x, y })}
                  />
                ) : torrents.length ? (
                  <div className="empty">
                    <h2>{t("empty/noMatch")}</h2>
                    <p>{q ? t("empty/noMatchQuery", { filter: filterLabel, query }) : t("empty/noMatchFilter", { filter: filterLabel })}</p>
                    <p>
                      <button className="btn" onClick={() => (setFilter("all"), setQuery(""))}>
                        {t("empty/showAll")}
                      </button>
                    </p>
                  </div>
                ) : (
                  <div className="empty">
                    <h2>{t("empty/title")}</h2>
                    <p>{t("empty/body")}</p>
                    <p>
                      <button className="btn primary" onClick={() => setModal({ kind: "add" })}>
                        <Icon name="i-plus" /> {t("nav/add")}
                      </button>
                    </p>
                    <p className="hint">{t("empty/hint", { dir: settings?.downloadDir ?? "" })}</p>
                  </div>
                )}
              </div>
            </div>
            <aside className="drawer" aria-label={t("details/label")} hidden={!selected.length}>
              {selected.length > 0 && (
                <Drawer
                  torrents={selected}
                  tab={tab}
                  setTab={setTab}
                  ctx={{
                    settings,
                    quarantine,
                    security: state.security,
                    activeDownloads: torrents.filter((x) => x.state.kind === "downloading" || x.state.kind === "fetchingMetadata").length,
                    toast,
                    onResume: resumeSel,
                    onPause: pauseSel,
                    onRemove: removeSel,
                    onMove: (d) => moveQueue(d),
                    onMenu: (x, y) => setMenu({ x, y }),
                    onCopy: copyHash,
                    onRescan: rescan,
                    onOpenQuarantine: () => setView("quarantine"),
                    onClose: () => (setSel([]), focusRow()),
                  }}
                />
              )}
            </aside>
          </>
        ) : (
          <div className="content">
            {banners.slice(0, MAX_BANNERS)}
            {view === "queue" ? (
              <QueueView torrents={torrents} settings={settings} onUpdate={(p) => updateSettings(p).catch(addError)} onMove={moveTo} />
            ) : view === "quarantine" ? (
              <QuarantineView
                entries={quarantine}
                torrents={torrents}
                error={quarantineError}
                onReport={openSecurity}
                onRestore={(entry) => setModal({ kind: "restore", entry })}
              />
            ) : settings ? (
              <SettingsView
                settings={settings}
                section={section}
                setSection={setSection}
                restartPending={restartPending}
                net={net}
                dgInfo={dgInfo}
                onUpdate={updateSettings}
              />
            ) : (
              <p className="hint pad">{t("common/loading")}</p>
            )}
          </div>
        )}
      </main>

      <footer className="status" aria-label={t("status/label")}>
        <span className="it" title={t("status/downTotal")}>
          <Icon name="i-down" sm />
          <b>{formatSpeed(state.session.downBps, lang)}</b>
          {limit?.downKibps ? <span className="dim">{t("status/limit", { v: formatBytes(limit.downKibps * 1024, lang) })}</span> : null}
        </span>
        <span className="it" title={t("status/upTotal")}>
          <Icon name="i-up" sm />
          <b>{formatSpeed(state.session.upBps, lang)}</b>
          {limit?.upKibps ? <span className="dim">{t("status/limit", { v: formatBytes(limit.upKibps * 1024, lang) })}</span> : null}
        </span>
        <span className="sep" />
        {net && (
          <button
            className={`it ${!bound ? "" : net.online ? "ok" : "bad"}`}
            onClick={() => (setView("settings"), setSection("network"))}
          >
            <Icon name="i-net" sm />
            {!bound ? (
              t("status/anyIface")
            ) : net.online ? (
              t("status/bound", { name: bound, address: net.boundAddress ?? "" })
            ) : (
              <b className="bad">{t("status/down", { name: bound })}</b>
            )}
          </button>
        )}
        {net?.p2pReachable === false && (
          <button className="it warn" onClick={() => (setView("settings"), setSection("network"))}>
            <Icon name="i-alert" sm />
            <b>{t("status/p2pBlocked")}</b>
          </button>
        )}
        <span className="sep" />
        {settings && (
          <button
            className={`it ${settings.deepguard.enabled ? "ok" : "warn"}`}
            onClick={() => (setView("settings"), setSection("deepguard"))}
          >
            <Icon name={settings.deepguard.enabled ? "sh-none" : "sh-ns"} sm />
            {!settings.deepguard.enabled
              ? t("status/dgOff")
              : t("status/dgOn", { av: settings.deepguard.useAntivirus && dgInfo?.antivirus ? dgInfo.antivirus : t("status/noAv") })}
          </button>
        )}
        <span className="spacer" />
        {hiddenBanners > 0 && <span className="it warn">{t("status/moreNotices", { n: hiddenBanners })}</span>}
        {restartPending && (
          <button className="it warn" onClick={() => (setView("settings"), setSection("network"))}>
            <Icon name="i-alert" sm /> {t("settings/restartTitle")}
          </button>
        )}
        {settings && (
          <span className="it dim">
            {t(settings.dht ? "status/dhtOn" : "status/dhtOff")} · {t("status/port", { port: settings.listenPort })}
          </span>
        )}
      </footer>

      {menu && (
        <ContextMenu
          x={menu.x}
          y={menu.y}
          items={menuItems}
          onClose={() => {
            setMenu(null);
            focusRow();
          }}
        />
      )}
      {toastMsg && (
        <div className="toast" role="status">
          {toastMsg}
        </div>
      )}
      {dragging && (
        <div className="drop-overlay" aria-hidden="true">
          <p>{t("add/dropHere")}</p>
        </div>
      )}

      {modal?.kind === "add" && (
        <AddDialog
          key={modal.file?.name ?? modal.magnet ?? ""}
          defaultSavePath={settings?.downloadDir ?? ""}
          initialFile={modal.file}
          initialMagnet={modal.magnet}
          onAdd={async (r: AddRequest) => {
            const id =
              "magnet" in r.source ? await api.addMagnet(r.source.magnet, r.opts) : await api.addTorrentFile(r.source.fileBase64, r.opts);
            // No preview before adding (no parse command yet): show the new torrent's Files tab instead.
            setView("torrents");
            setFilter("all");
            setSel([id]);
            setFocusId(id);
            setAnchor(id);
            setTab("files");
          }}
          onClose={() => setModal(null)}
        />
      )}
      {modal?.kind === "remove" && (
        <RemoveDialog
          names={modal.ids.map((id) => name(id) ?? id)}
          onRemove={async (deleteFiles) => {
            const failed: string[] = [];
            for (const id of modal.ids) {
              try {
                await api.remove(id, deleteFiles);
              } catch (e) {
                if (modal.ids.length === 1) throw e; // shown inside the dialog
                failed.push(id);
                addError(e, name(id));
              }
            }
            setSel((s) => s.filter((id) => !modal.ids.includes(id) || failed.includes(id)));
            toast(t("toast/removed"));
          }}
          onClose={() => setModal(null)}
        />
      )}
      {modal?.kind === "restore" && (
        <RestoreDialog
          entry={modal.entry}
          onRestore={async () => {
            await api.quarantineRestore(modal.entry.id);
            toast(t("toast/restored"));
            refreshQuarantine();
          }}
          onClose={() => setModal(null)}
        />
      )}
    </div>
  );
}
