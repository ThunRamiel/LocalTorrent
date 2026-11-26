# E3: Utwardzenie silnika. Raport

- **Data:** 2026-11-26
- **Status:** PASS
- **Wykonawca:** agent `bittorrent-core`; weryfikacja: agent `qa-engineer` (APPROVE WITH CHANGES, poprawki wdrożone) oraz przegląd i clippy w głównej sesji
- Powiązane: [[contracts]], `vendor/rqbit/VENDOR.md`, [[ADR-0001-bittorrent-engine]]

## Patche w forku (VENDOR.md, wiersze 2–5)
| # | Zmiana | Efekt |
|---|---|---|
| 2 | Hook storage `on_piece_completed` wywoływany **przed** oznaczeniem fragmentu jako posiadanego; błąd jest fatalny dla torrenta | Fragment odrzucony przez storage nigdy nie zostanie zapisany jako „mam”. Wcześniej błąd szedł tylko do logu debug i pobieranie trwało dalej. |
| 3 | Licznik `hash_failed_pieces` w publicznych statystykach | Widoczność uszkodzonych danych od peerów (UI, E9) |
| 4 | Panika w tasku peera zamieniana na zwykły błąd peera (`catch_unwind`) | Przed poprawką pobieranie z jednego źródła **zawieszało się** (zmierzone: timeout 120 s). Teraz fragmenty wracają do kolejki, a peer łączy się ponownie. |
| 5 | Błędy `accept` podczas zamykania sesji logowane na debug | Koniec serii fałszywych ostrzeżeń „dispatcher dead” |

Rozmiar: produkcja +64/−16, testy +169/−17. Bez `unsafe`, bez nowych zależności.

## Wyniki (uruchomione)
- Agent: `cargo test -p librqbit` → `68 passed; 0 failed; 6 ignored`, dwukrotnie (było 65, plus 3 nowe testy). Każdy nowy test pada bez swojej poprawki (sprawdzone przez tymczasowe cofnięcie zmian).
- QA niezależnie: `68 passed; 0 failed; 6 ignored`, dwukrotnie; `tests::e2e_scheduler` → `9 passed`. Logi potwierdzają, że obie wstrzyknięte usterki faktycznie zadziałały.
- Główna sesja: `cargo clippy -p librqbit --all-targets` daje wyłącznie 7 ostrzeżeń istniejących wcześniej (nieużywane zależności upstream), zero nowych. `cargo check -p localtorrent` OK.

## Poprawki po QA (wdrożone)
- Doprecyzowany zakres patcha 4: panika między `take_inflight` a werdyktem hasha (ścieżka storage i hasha) nadal może „zgubić” jeden fragment do restartu. Wcześniej i tak by się zawiesiło, więc nie jest to regresja. Wpisane w komentarz kodu i w VENDOR.md.
- Test patcha 2 dowodzi fatalności błędu, ale nie kolejności wywołań. Kolejność sprawdzono przeglądem kodu i tak to zapisano w VENDOR.md.
- **Zabezpieczenie:** `src-tauri` nie skompiluje się z `panic = "abort"`, bo patch 4 wymaga unwind. Dodałem też komentarz w `Cargo.toml`.
- `contracts.md` §8 zaktualizowany: licznik zamiast callbacku, hook przed bitem „have”, oraz notatka dla E6 o stanie fragmentu po błędzie fatalnym.

## Ryzyka
- Licznik hashy resetuje się przy pauzie i wznowieniu (jak inne liczniki sesji).
- Testy działały tylko na loopbacku, na Windows. Brak testów z innymi klientami (E10).
- Dwa testy trwają ok. 10 s każdy (opóźnienie ponownego łączenia upstream).

## Następny krok
E4 jest w toku (agent `bittorrent-core`).
