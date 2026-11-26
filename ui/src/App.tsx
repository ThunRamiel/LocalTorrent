import { useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import * as api from "./api";
import type { Settings, SettingsPatch, UiError } from "./api";
import { Details } from "./Details";
import { AddDialog, ErrorText, RemoveDialog, SettingsDialog, type AddRequest } from "./Dialogs";
import { formatCount, formatSpeed } from "./format";
import { resolveLanguage } from "./i18n";
import { useEngine } from "./store";
import { FILTERS, Sparkline, TorrentTable, category, type Filter } from "./Torrents";

type Modal = { kind: "add"; file?: File } | { kind: "remove"; id: string } | { kind: "settings" } | null;

const prefersDark = () => window.matchMedia?.("(prefers-color-scheme: dark)").matches ?? false;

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
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [filter, setFilter] = useState<Filter>("all");
  const [query, setQuery] = useState("");
  const [modal, setModal] = useState<Modal>(null);
  const [error, setError] = useState<UiError | null>(null);
  const [dragging, setDragging] = useState(false);

  useEffect(() => {
    api.getSettings().then(
      (s) => {
        setSettings(s);
        applySettings(s, i18n.changeLanguage);
      },
      (e) => setError(api.asUiError(e)),
    );
  }, [i18n]);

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
      else setError({ code: "input.invalid", params: { field: "file", reason: t("add/dropOnlyTorrent") }, detail: "" });
    };
    window.addEventListener("dragover", over);
    window.addEventListener("dragleave", leave);
    window.addEventListener("drop", drop);
    return () => {
      window.removeEventListener("dragover", over);
      window.removeEventListener("dragleave", leave);
      window.removeEventListener("drop", drop);
    };
  }, [t]);

  async function updateSettings(patch: SettingsPatch) {
    const prev = settings!;
    const optimistic = { ...prev, ...patch };
    setSettings(optimistic);
    applySettings(optimistic, i18n.changeLanguage);
    try {
      const r = await api.updateSettings(patch);
      setSettings(r.settings);
      applySettings(r.settings, i18n.changeLanguage);
      return r;
    } catch (e) {
      setSettings(prev);
      applySettings(prev, i18n.changeLanguage);
      throw e;
    }
  }

  const run = (p: Promise<unknown>) => p.then(() => setError(null), (e) => setError(api.asUiError(e)));

  const counts = useMemo(() => {
    const c = Object.fromEntries(FILTERS.map((f) => [f, 0])) as Record<Filter, number>;
    for (const x of state.torrents) c[category(x.state)]++;
    c.all = state.torrents.length;
    return c;
  }, [state.torrents]);

  const q = query.trim().toLowerCase();
  const visible = state.torrents.filter(
    (x) => (filter === "all" || category(x.state) === filter) && (!q || x.name.toLowerCase().includes(q)),
  );
  const selected = state.torrents.find((x) => x.id === selectedId) ?? null;
  // Keep the details panel useful: fall back to the first visible torrent when nothing (or a removed one) is selected.
  useEffect(() => {
    if (!selected && visible.length) setSelectedId(visible[0].id);
  }, [selected, visible]);
  const removing = modal?.kind === "remove" ? state.torrents.find((x) => x.id === modal.id) : undefined;
  const dark = settings?.theme === "dark" || (settings?.theme !== "light" && prefersDark());

  return (
    <div className="app">
      <header className="top">
        <div className="brand">
          <svg width="22" height="22" viewBox="0 0 1024 1024" aria-hidden="true">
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
          {t("app/title")}
        </div>
        <button className="btn primary" onClick={() => setModal({ kind: "add" })}>
          <span aria-hidden="true">＋</span> {t("top/add")}
        </button>
        <button
          className="btn icon-btn"
          title={t("top/pause")}
          aria-label={t("top/pause")}
          disabled={!selected}
          onClick={() => selected && run(api.pause(selected.id))}
        >
          <span aria-hidden="true">❚❚</span>
        </button>
        <button
          className="btn icon-btn"
          title={t("top/resume")}
          aria-label={t("top/resume")}
          disabled={!selected}
          onClick={() => selected && run(api.resume(selected.id))}
        >
          <span aria-hidden="true">▶</span>
        </button>
        <input
          className="search"
          type="search"
          placeholder={t("top/filter")}
          aria-label={t("top/filter")}
          value={query}
          onChange={(e) => setQuery(e.target.value)}
        />
        <div className="spacer" />
        <button
          className="btn icon-btn"
          title={t("top/theme")}
          aria-label={t("top/theme")}
          disabled={!settings}
          onClick={() => run(updateSettings({ theme: dark ? "light" : "dark" }))}
        >
          <span aria-hidden="true">◐</span>
        </button>
        <button
          className="btn icon-btn"
          title={t("top/settings")}
          aria-label={t("top/settings")}
          disabled={!settings}
          onClick={() => setModal({ kind: "settings" })}
        >
          <span aria-hidden="true">⚙</span>
        </button>
      </header>

      <nav className="side" aria-label={t("side/label")}>
        {FILTERS.map((f) => (
          <button key={f} className={`nav${filter === f ? " active" : ""}`} aria-pressed={filter === f} onClick={() => setFilter(f)}>
            {t(`side/${f}`)}
            <span className={`count num${f === "errors" && counts.errors ? " alert" : ""}`}>{formatCount(counts[f], lang)}</span>
          </button>
        ))}
        <div className="rates">
          <div className="rate">
            <span>↓ {t("side/download")}</span>
            <b className="num">{formatSpeed(state.session.downBps, lang)}</b>
          </div>
          <div className="rate">
            <span>↑ {t("side/upload")}</span>
            <b className="num">{formatSpeed(state.session.upBps, lang)}</b>
          </div>
          <Sparkline down={state.history.down} up={state.history.up} />
        </div>
      </nav>

      <main className="main">
        <div className="table-wrap">
          {(error || loadError || state.notice) && (
            <div className="banners">
              {loadError != null && <ErrorText error={api.asUiError(loadError)} />}
              {error && (
                <div className="banner">
                  <ErrorText error={error} />
                  <button className="btn" onClick={() => setError(null)}>
                    {t("common/dismiss")}
                  </button>
                </div>
              )}
              {state.notice && (
                <div className={`banner notice-${state.notice.level}`} role="status">
                  <p>{t(`errors/${state.notice.code}`, { defaultValue: state.notice.code })}</p>
                  <button className="btn" onClick={() => dispatch({ type: "dismissNotice" })}>
                    {t("common/dismiss")}
                  </button>
                </div>
              )}
            </div>
          )}
          {visible.length ? (
            <TorrentTable
              torrents={visible}
              selectedId={selectedId}
              onSelect={setSelectedId}
              onRemove={(id) => setModal({ kind: "remove", id })}
            />
          ) : (
            <div className="empty">
              <p className="empty-title">{state.torrents.length ? t("app/noMatch") : t("app/empty")}</p>
              {!state.torrents.length && <p className="muted">{t("app/emptyHint")}</p>}
            </div>
          )}
        </div>
        <Details torrent={selected} />
      </main>

      {dragging && (
        <div className="drop" aria-hidden="true">
          <p>{t("add/dropHere")}</p>
        </div>
      )}

      {modal?.kind === "add" && (
        <AddDialog
          key={modal.file?.name ?? ""}
          defaultSavePath={settings?.downloadDir ?? ""}
          initialFile={modal.file}
          onAdd={(r: AddRequest) =>
            "magnet" in r.source ? api.addMagnet(r.source.magnet, r.opts) : api.addTorrentFile(r.source.fileBase64, r.opts)
          }
          onClose={() => setModal(null)}
        />
      )}
      {removing && (
        <RemoveDialog
          name={removing.name}
          onRemove={(deleteFiles) => api.remove(removing.id, deleteFiles)}
          onClose={() => setModal(null)}
        />
      )}
      {modal?.kind === "settings" && settings && (
        <SettingsDialog settings={settings} onUpdate={updateSettings} onClose={() => setModal(null)} />
      )}
    </div>
  );
}
