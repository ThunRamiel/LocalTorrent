import { useEffect, useId, useRef, useState, type FormEvent, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import type { AddOptions, QuarantineEntry, UiError } from "./api";
import { asUiError } from "./api";
import { Icon } from "./ui";

/** Native modal <dialog>: the rest of the page is inert (focus stays inside) and Escape closes it. */
export function Dialog({
  title, icon, onClose, children,
}: { title: string; icon?: ReactNode; onClose: () => void; children: ReactNode }) {
  const ref = useRef<HTMLDialogElement>(null);
  const id = useId();
  useEffect(() => {
    const d = ref.current!;
    if (!d.open) d.showModal();
    // React autoFocus runs before showModal and is lost; focus the safe default explicitly.
    d.querySelector<HTMLElement>("[data-autofocus]")?.focus();
    return () => d.close();
  }, []);
  return (
    <dialog
      ref={ref}
      aria-labelledby={id}
      onCancel={(e) => {
        e.preventDefault(); // React owns the open state
        onClose();
      }}
    >
      <div className="dlg-h">
        {icon}
        <h2 id={id}>{title}</h2>
      </div>
      {children}
    </dialog>
  );
}

export function ErrorText({ error }: { error: UiError }) {
  const { t } = useTranslation();
  return (
    <div role="alert" className="card err">
      <div className="t">
        <Icon name="i-alert" />
        <span>{t(`errors/${error.code}`, { ...error.params, defaultValue: t("errors/internal") })}</span>
      </div>
      {error.detail && (
        <details className="tech">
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
  defaultSavePath, initialFile, initialMagnet, onAdd, onClose,
}: {
  defaultSavePath: string;
  initialFile?: File;
  initialMagnet?: string;
  onAdd: (r: AddRequest) => Promise<unknown>;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const [mode, setMode] = useState<"magnet" | "file">(initialFile ? "file" : "magnet");
  const [magnet, setMagnet] = useState(initialMagnet ?? "");
  const [file, setFile] = useState<File | null>(initialFile ?? null);
  const [savePath, setSavePath] = useState(defaultSavePath);
  const [paused, setPaused] = useState(false);
  const [useExisting, setUseExisting] = useState(false);
  const [hint, setHint] = useState<string | null>(null);
  const [error, setError] = useState<UiError | null>(null);
  const [busy, setBusy] = useState(false);
  const picker = useRef<HTMLInputElement>(null);
  const magnetId = useId();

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
      <form onSubmit={submit}>
        <div className="dlg-b">
          <div className="seg" role="radiogroup" aria-label={t("add/source")}>
            {(["file", "magnet"] as const).map((m) => (
              <button key={m} type="button" role="radio" aria-checked={mode === m} onClick={() => setMode(m)}>
                <Icon name={m === "file" ? "i-file" : "i-link"} sm /> {t(`add/${m}`)}
              </button>
            ))}
          </div>
          {mode === "magnet" ? (
            <div className="field">
              <label className="lab" htmlFor={magnetId}>
                {t("add/magnetLabel")}
              </label>
              <textarea
                id={magnetId}
                className="input"
                data-autofocus
                rows={3}
                value={magnet}
                placeholder="magnet:?xt=urn:btih:…"
                spellCheck={false}
                aria-invalid={hint ? true : undefined}
                aria-describedby={hint ? "add-hint" : undefined}
                onChange={(e) => {
                  setMagnet(e.target.value);
                  setHint(null);
                }}
              />
              {hint ? (
                <span id="add-hint" className="hint bad">
                  {hint}
                </span>
              ) : (
                <span className="hint">{t("add/magnetHint")}</span>
              )}
            </div>
          ) : (
            <div className="drop">
              <Icon name="i-file" />
              <div className="grow">
                <div className="tname ellip">{file?.name ?? t("add/noFile")}</div>
                <div className="hint">{t("add/dropOther")}</div>
              </div>
              <button type="button" className="btn sm" onClick={() => picker.current?.click()}>
                {t("add/chooseFile")}
              </button>
              <input
                ref={picker}
                type="file"
                hidden
                aria-label={t("add/fileLabel")}
                accept=".torrent,application/x-bittorrent"
                onChange={(e) => setFile(e.target.files?.[0] ?? null)}
              />
            </div>
          )}
          {mode === "file" && <p className="hint">{t("add/filesAfterAdd")}</p>}
          <label className="field">
            <span className="lab">{t("add/savePath")}</span>
            <input className="input mono" type="text" value={savePath} onChange={(e) => setSavePath(e.target.value)} spellCheck={false} />
          </label>
          <label className="check">
            <input type="checkbox" checked={paused} onChange={(e) => setPaused(e.target.checked)} />
            <span>{t("add/startPaused")}</span>
          </label>
          <label className="check">
            <input type="checkbox" checked={useExisting} onChange={(e) => setUseExisting(e.target.checked)} />
            <span>
              {t("add/useExisting")}
              <small>{t("add/useExistingHint")}</small>
            </span>
          </label>
          {error?.code === "storage.file_exists" ? (
            <div className="card err" role="alert">
              <div className="t">
                <Icon name="i-alert" /> {t("add/existsTitle")}
              </div>
              <p>{t("add/existsBody", { path: error.params.path ?? "" })}</p>
            </div>
          ) : (
            error && <ErrorText error={error} />
          )}
        </div>
        <div className="dlg-f">
          <span className="hint left">{t("add/pasteHint")}</span>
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
  names, onRemove, onClose,
}: { names: string[]; onRemove: (deleteFiles: boolean) => Promise<unknown>; onClose: () => void }) {
  const { t } = useTranslation();
  const [deleteFiles, setDeleteFiles] = useState(false);
  const [error, setError] = useState<UiError | null>(null);
  const [busy, setBusy] = useState(false);
  const one = names.length === 1;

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
    <Dialog title={one ? t("remove/title") : t("remove/titleMany", { n: names.length })} onClose={onClose}>
      <div className="dlg-b">
        <p className="break">{one ? t("remove/question", { name: names[0] }) : t("remove/questionMany")}</p>
        <label className="check">
          <input type="checkbox" checked={deleteFiles} onChange={(e) => setDeleteFiles(e.target.checked)} />
          <span>
            {t("remove/deleteFiles")}
            <small>{t("remove/deleteHint")}</small>
          </span>
        </label>
        {error && <ErrorText error={error} />}
      </div>
      <div className="dlg-f">
        <button type="button" className="btn" onClick={onClose} data-autofocus>
          {t("common/cancel")}
        </button>
        <button type="button" className="btn danger" onClick={confirm} disabled={busy}>
          {t("remove/confirm")}
        </button>
      </div>
    </Dialog>
  );
}

/** Restoring a malicious file needs an explicit acknowledgement (spec §7.2). */
export function RestoreDialog({
  entry, onRestore, onClose,
}: { entry: QuarantineEntry; onRestore: () => Promise<unknown>; onClose: () => void }) {
  const { t } = useTranslation();
  const [ack, setAck] = useState(false);
  const [error, setError] = useState<UiError | null>(null);
  const [busy, setBusy] = useState(false);
  const file = entry.originalPath.split(/[\\/]/).pop() ?? entry.originalPath;

  async function confirm() {
    if (!ack) return;
    setBusy(true);
    setError(null);
    try {
      await onRestore();
      onClose();
    } catch (err) {
      setError(asUiError(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <Dialog
      title={t("restore/title")}
      icon={<Icon name="sh-mal" className="dlg-ic bad" />}
      onClose={onClose}
    >
      <div className="dlg-b">
        <div className="card err">
          <div className="t">
            <Icon name="i-alert" /> {t("restore/malicious")}
          </div>
          <p className="mono">{entry.reason}</p>
          <p className="hint">{t("restore/avNote")}</p>
        </div>
        <dl className="kv">
          <dt>{t("restore/file")}</dt>
          <dd className="mono">{file}</dd>
          <dt>{t("restore/target")}</dt>
          <dd className="mono">{entry.originalPath}</dd>
          <dt>SHA-256</dt>
          <dd className="mono">{entry.sha256}</dd>
        </dl>
        <p>{t("restore/seedNote")}</p>
        <label className="check">
          <input type="checkbox" checked={ack} onChange={(e) => setAck(e.target.checked)} />
          <span>{t("restore/ack")}</span>
        </label>
        {error && <ErrorText error={error} />}
      </div>
      <div className="dlg-f">
        <button type="button" className="btn" onClick={onClose} data-autofocus>
          {t("restore/keep")}
        </button>
        <button type="button" className="btn danger" onClick={confirm} disabled={!ack || busy}>
          {t("restore/confirm")}
        </button>
      </div>
    </Dialog>
  );
}
