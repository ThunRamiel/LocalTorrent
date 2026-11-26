# E2: Szkielet aplikacji. Raport

- **Data:** 2026-11-26
- **Status:** PASS
- Powiązane: [[contracts]], [[roadmap]]

## Co powstało
| Element | Pliki |
|---|---|
| Workspace Rust (edition 2024; `vendor/` wyłączony, używany przez path deps) | `Cargo.toml`, `Cargo.lock` |
| Crate `engine` z typami kontraktu: `TorrentId` (hex/base32 → hex, walidacja przy deserializacji), `EngineError` z katalogiem 21 kodów i mapowaniem błędów OS Windows, zdarzenia z `seq`, lifecycle, `Settings` v1 | `crates/engine/src/api/*` |
| Aplikacja Tauri 2: logi `tracing` do konsoli i do pliku (rotacja dzienna, 14 plików, `%LOCALAPPDATA%\io.github.localtorrent\logs`, filtr `LOCALTORRENT_LOG`), komenda `get_settings`, ścisły CSP, uprawnienia tylko `core:default` | `src-tauri/*` |
| UI: React 19, TypeScript (strict), Vite, i18next z PL/EN (wybór „system” według języka OS), typowany wrapper IPC | `ui/*` |
| Wspólny skrypt kontroli `npm run check` (fmt, clippy `-D warnings`, testy Rust, tsc, vitest) | `scripts/check.mjs`, `package.json` |
| Ikona aplikacji (strzałka z piece'ów, ostatni pomarańczowy = zweryfikowany) | `assets/app-icon.svg`, `src-tauri/icons/` |

## Wyniki (uruchomione 2026-11-26)
- `npm run check`: **All checks passed**. W tym 8/8 testów Rust:
  - katalog kodów zgodny z wariantami błędów;
  - każdy kod ma tłumaczenie PL i EN;
  - mapowanie błędów OS 112/39/5/32/225;
  - format zdarzeń;
  - parsowanie ID.

  Do tego 2/2 testy UI: parzystość kluczy PL/EN i zgodność placeholderów.
- `tauri build --debug --no-bundle`, a potem uruchomienie na 8 s: okno „LocalTorrent” otwarte, w logu `LocalTorrent starting` oraz `ipc get_settings` (UI → backend działa), plik logu utworzony.

## Decyzje
- **Port nasłuchu domyślnie 50413.** Nie 6881 (często dławiony przez ISP) i nie 51413 (Transmission, którego użyjemy w testach interop na tej samej maszynie).
- **Lock z vendora:** `Cargo.lock` zasiany z `vendor/rqbit/Cargo.lock`. Żadna zależność silnika nie zmieniła wersji względem spike'u (porównanie skryptem: tylko usunięte nieużywane warianty i dodatkowe wersje dla Tauri). `engine` linkuje `librqbit` już teraz, żeby Cargo nie usunął go z locka przed E4.
- Klucze i18n zagnieżdżane przez `/` (`errors/storage.disk_full`), bo kody błędów zawierają kropki.
- `Language` ma wariant `system`; kontrakt §13 zaktualizowany.

## Skróty (świadome)
- `get_settings` zwraca wartości domyślne. Trwałość ustawień przyjdzie w E6 (oznaczone w kodzie `shortcut:`).
- Ekran w UI to tylko pusty stan i przełącznik języka. Właściwy wygląd przyjdzie po zatwierdzeniu makiety przed E5.

## Ryzyka
- Profil dev workspace używa `panic = unwind` (upstream librqbit miał `abort`). Ma to znaczenie dla testu cleanupu po panic w E3, który musi sprawdzić oba warianty.
- Nie budowałem jeszcze instalatora NSIS. Nastąpi to w E11.

## Następny krok
E3: utwardzenie silnika (agent `bittorrent-core`, weryfikacja: QA).
