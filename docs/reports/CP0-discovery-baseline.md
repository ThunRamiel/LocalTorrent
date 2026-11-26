# CP0: Discovery & Baseline. Raport

- **Data:** 2026-11-26
- **Status:** PASS WITH WARNINGS
- **Zakres:** audyt tylko do odczytu. Kod, konfiguracja i Git są bez zmian. Jedyny nowy plik to ten raport.
- Powiązane: [[overview]], [[module-contracts]], [[ADR-0001-bittorrent-engine]]

## 1. Stan repozytorium (zweryfikowany)

| Element | Stan |
|---|---|
| Git | Gałąź `main`, **0 commitów**. Wszystkie pliki są nieśledzone (`.claude/`, `.gitignore`, `CLAUDE.md`, `README.md`, `docs/`). Brak remote i innych gałęzi. |
| Kod | **Brak.** Nie ma `Cargo.toml`, `package.json`, `src-tauri/` ani frontendu. Aplikacja nie jest zainicjalizowana. |
| Dokumentacja | `docs/architecture/overview.md`, `module-contracts.md`, `adr-001-bittorrent-engine.md` (Accepted). |
| Agenci | 6 definicji w `.claude/agents/`: core, smart-transfer, storage, deepguard, ui, qa. Wszystkie wymienione w planie istnieją. QA nie ma `Edit`/`Write`, zgodnie z zasadą niezależności. |
| Konfiguracja Claude projektu | Brak `.claude/settings.json`. Katalog `.claude/skills/` jest pusty. |
| `.gitignore` | Poprawny: obejmuje target, node_modules, `*.db`, `downloads/`, `quarantine/`, `.env`. |

## 2. Środowisko

| Narzędzie | Wersja | Uwagi |
|---|---|---|
| rustc / cargo | 1.100.0 | toolchain `stable-x86_64-pc-windows-msvc` |
| rustup | 1.29.3 | |
| MSVC | Visual Studio Community 2026 | wymagany przez Tauri na Windows |
| WebView2 | 158.0.4370.33 | wymagany przez Tauri |
| node / npm | 26.13.1 / 11.20.0 | |
| Tauri CLI | **brak** (`cargo tauri` nie istnieje) | instalacja dopiero w CP3 (`@tauri-apps/cli` jako devDependency) |
| git / gh | 2.56.1 / 2.105.0 | |
| graphify | 0.9.92 (`graphifyy`, przez `uv tool`) | skill dla Claude Code niezainstalowany |
| Obsidian | zainstalowany | brak vaultu dla LocalTorrent (szczegóły w §5) |
| Pluginy Claude (user) | ponytail 5.3.3, rust-analyzer-lsp 1.0.0 | |

## 3. Fork librqbit i Scheduler Spike

| Element | Stan |
|---|---|
| `~/Projects/rqbit-base` | czysty `v9.1.0`, HEAD `4309d38769ef93f6ee4f01a1ab147009a197fa8f` ✔ |
| `~/Projects/rqbit-spike` | gałąź `spike/scheduler`, HEAD jak wyżej. Zmiany są **tylko w drzewie roboczym, bez commitu**: 8 plików, +1446/−35 (w tym testy; produkcja +247/−35 = 282). |
| `rqbit-spike-work/scheduler-spike.patch` | **identyczny** z `git diff 4309d38` drzewa roboczego (zweryfikowane `diff`) ✔ |
| Raport spike | Werdykt PASS na 4/4 kryteria, zgodny z ADR-0001. |
| Niespójność „5 vs 6 ignored” | Wyjaśniona w raporcie (l. 71): szósty ignorowany test to mikrobenchmark dodany po 4 przebiegach. Do ujednolicenia, bez wpływu na werdykt. |

Testów nie uruchamiałem ponownie w CP0. Wyniki 47/65 pochodzą z raportu spike. Niezależne powtórzenie przypada na CP2.

## 4. Braki i niespójności

1. **`CLAUDE.md` jest nieaktualny:** wciąż mówi „Evaluate librqbit and alternatives before adoption”, a ADR-0001 jest Accepted.
2. **`overview.md` §5 krok 5** („Storage verifies and persists”) przeczy `module-contracts.md` §2/§4: weryfikacja hashy należy do Core.
3. Definicje agentów nie wskazują ADR-ów ani dokumentacji modułów, czego wymaga plan (§8).
4. Brakujące dokumenty CP1: model zdarzeń, typowany model błędów, lifecycle torrenta i pliku, schemat SQLite, kontrakt Tauri IPC, threat model DeepGuard, strategia testów, `developer-tooling.md`.
5. Struktura `docs/` z planu (decisions, modules, checkpoints, security, testing, …) nie istnieje. ADR leży w `docs/architecture/`.
6. Brak scaffoldu aplikacji (Cargo workspace, Tauri, React). To oczekiwane przed CP3.

## 5. Narzędzia AI: wyniki weryfikacji

| Narzędzie | Oficjalne źródło | Ocena | Rekomendacja |
|---|---|---|---|
| **Caveman** | `JuliusBrussee/caveman` (plugin i marketplace Claude Code; istnieje wiele forków o tej samej nazwie) | Zmienia styl odpowiedzi na skrajnie skrótowy („caveman speak”), żeby oszczędzać tokeny wyjściowe. Nie automatyzuje workflow ani kontroli jakości. **Koliduje z ponytail**, który już steruje stylem odpowiedzi. Gorzej też pasuje do wymaganych, szczegółowych raportów checkpointów po polsku. | **Nie instalować.** Jeśli celem jest ograniczanie kontekstu, ten sam efekt daje ponytail plus zwięzłe raporty agentów. |
| **Reverse Engineering Anything (REA)** | `morluto/rea`: CLI, serwer MCP i skill `reverse-engineer-anything`. Uwaga: `smartworldarafath/REA_Skill` to inny projekt o podobnej nazwie. | Służy do analizy **skompilowanych binariów** (Ghidra/IDA/Hopper, APK). Nasze zależności to open-source Rust, czytelny bezpośrednio. Według listingów skill może pobierać oprogramowanie, wykonywać polecenia i łączyć się z siecią. | **Nie instalować teraz.** Analizę librqbit robimy na źródłach: rust-analyzer LSP (już zainstalowany), graphify, testy. Do ponownej oceny, gdyby pojawiła się potrzeba analizy binarnej. |
| **Graphify** | PyPI `graphifyy`. Źródła różnią się co do oficjalnego repozytorium GitHub (`safishamsi/graphify` vs `Graphify-Labs/graphify`). | CLI już zainstalowane. `graphify update <path>` buduje graf z kodu **lokalnie** (tree-sitter, bez LLM). Ekstrakcja dokumentów i obrazów **wysyła treść do Claude API**. | Używać tylko trybu kodu (`update`). Wynik w `graphify-out/` dodać do `.gitignore`. Zaczynamy od grafu forka `rqbit-spike` (CP2); LocalTorrent ma jeszcze zero kodu. Przed `graphify install` (skill) potwierdzić pochodzenie paczki. |
| **Obsidian** | aplikacja zainstalowana | `obsidian.json` ma otwarty vault `C:\Users\jedrzej\Projects` (katalog nadrzędny, bez `.obsidian/`). Obejmuje więc też rqbit-*, a nie tylko LocalTorrent. | Otworzyć `LocalTorrent/` jako osobny vault. Wersjonować tylko minimalne `.obsidian/app.json`, a `workspace*.json` dodać do `.gitignore`. Markdown w `docs/` pozostaje kanoniczny. |

## 6. Ryzyka

| # | Ryzyko | Waga |
|---|---|---|
| R1 | **Utrata pracy:** repozytorium LocalTorrent i patch spike nie mają commitów. Jedyna kopia patcha to drzewo robocze i plik `.patch`. | Wysoka (łatwa do usunięcia, wymaga zgody na commit) |
| R2 | Ryzyka silnika z ADR-0001: fastresume i fsync, błędy `on_piece_completed` są tylko logowane, brak chokera, brak hash-fail event, długie `Nothing` (>10 s rozłącza peera), `Steal` omija progi upstream, brak BT v2, cleanup peer tasków przy panic/abort. **Żadne nie jest jeszcze rozwiązane.** | Wysoka (zakres CP2) |
| R3 | Benchmark spike wykonano przy wyłączonej ochronie Windows Defender w czasie rzeczywistym (stan zastany). Wyniki mogą nie odzwierciedlać typowego środowiska użytkownika. Warto sprawdzić, czy ochrona jest włączona. | Średnia |
| R4 | Niejasne pochodzenie paczki graphify (spór o repozytorium). | Niska–średnia |
| R5 | Bus factor upstream librqbit (jeden maintainer). | Średnia (długoterminowa) |

## 7. Plan dalszych prac

**Przed CP1 (wymaga zgody):** commit początkowy LocalTorrent oraz commit patcha na gałęzi `spike/scheduler` w `rqbit-spike` (lokalnie, bez push).

**CP1: Architecture Freeze** (tylko dokumentacja, bez kodu)
- Główna sesja: poprawki §4.1–4.3. Przeniesienie ADR do `docs/decisions/` z aktualizacją linków. Kontrakty: zdarzenia, błędy, lifecycle, Tauri IPC, granice crate'ów (modularny monolit: `src-tauri` + 1 crate `core`, chyba że uzasadnione inaczej).
- `storage-engineer`: projekt danych SQLite i recovery (wyłącznie `docs/modules/storage*.md`).
- `deepguard-security`: threat model (wyłącznie `docs/security/`).
- `qa-engineer`: strategia testów i niezależny przegląd kontraktów (raport, bez edycji).
- Narzędzia: vault Obsidian, `developer-tooling.md`, graf forka.

**CP2: Engine Hardening**
- `bittorrent-core` w `rqbit-spike` (jedyny edytujący fork): wyłączenie fastresume, propagacja błędów `on_piece_completed`, limity `Nothing`, cleanup przy panic/abort.
- `qa-engineer`: niezależne ponowne uruchomienie testów base/fork oraz testy histerezy `Steal`.

**CP3+:** zgodnie z planem. Scaffold Tauri dopiero w CP3.

## 8. Decyzje do podjęcia przez użytkownika

1. Zgoda na commit początkowy (LocalTorrent) oraz commit patcha spike (lokalnie).
2. Rezygnacja z Caveman i REA (rekomendacja) czy instalacja mimo konfliktu i niskiej przydatności.
3. Osobny vault Obsidian dla `LocalTorrent/`.
4. Graphify: zgoda na tryb tylko lokalny (kod) i potwierdzenie źródła paczki.
