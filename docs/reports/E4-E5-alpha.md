# E4 + E5: Rdzeń, UI i integracja (ALFA). Raport

- **Data:** 2026-11-26
- **Status:** PASS (QA: REJECT, następnie po poprawkach APPROVE WITH CHANGES; uwagi wdrożone)
- **Wykonawcy:** `bittorrent-core` (rdzeń), `ui-engineer` (UI), główna sesja (integracja Tauri, poprawki UI po QA, test sieciowy); weryfikacja: `qa-engineer`
- Powiązane: [[contracts]], [[E3-engine-hardening]]

## Co powstało
- **`engine::core`:** fasada `Engine` nad jedną sesją librqbit.
  - Dodawanie `.torrent` i magnetów. Magnety rozwiązywane są w tle, bez blokowania innych komend.
  - Polityka ścieżek Windows (§8.4) oraz blokada junctionów i symlinków.
  - Polityka nadpisywania i własności plików (`owns_files`).
  - Idempotentne pauza i wznowienie, usuwanie z bezpiecznym kasowaniem plików.
  - Sampler co 1 s ze zdarzeniami numerowanymi `seq`, czyste zamykanie.
- **UI:** układ z makiety; store ze strumieniem zdarzeń (subskrypcja przed snapshotem, `seq`, `resync`); dialogi dodawania, usuwania i ustawień; przeciąganie `.torrent`; PL/EN; kontrast WCAG AA; makieta backendu do pracy w przeglądarce.
- **`src-tauri`:** 10 komend i przekazywanie zdarzeń zgodnie z kontraktem, `resync` przy zgubionych zdarzeniach, shutdown przy wyjściu. Ustawienia na razie trzymane w pamięci (trwałe od E6).

## Wyniki (uruchomione)
- `npm run check`: **All checks passed**. Rust 19 testów jednostkowych i 10 integracyjnych (lokalny seeder), UI 16 testów, clippy `-D warnings` czysty.
- **Prawdziwa sieć:** Debian 13.8 netinst (758 MB) pobrany w **49 s**, do ok. 33 MiB/s, 0 uszkodzonych fragmentów. **SHA-256 zgodny z oficjalnym SHA256SUMS Debiana.** Plik został potem usunięty. Test jest w `crates/engine/tests/real_network.rs` (domyślnie `#[ignore]`).
- **Aplikacja uruchomiona** z prawdziwym backendem: UI się renderuje, a silnik nasłuchuje (TCP 50413, DHT, UPnP).

## Przegląd QA: najważniejsze
- **BLOCKER (naprawiony):** po nieudanym dodaniu magnetu (`storage.file_exists`) opcja „usuń z plikami” kasowała **pliki użytkownika**, które do torrenta nigdy nie należały. QA odtworzył to w teście. Naprawa: flaga `owns_files`, kasujemy tylko pliki, które sami utworzyliśmy lub które użytkownik jawnie przejął. Test regresji pada bez poprawki.
- **Major (naprawione):**
  - przy pierwszym uruchomieniu pierwsze dodanie kończyło się błędem „folder nie istnieje”;
  - magnety po pobraniu metadanych pokazywały rozmiar 0.
- **Minor (naprawione):**
  - junction w folderze zapisu pozwalał pisać i kasować poza nim;
  - wyścig samplera z pauzą;
  - utknięcie przy ponawianiu;
  - chwilowe błędne stany;
  - zbyt szerokie mapowanie `bind_failed`;
  - kolizje nazw `a.txt`/`A.txt`;
  - niespójna walidacja portu w UI i backendzie.
- **Uwagi końcowe (wdrożone):**
  - brak folderu pobierania nie blokuje już startu aplikacji (tylko ostrzeżenie w logu);
  - kolejność ustawiania flagi `installing`;
  - ostrzeżenie w dialogu usuwania o plikach przejętych przez „użyj istniejących plików”.
- Decyzja głównej sesji: wykrywanie linków przez `is_symlink()`. Junctiony są wykrywane (sprawdzone na prawdziwym `mklink /J`), a placeholdery OneDrive nie dają fałszywych alarmów.

## Odstępstwa od kontraktu (zaakceptowane przez QA)
- `AddOptions.initial_peers` istnieje tylko dla testów, bo librqbit ignoruje `x.pe`.
- Magnet jest przebudowywany przed przekazaniem do librqbit (bez `so=`).
- Magnet dodany jako wstrzymany pobiera metadane dopiero po wznowieniu.
- Puste `statsTick` nie są wysyłane.
- **Tylko TCP, bez uTP:** domyślne ustawienie upstream. Do odnotowania w release notes.
- Ponowienie po błędzie silnika: forget, a potem re-add z `overwrite=true`, wyłącznie dla własnych plików.

## Znane ograniczenia (dalsze etapy)
- Brak trwałości: po restarcie lista torrentów jest pusta (E6).
- Licznik `hash_failed_pieces` i wysłane bajty liczą się od ostatniego wznowienia (E6/E7).
- Peery pokazują sumy bajtów, a nie prędkości.
- Ścieżka ponowienia po błędzie librqbit jest przetestowana tylko jednostkowo.
- Brak testów z innymi klientami (E10).
- Ścieżka zamykania aplikacji nie była ćwiczona na żywo.
- Dodawania przez UI nie klikałem ręcznie, bo nie mam jak sterować myszą. Do sprawdzenia przez właściciela.

## Następny krok
E6: trwałość (SQLite, przywracanie po restarcie, patch fastresume z fsync).
