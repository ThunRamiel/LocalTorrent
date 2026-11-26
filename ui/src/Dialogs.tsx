import { useEffect, useRef, useState, type FormEvent, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import type { AddOptions, Language, Settings, SettingsPatch, SettingsUpdate, Theme, UiError } from "./api";
import { asUiError } from "./api";

/** Native modal <dialog>: the rest of the page is inert (focus stays inside) and Escape closes it. */
export function Dialog({ title, onClose, children }: { title: string; onClose: () => void; children: ReactNode }) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const d = ref.current!;
    if (!d.open) d.showModal();
    return () => d.close();
  }, []);
  return (
    <dialog
      ref={ref}
      className="dialog"
      aria-labelledby="dialog-title"
      onCancel={(e) => {
        e.preventDefault(); // React owns the open state
        onClose();
      }}
    >
      <h2 id="dialog-title">{title}</h2>
      {children}
    </dialog>
  );
}

export function ErrorText({ error }: { error: UiError }) {
  const { t } = useTranslation();
  return (
    <div role="alert" className="error-box">
      <p>{t(`errors/${error.code}`, { ...error.params, defaultValue: t("errors/internal") })}</p>
      {error.detail && (
        <details>
          <summary>{t("common/technicalDetails")}</summary>
          <code>{error.detail}</code>
        </details>
      )}
    </div>
  );
}

// Loose client check for a helpful hint only; the backend validates for real (contracts.md §3).
export const looksLikeMagnet = (s: string) => /^magnet:\?/i.test(s) || /^([0-9a-f]{40}|[a-z2-7]{32})$/i.test(s);

function toBase64(buf: ArrayBuffer): string {
  const b = new Uint8Array(buf);
  let s = "";
  for (let i = 0; i < b.length; i += 0x8000) s += String.fromCharCode(...b.subarray(i, i + 0x8000));
  return btoa(s);
}

export interface AddRequest {
  source: { magnet: string } | { fileBase64: string };
  opts: AddOptions;
}

export function AddDialog({
  defaultSavePath,
  initialFile,
  onAdd,
  onClose,
}: {
  defaultSavePath: string;
  initialFile?: File;
  onAdd: (r: AddRequest) => Promise<unknown>;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const [mode, setMode] = useState<"magnet" | "file">(initialFile ? "file" : "magnet");
  const [magnet, setMagnet] = useState("");
  const [file, setFile] = useState<File | null>(initialFile ?? null);
  const [savePath, setSavePath] = useState(defaultSavePath);
  const [paused, setPaused] = useState(false);
  const [useExisting, setUseExisting] = useState(false);
  const [hint, setHint] = useState<string | null>(null);
  const [error, setError] = useState<UiError | null>(null);
  const [busy, setBusy] = useState(false);

  const trimmed = magnet.trim();
  const ready = mode === "magnet" ? trimmed !== "" : file !== null;

  async function submit(e: FormEvent) {
    e.preventDefault();
    setError(null);
    if (!ready) return;
    if (mode === "magnet" && !looksLikeMagnet(trimmed)) return setHint(t("add/notMagnet"));
    setHint(null);
    setBusy(true);
    try {
      const opts: AddOptions = { savePath: savePath.trim() || null, paused, files: null, useExistingFiles: useExisting };
      const source = mode === "magnet" ? { magnet: trimmed } : { fileBase64: toBase64(await file!.arrayBuffer()) };
      await onAdd({ source, opts });
      onClose();
    } catch (err) {
      setError(asUiError(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <Dialog title={t("add/title")} onClose={onClose}>
      <form onSubmit={submit} className="form">
        <div className="seg" role="radiogroup" aria-label={t("add/source")}>
          {(["magnet", "file"] as const).map((m) => (
            <label key={m} className={mode === m ? "on" : ""}>
              <input type="radio" name="source" checked={mode === m} onChange={() => setMode(m)} />
              {t(`add/${m}`)}
            </label>
          ))}
        </div>
        {mode === "magnet" ? (
          <label className="field">
            <span>{t("add/magnetLabel")}</span>
            <textarea
              autoFocus
              rows={3}
              value={magnet}
              placeholder="magnet:?xt=urn:btih:…"
              aria-invalid={hint ? true : undefined}
              aria-describedby={hint ? "add-hint" : undefined}
              onChange={(e) => {
                setMagnet(e.target.value);
                setHint(null);
              }}
            />
            {hint && (
              <small id="add-hint" className="hint-bad">
                {hint}
              </small>
            )}
          </label>
        ) : (
          <label className="field">
            <span>{t("add/fileLabel")}</span>
            <input
              type="file"
              accept=".torrent,application/x-bittorrent"
              onChange={(e) => setFile(e.target.files?.[0] ?? null)}
            />
            {file && <small className="muted">{file.name}</small>}
          </label>
        )}
        <label className="field">
          <span>{t("add/savePath")}</span>
          <input type="text" value={savePath} onChange={(e) => setSavePath(e.target.value)} spellCheck={false} />
        </label>
        <label className="check">
          <input type="checkbox" checked={paused} onChange={(e) => setPaused(e.target.checked)} />
          {t("add/startPaused")}
        </label>
        <label className="check">
          <input type="checkbox" checked={useExisting} onChange={(e) => setUseExisting(e.target.checked)} />
          {t("add/useExisting")}
        </label>
        {error && <ErrorText error={error} />}
        <div className="actions">
          <button type="button" className="btn" onClick={onClose}>
            {t("common/cancel")}
          </button>
          <button type="submit" className="btn primary" disabled={!ready || busy}>
            {t("add/submit")}
          </button>
        </div>
      </form>
    </Dialog>
  );
}

export function RemoveDialog({
  name,
  onRemove,
  onClose,
}: {
  name: string;
  onRemove: (deleteFiles: boolean) => Promise<unknown>;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const [deleteFiles, setDeleteFiles] = useState(false);
  const [error, setError] = useState<UiError | null>(null);
  const [busy, setBusy] = useState(false);

  async function confirm() {
    setBusy(true);
    setError(null);
    try {
      await onRemove(deleteFiles);
      onClose();
    } catch (err) {
      setError(asUiError(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <Dialog title={t("remove/title")} onClose={onClose}>
      <p className="break">{t("remove/question", { name })}</p>
      <label className="check">
        <input type="checkbox" checked={deleteFiles} onChange={(e) => setDeleteFiles(e.target.checked)} />
        {t("remove/deleteFiles")}
      </label>
      {error && <ErrorText error={error} />}
      <div className="actions">
        <button type="button" className="btn" onClick={onClose} autoFocus>
          {t("common/cancel")}
        </button>
        <button type="button" className="btn danger" onClick={confirm} disabled={busy}>
          {t("remove/confirm")}
        </button>
      </div>
    </Dialog>
  );
}

export function SettingsDialog({
  settings,
  onUpdate,
  onClose,
}: {
  settings: Settings;
  onUpdate: (patch: SettingsPatch) => Promise<SettingsUpdate>;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const [port, setPort] = useState(String(settings.listenPort));
  const [dht, setDht] = useState(settings.dht);
  const [upnp, setUpnp] = useState(settings.upnp);
  const [restart, setRestart] = useState(false);
  const [error, setError] = useState<UiError | null>(null);

  const run = (patch: SettingsPatch) =>
    onUpdate(patch).then(
      (r) => {
        setError(null);
        if (r.restartRequired.length) setRestart(true);
      },
      (e) => setError(asUiError(e)),
    );

  const portNum = Number(port);
  // Same rule as the backend: 0 = any free port, otherwise 1024-65535.
  const portValid = Number.isInteger(portNum) && (portNum === 0 || (portNum >= 1024 && portNum <= 65535));

  return (
    <Dialog title={t("settings/title")} onClose={onClose}>
      <div className="form">
        <label className="field">
          <span>{t("settings/language")}</span>
          <select value={settings.language} onChange={(e) => run({ language: e.target.value as Language })}>
            <option value="system">{t("settings/system")}</option>
            <option value="pl">Polski</option>
            <option value="en">English</option>
          </select>
        </label>
        <label className="field">
          <span>{t("settings/theme")}</span>
          <select value={settings.theme} onChange={(e) => run({ theme: e.target.value as Theme })}>
            <option value="system">{t("settings/system")}</option>
            <option value="light">{t("settings/light")}</option>
            <option value="dark">{t("settings/dark")}</option>
          </select>
        </label>
        <div className="field">
          <span>{t("settings/downloadDir")}</span>
          <output className="path">{settings.downloadDir}</output>
        </div>
        <fieldset className="group">
          <legend>{t("settings/network")}</legend>
          <p className="muted">{t("settings/nextStart")}</p>
          <label className="field">
            <span>{t("settings/listenPort")}</span>
            <input
              type="number"
              min={0}
              max={65535}
              value={port}
              aria-invalid={!portValid || undefined}
              onChange={(e) => setPort(e.target.value)}
            />
          </label>
          <label className="check">
            <input type="checkbox" checked={dht} onChange={(e) => setDht(e.target.checked)} />
            {t("settings/dht")}
          </label>
          <label className="check">
            <input type="checkbox" checked={upnp} onChange={(e) => setUpnp(e.target.checked)} />
            {t("settings/upnp")}
          </label>
          <button
            type="button"
            className="btn"
            disabled={!portValid}
            onClick={() => run({ listenPort: portNum, dht, upnp })}
          >
            {t("settings/saveNetwork")}
          </button>
          {restart && (
            <p role="status" className="hint-warn">
              {t("settings/restartRequired")}
            </p>
          )}
        </fieldset>
        {error && <ErrorText error={error} />}
        <div className="actions">
          <button type="button" className="btn primary" onClick={onClose}>
            {t("common/close")}
          </button>
        </div>
      </div>
    </Dialog>
  );
}
