// Locale-aware number formatting. Sizes use binary units (KiB/MiB/GiB), as the torrent world does.
const UNITS = ["B", "KiB", "MiB", "GiB", "TiB"];

export function formatBytes(n: number, lang: string): string {
  let i = 0;
  while (n >= 1024 && i < UNITS.length - 1) {
    n /= 1024;
    i++;
  }
  const digits = i === 0 || n >= 100 ? 0 : 1;
  return `${new Intl.NumberFormat(lang, { maximumFractionDigits: digits, minimumFractionDigits: digits }).format(n)} ${UNITS[i]}`;
}

export const formatSpeed = (bps: number, lang: string) => `${formatBytes(bps, lang)}/s`;

// Floors, so an incomplete torrent never shows 100%.
export const formatPercent = (fraction: number, lang: string) =>
  new Intl.NumberFormat(lang, { style: "percent" }).format(Math.floor(fraction * 100) / 100);

export function formatEta(secs: number, lang: string): string {
  const unit = (v: number, u: string) =>
    new Intl.NumberFormat(lang, { style: "unit", unit: u, unitDisplay: "short" }).format(v);
  if (secs < 60) return unit(Math.max(1, Math.round(secs)), "second");
  if (secs < 3600) return unit(Math.round(secs / 60), "minute");
  if (secs < 86400) {
    const h = Math.floor(secs / 3600), m = Math.round((secs % 3600) / 60);
    return m ? `${unit(h, "hour")} ${unit(m, "minute")}` : unit(h, "hour");
  }
  return unit(Math.round(secs / 86400), "day");
}

export const formatCount = (n: number, lang: string) => new Intl.NumberFormat(lang).format(n);

export const formatRatio = (n: number, lang: string, digits = 2) =>
  new Intl.NumberFormat(lang, { minimumFractionDigits: digits, maximumFractionDigits: digits }).format(n);

/** Unix seconds → local date and time. */
export const formatDate = (unixSecs: number, lang: string) =>
  new Intl.DateTimeFormat(lang, { dateStyle: "short", timeStyle: "short" }).format(new Date(unixSecs * 1000));

/** "abcd1234…ef01" */
export const shortHash = (h: string) => `${h.slice(0, 8)}…${h.slice(-4)}`;
