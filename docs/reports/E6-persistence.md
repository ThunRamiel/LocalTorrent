# E6: Trwałość i odzyskiwanie. Raport

- **Data:** 2026-11-26
- **Status:** PASS (weryfikacja QA w toku; wynik zostanie dopisany)
- **Wykonawcy:** `storage-engineer` (SQLite), `bittorrent-core` (patch forka; integracja w rdzeniu), główna sesja (2 poprawki forka, włączenie fastresume, przełączenie `src-tauri` na ustawienia z silnika)
- Powiązane: [[contracts]] §8, §11, §11.1; `vendor/rqbit/VENDOR.md` wiersze 6–13

## Co powstało
- **Store (SQLite, rusqlite bundled):**
  - WAL, `synchronous=FULL`, klucze obce, każde ustawienie sprawdzane po otwarciu bazy;
  - wersjonowane migracje; nowszy schemat jest odrzucany, nigdy nie jest cofany;
  - tolerancyjny odczyt ustawień;
  - uszkodzona baza nie jest kasowana.
- **Fork (patche 6–9, 12–13):**
  - fsync danych fragmentu w `on_piece_completed`. Dzięki kolejności z E3 bit „mam” nie trafia na dysk przed danymi.
  - Publiczny `FileBitVFactory` z zapisem atomowym (temp, fsync, rename) i sumą SHA-1.
  - Walidacja fastresume naprawiona w dwóch miejscach. Upstream ignorował niezgodny hash (`Ok(false)`). Dodatkowo sprawdzany jest ostatni deklarowany fragment każdego pliku, co wykrywa obcięte i usunięte pliki.
- **Rdzeń:**
  - Przywracanie torrentów, zanim `start` zwróci sterowanie. Polityka `owns_files` jest zachowana: nigdy nie przejmujemy cudzych plików.
  - Każda zmiana stanu jest utrwalana.
  - Liczniki ratio bez podwójnego liczenia przez pauzy i restarty.
  - `settings()` i `update_settings()` w silniku.
  - Kolejność zamykania gwarantuje zapis bitfieldu.
- **`src-tauri`:** ustawienia z bazy silnika. Usunięty skrót „w pamięci” z E4.

## Wyniki (uruchomione 2026-11-26)
- `npm run check`: **All checks passed**.
  - Rust: 77 testów jednostkowych, 10 `core_e2e`, test zabijania, 4 testy restartu.
  - UI: 16 testów.
  - Clippy `-D warnings` czysty.
- Fork: `cargo test -p librqbit`, **81 passed, 0 failed**.
- **Test zabijania procesu** (kryterium akceptacji E6), z włączonym fastresume:
  - 64 MiB, 5 twardych zabić (`TerminateProcess`) przy 12, 30, 45, 62 i 80%;
  - po każdym restarcie brak błędu, postęp nie mniejszy niż deklarowany w bitfieldzie i większy od zera;
  - na końcu dane **identyczne bajt w bajt**;
  - PASS w 2 niezależnych przebiegach (osobno i w `npm run check`).
- Eksperyment agenta z zabiciami po pierwszym zapisie bitfieldu: 10 na 10 zabić, wznowienie dokładnie od bitfieldu.

## Znalezione i naprawione błędy
1. **Fastresume ufał uszkodzonym danym** (upstream librqbit). Niezgodny hash w spot-checku nie odrzucał bitfieldu. Naprawione i pokryte testem, który bez poprawki pada.
2. **Bitfield zapisywany po odrzuceniu** (upstream). Naprawione.
3. **Przepełnienie `last_one()` w bitvec 1.1.1** na pustym bitfieldzie, w buildzie debug. Wykrył je test zabijania, a skutkiem był torrent zawieszony w stanie „Sprawdzanie”. Naprawione (wiersz 12).
4. **Pusty bitfield kasował postęp.** Po zabiciu przed pierwszym zapisem start szedł od zera, choć na dysku było 8,7 MB zweryfikowanych danych. Teraz pusty bitfield oznacza pełne sprawdzenie (wiersz 13).
5. **Niestabilny test ze spike'u:** wynikał z założeń czasowych w teście, a nie z błędu silnika. Naprawiony bez ponawiania prób.

## Koszt
- fsync na każdy fragment: ok. +22% czasu w małych testach e2e (fragmenty 32 KiB, debug). Benchmark 3 GiB **niejednoznaczny**, bo szum dysku był większy niż efekt. Na dyskach HDD i przy małych fragmentach koszt może być wyraźny. Do pomiaru w E10.

## Ryzyka i ograniczenia
- Zapis bitfieldu przy zamykaniu jest „best effort” (do 500 ms). Pominięcie go nie psuje danych, tylko powoduje ponowne pobranie części fragmentów.
- Wyniki pełnego sprawdzenia nie są fsyncowane przed zapisem bitfieldu. Przy zaniku zasilania w tym oknie bitfield może deklarować dane, które nie dotarły na dysk. Wymaga hooka sync dla całego storage (zmiana traitu). Zaplanowane do E10.
- Wąski wyścig `delete` z flusherem może zostawić nieaktualny bitfield. Walidacja z wiersza 9 łagodzi skutki. Nieprzetestowane.
- Norton 360 jednorazowo zablokował binarkę testową podczas równoległych buildów trzech agentów. Przy pojedynczym buildzie tego nie powtórzyłem (77 testów przeszło). Do obserwacji.
- Dwie instancje aplikacji na tej samej bazie nie są blokowane. Do zrobienia w E7 lub E11 (single-instance).

## Następny krok
QA E6, potem integracja E7 (kill-switch VPN w rdzeniu i UI, uTP, kolejka, limity, seedowanie) i E8 (DeepGuard w rdzeniu i UI).
