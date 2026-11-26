// Typed wrappers over Tauri commands (contracts.md §5). Types mirror crates/engine/src/api.
import { invoke } from "@tauri-apps/api/core";

export type Language = "system" | "pl" | "en";
export type Theme = "system" | "light" | "dark";

export interface Settings {
  downloadDir: string;
  language: Language;
  theme: Theme;
  limits: { downKibps: number | null; upKibps: number | null };
  listenPort: number;
  dht: boolean;
  upnp: boolean;
}

/** Error shape every command rejects with. `detail` is for diagnostics only. */
export interface UiError {
  code: string;
  params: Record<string, string>;
  detail: string;
}

export const getSettings = () => invoke<Settings>("get_settings");
