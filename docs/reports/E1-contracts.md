# E1: Kontrakty. Raport

- **Data:** 2026-11-26
- **Status:** PASS (dokument zamrożony; kod typów powstaje w E2)
- **Wynik:** [[contracts]] (`docs/architecture/contracts.md`)

## Co zrobiono
- Kontrakt obejmuje API silnika, przepływ dodawania (w tym magnety w tle), lifecycle torrenta i jego mapowanie na librqbit, komendy i zdarzenia Tauri (z `seq` i `resync`), katalog kodów błędów (klucze i18n), integralność danych Core↔Storage, politykę ścieżek na Windows, DeepGuard z kwarantanną, interfejs Smart Transfer, schemat SQLite v1 i ustawienia (z rozróżnieniem „od razu” i „po restarcie”).
- `module-contracts.md`: kwarantannę przypisałem jednoznacznie do DeepGuard. `overview.md` linkuje do kontraktu.

## Weryfikacja
- Niezależny przegląd agenta QA: **APPROVE WITH CHANGES**, 20 uwag (1 blocker, 10 major). Wszystkie zostały wdrożone.
- Najważniejsze twierdzenia QA sprawdziłem sam w kodzie:
  - fastresume wymaga magazynu librqbit (`session.rs:661-690`);
  - `list_only` zwraca bajty torrenta bez tworzenia plików (`session.rs:1315`);
  - storage nigdzie nie wywołuje fsync.
- Testów nie uruchamiano, bo to etap dokumentacji.

## Odkrycia, które zmieniają plan
1. **Fastresume wymaga patcha w E6** (publiczny hook magazynu bitfield i fsync przed zapisem bitu „have”). Do tego czasu każdy start oznacza pełne ponowne sprawdzenie danych: bezpieczne, ale wolne przy dużych torrentach.
2. **VPN kill-switch:** oba warianty (A: IP karty, B: `IP_UNICAST_IF`) wymagają patchy. Spike w E7 wybierze mniejszy. Obowiązuje zasada *fail closed*: bez działającego przypięcia żaden torrent nie startuje.
3. **Ścieżki na Windows:** składnik `C:` całkowicie wychodzi poza katalog zapisu (dotyczy też usuwania plików). Walidacja wchodzi do E4, przed utworzeniem plików.
4. **Defender:** kod wyjścia 2 oznacza „zagrożenie **lub błąd**”, więc wykrycie odczytujemy z treści wyniku. Ochrona w czasie rzeczywistym działa niezależnie od nas i ten przypadek raportujemy osobno.
5. **Kwarantanna:** najpierw odznaczenie pliku w torrencie (inaczej byłby dalej seedowany i pobrany ponownie po restarcie), dopiero potem przeniesienie.
6. Brak przełącznika PEX w silniku. PEX zostaje włączony.

## Ryzyka
- Pełne ponowne sprawdzanie przy każdym starcie aż do E6 (UX, nie integralność).
- Rozmiar patchy E6 i E7 nieznany. Fork rośnie, co zwiększa koszt aktualizacji upstream.
- Założenia jeszcze nieprzetestowane: zachowanie Windows przy przenoszeniu otwartego pliku, MpCmdRun bez uprawnień administratora, routing przy przypięciu do IP VPN. Zaplanowane w E7, E8 i E10.

## Następny krok
E2: szkielet (workspace, Tauri, React, tracing, i18n, skrypt `check`) oraz typy z kontraktu w `crates/engine/src/api/`.
