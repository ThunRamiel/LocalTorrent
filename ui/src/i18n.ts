import i18n from "i18next";
import { initReactI18next } from "react-i18next";
import en from "./locales/en.json";
import pl from "./locales/pl.json";
import type { Language } from "./api";

export const resources = { en: { translation: en }, pl: { translation: pl } } as const;

// "system" follows the OS UI language; anything that is not Polish falls back to English.
export function resolveLanguage(setting: Language, systemLang = navigator.language): "pl" | "en" {
  if (setting !== "system") return setting;
  return systemLang.toLowerCase().startsWith("pl") ? "pl" : "en";
}

i18n.use(initReactI18next).init({
  resources,
  lng: resolveLanguage("system"),
  fallbackLng: "en",
  // Error codes contain dots ("storage.disk_full"), so nesting uses "/": t("errors/storage.disk_full").
  keySeparator: "/",
  nsSeparator: false,
  interpolation: { escapeValue: false }, // React escapes already
});

export default i18n;
