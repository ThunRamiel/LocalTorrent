// E2 skeleton screen: proves IPC, i18n and theming. The real layout comes in E5.
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { getSettings, type Settings, type UiError } from "./api";
import { resolveLanguage } from "./i18n";

export function App() {
  const { t, i18n } = useTranslation();
  const [settings, setSettings] = useState<Settings | null>(null);
  const [error, setError] = useState<UiError | null>(null);

  useEffect(() => {
    getSettings()
      .then((s) => {
        setSettings(s);
        i18n.changeLanguage(resolveLanguage(s.language));
      })
      .catch((e: UiError) => setError(e));
  }, [i18n]);

  return (
    <main className="shell">
      <header className="topbar">
        <h1>{t("app/title")}</h1>
        <label>
          {t("app/language")}{" "}
          <select value={i18n.resolvedLanguage} onChange={(e) => i18n.changeLanguage(e.target.value)}>
            <option value="pl">Polski</option>
            <option value="en">English</option>
          </select>
        </label>
      </header>
      {error && (
        <p role="alert" className="error">
          {t(`errors/${error.code}`, error.params)}
        </p>
      )}
      <section className="empty">
        <p className="empty-title">{t("app/empty")}</p>
        <p>{t("app/emptyHint")}</p>
        {settings && (
          <p className="muted">
            {t("app/downloadDir")}: {settings.downloadDir}
          </p>
        )}
      </section>
    </main>
  );
}
