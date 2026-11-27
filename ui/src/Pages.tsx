// Queue, Quarantine and Settings views (spec §7). They replace the list and never show the drawer.
import { useEffect, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import * as api from "./api";
import type {
  EngineInfo, Language, NetInterface, NetworkStatus, QuarantineEntry, Settings, SettingsPatch, SettingsUpdate, Theme,
  TorrentSummary, UiError,
} from "./api";
import { ErrorText } from "./Dialogs";
import { formatBytes, formatDate, formatEta } from "./format";
import { Banner, Icon, Segmented, StateChip, Toggle } from "./ui";

/** Number input that keeps its own text and commits a valid value on blur or Enter. */
function NumField({
  value, onCommit, min, max, step = 1, integer = true, disabled, label, className = "input w-num num",
}: {
  value: number | null; onCommit: (n: number) => void; min?: number; max?: number; step?: number; integer?: boolean;
  disabled?: boolean; label?: string; className?: string;
}) {
  const [text, setText] = useState(value == null ? "" : String(value));
  useEffect(() => setText(value == null ? "" : String(value)), [value]);
  const n = Number(text);
  const valid = text.trim() !== "" && Number.isFinite(n) && (!integer || Number.isInteger(n)) &&
    (min == null || n >= min) && (max == null || n <= max);
  const commit = () => {
    if (valid && n !== value) onCommit(n);
    else if (!valid) setText(value == null ? "" : String(value));
  };
  return (
    <input
      className={className}
      type="number"
      min={min}
      max={max}
      step={step}
      value={text}
      disabled={disabled}
      aria-label={label}
      aria-invalid={!valid || undefined}
      onChange={(e) => setText(e.target.value)}
      onBlur={commit}
      onKeyDown={(e) => e.key === "Enter" && commit()}
    />
  );
}

function Toolbar({ title, info }: { title: string; info: ReactNode }) {
  return (
    <div className="toolbar">
      <h1>{title}</h1>
      <span className="selinfo">{info}</span>
    </div>
  );
}

// ---------- Queue ----------

type Move = "top" | "up" | "down" | "bottom";

export function QueueView({
  torrents, settings, onUpdate, onMove,
}: {
  torrents: TorrentSummary[];
  settings: Settings | null;
  onUpdate: (p: SettingsPatch) => void;
  /** `position` is the 0-based target in the one global order. */
  onMove: (id: string, position: number) => void;
}) {
  const { t } = useTranslation();
  const qs = torrents.filter((x) => x.state.kind !== "completed").sort((a, b) => a.queuePosition - b.queuePosition);
  const dl = torrents.filter((x) => x.state.kind === "downloading" || x.state.kind === "fetchingMetadata").length;
  const seeds = torrents.filter((x) => x.state.kind === "seeding").length;
  const q = settings?.queue;
  // Completed torrents also hold positions, so a move targets the neighbour's global position.
  const target = (i: number, m: Move) =>
    qs[m === "top" ? 0 : m === "bottom" ? qs.length - 1 : m === "up" ? i - 1 : i + 1].queuePosition;
  const slotNote = (x: TorrentSummary) => {
    const k = x.state.kind;
    return t(`queue/slot/${k === "fetchingMetadata" ? "downloading" : k}`, { defaultValue: "" });
  };
  const slot = (key: "maxActiveDownloads" | "maxActiveSeeds", n: number, color: string) => {
    const max = q?.[key] ?? 0;
    return (
      <div className="slot">
        <span className="cap">{t(`queue/${key}`)}</span>
        <span className="v num">
          {n} <small>/ {max || "∞"}</small>
        </span>
        {max > 0 && max <= 30 && (
          <div className="pips" style={{ "--c": `var(${color})` } as React.CSSProperties} aria-hidden="true">
            {Array.from({ length: max }, (_, i) => (
              <i key={i} className={i < n ? "on" : undefined} />
            ))}
          </div>
        )}
        <label className="inline">
          <span className="hint">{t("queue/max")}</span>
          <NumField
            value={max}
            min={0}
            max={500}
            disabled={!q}
            label={t(`queue/${key}Label`)}
            onCommit={(v) => q && onUpdate({ queue: { ...q, [key]: v } })}
          />
          <span className="hint">{t("queue/zeroUnlimited")}</span>
        </label>
      </div>
    );
  };
  return (
    <div className="content">
      <Toolbar title={t("nav/queue")} info={t("queue/lead")} />
      <div className="page">
        <section>
          <div className="slots">
            {slot("maxActiveDownloads", dl, "--c-down")}
            {slot("maxActiveSeeds", seeds, "--c-seed")}
          </div>
        </section>
        <section>
          {qs.length ? (
            <div className="panel">
              <table className="simple">
                <thead>
                  <tr>
                    <th className="r w-48">#</th>
                    <th>{t("table/name")}</th>
                    <th className="w-170">{t("table/state")}</th>
                    <th className="w-180">{t("queue/slotCol")}</th>
                    <th className="r w-150">{t("queue/move")}</th>
                  </tr>
                </thead>
                <tbody>
                  {qs.map((x, i) => (
                    <tr key={x.id}>
                      <td className="r">
                        <span className="qpos">{x.queuePosition + 1}</span>
                      </td>
                      <td>
                        <div className="tname ellip qname" title={x.name}>
                          {x.name}
                        </div>
                      </td>
                      <td>
                        <StateChip t={x} />
                      </td>
                      <td className="hint">{slotNote(x)}</td>
                      <td className="r nowrap">
                        {(["top", "up", "down", "bottom"] as const).map((m) => {
                          const atEnd = m === "top" || m === "up" ? i === 0 : i === qs.length - 1;
                          const icon = { top: "i-top", up: "i-chevup", down: "i-chevdown", bottom: "i-bottom" }[m];
                          const label = `${t(`queue/${m}`)}: ${x.name}`;
                          return (
                            <button
                              key={m}
                              className="btn ghost icon sm"
                              disabled={atEnd}
                              aria-label={label}
                              title={t(`queue/${m}`)}
                              onClick={() => onMove(x.id, target(i, m))}
                            >
                              <Icon name={icon} sm />
                            </button>
                          );
                        })}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          ) : (
            <div className="empty compact">
              <p>{t("queue/empty")}</p>
            </div>
          )}
          <p className="hint">{t("queue/hint")}</p>
        </section>
      </div>
    </div>
  );
}

// ---------- Quarantine ----------

export function QuarantineView({
  entries, torrents, error, onReport, onRestore,
}: {
  entries: QuarantineEntry[];
  torrents: TorrentSummary[];
  error: UiError | null;
  onReport: (torrentId: string) => void;
  onRestore: (e: QuarantineEntry) => void;
}) {
  const { t, i18n } = useTranslation();
  return (
    <div className="content">
      <Toolbar title={t("nav/quarantine")} info={t("quarantine/count", { n: entries.length })} />
      <div className="page">
        <section>
          <p className="lead">
            {t("quarantine/lead1")} <span className="mono">%LOCALAPPDATA%\io.github.localtorrent\quarantine</span>
            {t("quarantine/lead2")}
          </p>
          {error && <ErrorText error={error} />}
          {entries.length ? (
            <div className="panel">
              <table className="simple">
                <thead>
                  <tr>
                    <th>{t("quarantine/file")}</th>
                    <th>{t("quarantine/torrent")}</th>
                    <th>{t("quarantine/reason")}</th>
                    <th className="w-140">{t("quarantine/date")}</th>
                    <th className="r w-200">{t("quarantine/actions")}</th>
                  </tr>
                </thead>
                <tbody>
                  {entries.map((e) => {
                    const tor = torrents.find((x) => x.id === e.torrentId);
                    const file = e.originalPath.split(/[\\/]/).pop();
                    return (
                      <tr key={e.id}>
                        <td>
                          <div className="inline nowrap">
                            <span className="dg dg-mal">
                              <Icon name="sh-mal" />
                            </span>
                            <div className="minw0">
                              <div className="tname">{file}</div>
                              <div className="hint mono ellip qpath" title={e.originalPath}>
                                {e.originalPath}
                              </div>
                            </div>
                          </div>
                        </td>
                        <td>{tor ? tor.name : <span className="dim">{t("quarantine/removed")}</span>}</td>
                        <td className="mono qreason">{e.reason.split(",").join(", ")}</td>
                        <td className="num">{formatDate(e.createdAt, i18n.language)}</td>
                        <td className="r nowrap">
                          <button
                            className="btn sm"
                            disabled={!tor}
                            title={tor ? undefined : t("quarantine/noReport")}
                            onClick={() => tor && onReport(tor.id)}
                          >
                            {t("quarantine/report")}
                          </button>{" "}
                          <button className="btn sm" onClick={() => onRestore(e)}>
                            {t("quarantine/restore")}
                          </button>
                        </td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            </div>
          ) : (
            <div className="empty compact">
              <p>{t("quarantine/empty")}</p>
            </div>
          )}
        </section>
      </div>
    </div>
  );
}

// ---------- Settings ----------

export const SECTIONS = ["general", "speed", "seeding", "queue", "network", "deepguard"] as const;
export type Section = (typeof SECTIONS)[number];
const SECTION_ICON: Record<Section, string> = {
  general: "i-gear", speed: "i-down", seeding: "i-up", queue: "i-stack", network: "i-net", deepguard: "sh-none",
};

export function SettingsView({
  settings, section, setSection, restartPending, net, dgInfo, onUpdate,
}: {
  settings: Settings;
  section: Section;
  setSection: (s: Section) => void;
  restartPending: boolean;
  net: NetworkStatus | null;
  dgInfo: EngineInfo | null;
  onUpdate: (p: SettingsPatch) => Promise<SettingsUpdate>;
}) {
  const { t } = useTranslation();
  const [error, setError] = useState<UiError | null>(null);
  const run = (p: SettingsPatch) => onUpdate(p).then(() => setError(null), (e) => setError(api.asUiError(e)));
  const s = settings;
  return (
    <div className="content">
      <Toolbar title={t("nav/settings")} info={t("settings/autosave")} />
      <div className="settings">
        <nav className="snav" aria-label={t("settings/sections")}>
          {SECTIONS.map((k) => (
            <button key={k} className="nav" aria-current={section === k} onClick={() => setSection(k)}>
              <Icon name={SECTION_ICON[k]} />
              <span className="lbl">{t(`settings/sec/${k}`)}</span>
              {k === "network" && restartPending && (
                <span className="count warn" title={t("settings/restartTitle")}>
                  ●
                </span>
              )}
            </button>
          ))}
        </nav>
        <div className="sbody">
          {error && <ErrorText error={error} />}
          {section === "general" && <General s={s} run={run} />}
          {section === "speed" && <Speed s={s} run={run} />}
          {section === "seeding" && <Seeding s={s} run={run} />}
          {section === "queue" && (
            <div className="sgroup">
              <h2>{t("settings/sec/queue")}</h2>
              <div className="inline">
                {(["maxActiveDownloads", "maxActiveSeeds"] as const).map((k) => (
                  <label key={k} className="field">
                    <span className="lab">{t(`queue/${k}Label`)}</span>
                    <NumField value={s.queue[k]} min={0} max={500} onCommit={(v) => run({ queue: { ...s.queue, [k]: v } })} />
                  </label>
                ))}
              </div>
              <p className="hint">{t("settings/queueHint")}</p>
            </div>
          )}
          {section === "network" && <Network s={s} run={run} restartPending={restartPending} net={net} />}
          {section === "deepguard" && <DeepGuard s={s} run={run} info={dgInfo} />}
        </div>
      </div>
    </div>
  );
}

type Run = (p: SettingsPatch) => Promise<void>;

function General({ s, run }: { s: Settings; run: Run }) {
  const { t } = useTranslation();
  const [dir, setDir] = useState(s.downloadDir);
  useEffect(() => setDir(s.downloadDir), [s.downloadDir]);
  return (
    <div className="sgroup">
      <h2>{t("settings/sec/general")}</h2>
      <div className="field">
        <span className="lab">{t("settings/language")}</span>
        <Segmented<Language>
          label={t("settings/language")}
          value={s.language}
          options={[["system", t("settings/system")], ["pl", "Polski"], ["en", "English"]]}
          onChange={(language) => run({ language })}
        />
      </div>
      <div className="field">
        <span className="lab">{t("settings/theme")}</span>
        <Segmented<Theme>
          label={t("settings/theme")}
          value={s.theme}
          options={[["system", t("settings/system")], ["light", t("settings/light")], ["dark", t("settings/dark")]]}
          onChange={(theme) => run({ theme })}
        />
      </div>
      <label className="field">
        <span className="lab">{t("settings/downloadDir")}</span>
        <span className="inline">
          <input className="input mono grow" value={dir} spellCheck={false} onChange={(e) => setDir(e.target.value)} />
          <button className="btn" disabled={!dir.trim() || dir === s.downloadDir} onClick={() => run({ downloadDir: dir.trim() })}>
            <Icon name="i-folder" /> {t("common/save")}
          </button>
        </span>
        <span className="hint">{t("settings/downloadDirHint")}</span>
      </label>
    </div>
  );
}

function Speed({ s, run }: { s: Settings; run: Run }) {
  const { t, i18n } = useTranslation();
  const set = (k: "downKibps" | "upKibps", v: number | null) => run({ limits: { ...s.limits, [k]: v } });
  return (
    <div className="sgroup">
      <h2>{t("settings/speedTitle")}</h2>
      <p className="hint">{t("settings/speedHint")}</p>
      {(["downKibps", "upKibps"] as const).map((k) => {
        const v = s.limits[k];
        const label = t(k === "downKibps" ? "settings/down" : "settings/up");
        return (
          <div key={k} className="field">
            <span className="lab">{label}</span>
            <div className="inline">
              <label className="check">
                <input type="checkbox" checked={v == null} onChange={(e) => set(k, e.target.checked ? null : 1024)} />{" "}
                {t("settings/noLimit")}
              </label>
              <NumField value={v} min={1} disabled={v == null} label={`${label}, KiB/s`} onCommit={(n) => set(k, n)} />
              <span className="hint">KiB/s{v ? ` (≈ ${formatBytes(v * 1024, i18n.language)}/s)` : ""}</span>
            </div>
          </div>
        );
      })}
    </div>
  );
}

function Seeding({ s, run }: { s: Settings; run: Run }) {
  const { t, i18n } = useTranslation();
  const g = s.seeding;
  return (
    <div className="sgroup">
      <h2>{t("settings/seedTitle")}</h2>
      <p className="hint">{t("settings/seedHint")}</p>
      <div className="inline">
        <label className="check">
          <input type="checkbox" checked={g.ratio != null} onChange={(e) => run({ seeding: { ...g, ratio: e.target.checked ? 2 : null } })} />{" "}
          {t("options/ratio")}
        </label>
        <NumField
          value={g.ratio}
          min={0}
          step={0.1}
          integer={false}
          disabled={g.ratio == null}
          label={t("settings/ratioLabel")}
          onCommit={(ratio) => run({ seeding: { ...g, ratio } })}
        />
      </div>
      <div className="inline">
        <label className="check">
          <input
            type="checkbox"
            checked={g.minutes != null}
            onChange={(e) => run({ seeding: { ...g, minutes: e.target.checked ? 1440 : null } })}
          />{" "}
          {t("details/seedTime")}
        </label>
        <NumField
          value={g.minutes}
          min={1}
          disabled={g.minutes == null}
          label={t("settings/minutesLabel")}
          onCommit={(minutes) => run({ seeding: { ...g, minutes } })}
        />
        <span className="hint">min{g.minutes ? ` (${formatEta(g.minutes * 60, i18n.language)})` : ""}</span>
      </div>
      <p className="hint">{t("settings/seedForever")}</p>
    </div>
  );
}

export function NetStatusBox({ net, ifaces }: { net: NetworkStatus | null; ifaces: NetInterface[] }) {
  const { t } = useTranslation();
  if (!net) return null;
  const name = ifaces.find((i) => i.id === net.bindInterface)?.name ?? net.bindInterface;
  if (!net.bindInterface)
    return (
      <div className="netstat off">
        <Icon name="i-net" />
        <div>
          <b>{t("net/unbound")}</b>
          <div className="hint">{t("net/unboundHint")}</div>
        </div>
      </div>
    );
  if (!net.online)
    return (
      <div className="netstat down" role="alert">
        <Icon name="i-net" />
        <div>
          <b>{t("net/down", { name })}</b>
          <div className="hint">{t("net/downHint")}</div>
        </div>
      </div>
    );
  return (
    <div className="netstat">
      <Icon name="i-net" />
      <div>
        <b>{t("net/up", { name, address: net.boundAddress ?? "—" })}</b>
        <div className="hint">{t("net/upHint")}</div>
      </div>
    </div>
  );
}

function Network({ s, run, restartPending, net }: { s: Settings; run: Run; restartPending: boolean; net: NetworkStatus | null }) {
  const { t } = useTranslation();
  const [ifaces, setIfaces] = useState<NetInterface[]>([]);
  const [ifError, setIfError] = useState<UiError | null>(null);
  useEffect(() => {
    api.listNetworkInterfaces().then(setIfaces, (e) => setIfError(api.asUiError(e)));
  }, []);
  const bound = s.network.bindInterface;
  const known = !bound || ifaces.some((i) => i.id === bound);
  return (
    <>
      <div className="sgroup">
        <h2>{t("net/title")}</h2>
        <NetStatusBox net={net} ifaces={ifaces} />
        {restartPending && (
          <Banner level="warn" icon="i-alert">
            <b>{t("settings/restartTitle")}</b> {t("settings/restartBody")}
          </Banner>
        )}
        <label className="field">
          <span className="lab">{t("net/bind")}</span>
          <select
            className="input w-420"
            value={bound ?? ""}
            onChange={(e) => run({ network: { ...s.network, bindInterface: e.target.value || null } })}
          >
            <option value="">{t("net/any")}</option>
            {ifaces.map((i) => (
              <option key={i.id} value={i.id}>
                {i.name} — {i.addresses[0] ?? "—"}
                {i.up ? "" : ` ${t("net/disconnected")}`}
              </option>
            ))}
            {!known && <option value={bound!}>{bound}</option>}
          </select>
          <span className="hint">{t("net/bindHint")}</span>
        </label>
        {ifError && <ErrorText error={ifError} />}
        <Toggle
          checked={s.network.killSwitch}
          onChange={(killSwitch) => run({ network: { ...s.network, killSwitch } })}
          label={t("net/autoResume")}
          hint={t("net/autoResumeHint")}
        />
        <label className="field">
          <span className="lab">{t("net/encryption")}</span>
          <select
            className="input w-420"
            value={s.network.encryption}
            onChange={(e) => run({ network: { ...s.network, encryption: e.target.value as Settings["network"]["encryption"] } })}
          >
            <option value="disabled">{t("net/encDisabled")}</option>
            <option value="prefer">{t("net/encPrefer")}</option>
            <option value="require">{t("net/encRequire")}</option>
          </select>
          <span className="hint">{t("net/encryptionHint")}</span>
        </label>
        <details className="tech">
          <summary>{t("net/limits")}</summary>
          <code>{t("net/limitsBody")}</code>
        </details>
      </div>
      <div className="sgroup">
        <h2>{t("net/connections")}</h2>
        <label className="field">
          <span className="lab">{t("settings/listenPort")}</span>
          {/* Same rule as the backend: 0 = any free port, otherwise 1024-65535. */}
          <NumField
            value={s.listenPort}
            min={0}
            max={65535}
            onCommit={(n) => (n === 0 || n >= 1024) && run({ listenPort: n })}
          />
        </label>
        <Toggle checked={s.dht} onChange={(dht) => run({ dht })} label="DHT" hint={t("net/dhtHint")} />
        <Toggle
          checked={s.upnp && !bound}
          disabled={!!bound}
          onChange={(upnp) => run({ upnp })}
          label="UPnP"
          hint={bound ? t("net/upnpBound") : t("net/upnpHint")}
        />
        <p className="hint">
          <Icon name="i-info" sm /> {t("settings/nextStart")}
        </p>
      </div>
    </>
  );
}

function DeepGuard({ s, run, info }: { s: Settings; run: Run; info: EngineInfo | null }) {
  const { t } = useTranslation();
  const d = s.deepguard;
  const set = (p: Partial<Settings["deepguard"]>) => run({ deepguard: { ...d, ...p } });
  return (
    <div className="sgroup">
      <h2>DeepGuard</h2>
      <Toggle checked={d.enabled} onChange={(enabled) => set({ enabled })} label={t("dgset/enabled")} hint={t("dgset/enabledHint")} />
      <Toggle
        checked={d.autoScan}
        disabled={!d.enabled}
        onChange={(autoScan) => set({ autoScan })}
        label={t("dgset/autoScan")}
        hint={t("dgset/autoScanHint")}
      />
      <Toggle
        checked={d.useAntivirus}
        disabled={!d.enabled}
        onChange={(useAntivirus) => set({ useAntivirus })}
        label={t("dgset/av")}
        hint={info?.antivirus ? t("dgset/avFound", { name: info.antivirus }) : info ? t("dgset/avNone") : t("common/loading")}
      />
      <div className="card">
        <div className="t">
          <Icon name="i-info" /> {t("dgset/meaningTitle")}
        </div>
        <p className="hint">{t("dgset/meaning")}</p>
      </div>
    </div>
  );
}
