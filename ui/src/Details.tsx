import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { asUiError, torrentDetails, torrentPeers, type PeerInfo, type TorrentSummary, type UiError } from "./api";
import { ErrorText } from "./Dialogs";
import { formatBytes, formatCount, formatPercent } from "./format";
import { StateLabel } from "./Torrents";

const TABS = ["overview", "files", "peers"] as const;
type Tab = (typeof TABS)[number];
const POLL_MS = 2000;

/** Polls `fetch` for the selected torrent while mounted; details and peers have no events. */
function usePoll<T>(id: string, fetch: (id: string) => Promise<T>) {
  const [data, setData] = useState<T | null>(null);
  const [error, setError] = useState<UiError | null>(null);
  useEffect(() => {
    let live = true;
    setData(null);
    const load = () =>
      fetch(id).then(
        (d) => live && (setData(d), setError(null)),
        (e) => live && setError(asUiError(e)),
      );
    load();
    const timer = setInterval(load, POLL_MS);
    return () => {
      live = false;
      clearInterval(timer);
    };
  }, [id, fetch]);
  return { data, error };
}

export function Details({ torrent }: { torrent: TorrentSummary | null }) {
  const { t } = useTranslation();
  const [tab, setTab] = useState<Tab>("overview");

  function onKey(e: React.KeyboardEvent) {
    const i = TABS.indexOf(tab);
    const next = e.key === "ArrowRight" ? i + 1 : e.key === "ArrowLeft" ? i - 1 : null;
    if (next === null) return;
    const n = TABS[(next + TABS.length) % TABS.length];
    setTab(n);
    document.getElementById(`tab-${n}`)?.focus();
  }

  return (
    <section className="details" aria-label={t("details/label")}>
      <div className="tabs" role="tablist" onKeyDown={onKey}>
        {TABS.map((x) => (
          <button
            key={x}
            id={`tab-${x}`}
            role="tab"
            className={`tab${tab === x ? " active" : ""}`}
            aria-selected={tab === x}
            aria-controls="details-pane"
            tabIndex={tab === x ? 0 : -1}
            onClick={() => setTab(x)}
          >
            {t(`details/${x}`)}
          </button>
        ))}
      </div>
      <div className="pane" id="details-pane" role="tabpanel" aria-labelledby={`tab-${tab}`}>
        {!torrent ? (
          <p className="note">{t("details/none")}</p>
        ) : tab === "overview" ? (
          <Overview torrent={torrent} />
        ) : tab === "files" ? (
          <Files id={torrent.id} />
        ) : (
          <Peers id={torrent.id} />
        )}
      </div>
    </section>
  );
}

function Overview({ torrent }: { torrent: TorrentSummary }) {
  const { t, i18n } = useTranslation();
  const lang = i18n.language;
  const { data, error } = usePoll(torrent.id, torrentDetails);
  const frac = torrent.totalBytes ? torrent.progressBytes / torrent.totalBytes : 0;
  return (
    <div className="overview">
      <dl className="kv">
        <dt>{t("details/name")}</dt>
        <dd className="break">{torrent.name}</dd>
        <dt>{t("details/size")}</dt>
        <dd className="num">{torrent.totalBytes ? formatBytes(torrent.totalBytes, lang) : "—"}</dd>
        <dt>{t("details/savePath")}</dt>
        <dd className="break">{torrent.savePath}</dd>
        <dt>{t("details/state")}</dt>
        <dd>
          <StateLabel state={torrent.state} />
        </dd>
        <dt>{t("details/uploaded")}</dt>
        <dd className="num">{data ? formatBytes(data.uploadedBytes, lang) : "—"}</dd>
        <dt>{t("details/hashFailed")}</dt>
        <dd className="num">{data ? formatCount(data.hashFailedPieces, lang) : "—"}</dd>
        <dt>{t("details/infoHash")}</dt>
        <dd className="num sub mono">{torrent.id}</dd>
      </dl>
      <div>
        <div className="map-title">
          <span>{t("details/progress")}</span>
          <span className="num">{formatPercent(frac, lang)}</span>
        </div>
        <p className="big num">
          {formatBytes(torrent.progressBytes, lang)} / {torrent.totalBytes ? formatBytes(torrent.totalBytes, lang) : "—"}
        </p>
        {error && <ErrorText error={error} />}
        {torrent.state.kind === "error" && data?.errorDetail && (
          <ErrorText error={{ code: torrent.state.code, params: {}, detail: data.errorDetail }} />
        )}
      </div>
    </div>
  );
}

function Files({ id }: { id: string }) {
  const { t, i18n } = useTranslation();
  const { data, error } = usePoll(id, torrentDetails);
  if (error) return <ErrorText error={error} />;
  if (!data) return <p className="note">{t("common/loading")}</p>;
  if (!data.files?.length)
    return <p className="note">{t(data.state.kind === "fetchingMetadata" ? "details/noMetadata" : "details/noFiles")}</p>;
  return (
    <table className="sub-table">
      <thead>
        <tr>
          <th>{t("details/file")}</th>
          <th className="r">{t("details/size")}</th>
          <th className="r">{t("details/progress")}</th>
          <th>{t("details/selected")}</th>
        </tr>
      </thead>
      <tbody>
        {data.files!.map((f) => (
          <tr key={f.index}>
            <td className="break">{f.path}</td>
            <td className="r num">{formatBytes(f.lengthBytes, i18n.language)}</td>
            <td className="r num">{formatPercent(f.lengthBytes ? f.progressBytes / f.lengthBytes : 1, i18n.language)}</td>
            <td>{t(f.selected ? "common/yes" : "common/no")}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

function Peers({ id }: { id: string }) {
  const { t, i18n } = useTranslation();
  const { data, error } = usePoll<PeerInfo[]>(id, torrentPeers);
  if (error) return <ErrorText error={error} />;
  if (!data) return <p className="note">{t("common/loading")}</p>;
  if (!data.length) return <p className="note">{t("details/noPeers")}</p>;
  return (
    <table className="sub-table">
      <thead>
        <tr>
          <th>{t("details/address")}</th>
          <th>{t("details/client")}</th>
          <th>{t("details/connection")}</th>
          <th className="r">{t("details/peerDownloaded")}</th>
          <th className="r">{t("details/peerUploaded")}</th>
        </tr>
      </thead>
      <tbody>
        {data.map((p) => (
          <tr key={p.addr}>
            <td className="num mono">{p.addr}</td>
            <td>{p.client ?? "—"}</td>
            <td>{p.connection?.toUpperCase() ?? "—"}</td>
            <td className="r num">{formatBytes(p.downloadedBytes, i18n.language)}</td>
            <td className="r num">{formatBytes(p.uploadedBytes, i18n.language)}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

