# DeepGuard i kwarantanna

[← Spis treści](README.md)

DeepGuard sprawdza pobrane pliki, zanim je otworzysz. Nie zastępuje antywirusa, tylko z nim współpracuje. Pliki **nigdy nie są uruchamiane ani otwierane** podczas skanowania.

## Kiedy działa skan

- Automatycznie, gdy wszystkie **wybrane** pliki torrenta zostaną pobrane (opcja **Skanuj torrenty po ukończeniu**, domyślnie włączona). Częściowo pobrane dane nie są oceniane: w trakcie pobierania kolumna DeepGuard pokazuje **Po ukończeniu**.
- Ręcznie: **Skanuj ponownie** (menu torrenta albo zakładka **Bezpieczeństwo**). Działa tylko dla w pełni pobranego torrenta.
- Torrent seeduje normalnie w trakcie skanu.

Ustawienia: **Ustawienia → DeepGuard** (**DeepGuard**, **Skanuj torrenty po ukończeniu**, **Używaj zainstalowanego antywirusa**). Wszystkie są domyślnie włączone.

## Warstwy

Wynik każdego pliku zobaczysz w **Szczegóły → Bezpieczeństwo**, z podziałem na warstwy:

| Warstwa | Co sprawdza |
|---|---|
| **Typ pliku** | Rozpoznaje prawdziwy typ po zawartości (np. **Program Windows (PE)**, **Archiwum ZIP**, **Wideo MP4**) i porównuje go z rozszerzeniem. |
| **Heurystyki** | Podejrzane wzorce: np. program udający film, podwójne rozszerzenie (`film.mp4.exe`), ukryte znaki odwracające kierunek tekstu w nazwie, programy lub skrypty w torrencie, który wygląda na multimedia. |
| **Archiwa** | Zagląda do archiwów ZIP (z limitami głębokości, rozmiaru i liczby plików, żeby „bomba ZIP” nie zawiesiła komputera). Zawartość archiwów RAR i 7z nie jest rozpakowywana. |
| **Reguły YARA** | Dołączony zestaw reguł rozpoznających znane zagrożenia. |
| **Antywirus** | Twój zainstalowany antywirus przez interfejs Windows **AMSI** (np. Norton, Microsoft Defender, ESET). Jeśli AMSI nie działa, a Microsoft Defender jest aktywny, używany jest Defender (`MpCmdRun`). Nazwa wykrytego antywirusa jest w **Ustawienia → DeepGuard** i na pasku stanu (**DeepGuard aktywny · …**). |

**Duże pliki:** z plików większych niż 64 MiB reguły YARA i antywirus dostają tylko pierwsze i ostatnie 16 MiB. Dlatego np. torrenty z filmami zwykle mają wynik „skan częściowy”.

## Co znaczą wyniki

| Wynik (kolumna DeepGuard) | Znaczenie |
|---|---|
| **Po ukończeniu** | Pobieranie trwa; skan nastąpi po jego zakończeniu. |
| **Jeszcze nie skanowano** | Brak raportu, np. gdy automatyczny skan jest wyłączony. Możesz kliknąć **Skanuj ponownie**. |
| **Skanowanie…** | Trwa skan. |
| **Brak zagrożeń** | **Nie znaleziono znanych zagrożeń.** |
| **Brak zagrożeń (częściowo)** | Nie znaleziono znanych zagrożeń, ale nie wszystko dało się sprawdzić (szczegóły w warstwach). |
| **Uwagi** | Drobne uwagi, bez zagrożenia. Warto rzucić okiem. |
| **Podejrzany** | Pliki wyglądają nietypowo. **Nie** są przenoszone do kwarantanny: decyzja należy do Ciebie. Możesz wybrać **Nie pobieraj i nie seeduj tego pliku**. Nie uruchamiaj ich, jeśli nie wiesz, czym są. |
| **Kwarantanna** | Wykryto złośliwy plik i przeniesiono go do kwarantanny. Pozostałe pliki torrenta seedują dalej. |
| **Nie skanowano** | Nie wszystkie warstwy zostały sprawdzone, np. brak działającego antywirusa, antywirus zwrócił błąd, zasady administratora zablokowały skan, plik został zablokowany lub usunięty przez antywirusa. Spróbuj **Skanuj ponownie**. |

Torrent dostaje najgorszy wynik spośród swoich plików, a „Nie skanowano” jest zawsze ważniejsze niż „Brak zagrożeń”. Plik, którego nie sprawdzono, nigdy nie schowa się za zielonym wynikiem.

### „Nie znaleziono znanych zagrożeń” to nie gwarancja

Żaden skaner nie wykrywa 100% zagrożeń. Skanery rozpoznają tylko to, co już znają, a nowe złośliwe oprogramowanie może przejść niezauważone. Prawidłowe sumy kontrolne fragmentów torrenta oznaczają tylko, że plik dotarł bez uszkodzeń, a nie że jest bezpieczny. Uruchamiaj programy wyłącznie z zaufanych źródeł.

## Kwarantanna

Gdy DeepGuard uzna plik za **złośliwy**:

1. Plik zostaje **przeniesiony** (nigdy usunięty) do folderu kwarantanny, bez rozszerzenia, więc nie da się go przypadkowo uruchomić.
2. Plik zostaje odznaczony w torrencie: nie jest seedowany ani pobierany ponownie. Na liście plików ma oznaczenie **W kwarantannie**.
3. Pozostałe pliki torrenta działają normalnie. Jeśli w torrencie nie zostanie żaden inny plik, torrent zostaje wstrzymany.

Folder kwarantanny: `%LOCALAPPDATA%\io.github.localtorrent\quarantine` (zob. [Prywatność](prywatnosc.md#gdzie-są-dane)).
Pliki w kwarantannie **nie** są usuwane razem z torrentem, nawet gdy zaznaczysz **Usuń także pobrane pliki z dysku**. Wpis zostaje w widoku **Kwarantanna** również po usunięciu torrenta (z dopiskiem **(torrent usunięty)**).

### Przywracanie pliku

1. Otwórz widok **Kwarantanna** i kliknij **Przywróć…** przy pliku.
2. Przeczytaj ostrzeżenie i zaznacz **Rozumiem ryzyko i chcę przywrócić ten plik**.
3. Kliknij **Przywróć plik** (albo **Zostaw w kwarantannie**, jeśli się rozmyślisz).

Co się wtedy dzieje:

- Plik wraca na swoje pierwotne miejsce (nic nie zostaje nadpisane; jeśli w tym miejscu jest już inny plik, przywrócenie zostanie odrzucone).
- Plik zostaje z powrotem zaznaczony w torrencie, więc **będzie znowu wysyłany innym**. Jeśli torrent już nie istnieje, plik tylko wraca na dysk.
- Ocena „złośliwy” zostaje w raporcie. Przywrócenie jej nie zmienia.
- Twój antywirus może plik znowu zablokować lub usunąć. To jego prawo; LocalTorrent go nie omija.

## Czego DeepGuard nigdy nie robi

- Nie wyłącza, nie wstrzymuje i nie omija Twojego antywirusa (Microsoft Defender, Norton ani żadnego innego).
- Nie usuwa po cichu żadnych plików.
- Nie uznaje nieznanego pliku automatycznie za złośliwy.
- Nie uruchamia ani nie otwiera skanowanych plików.

Dalej: [Prywatność i bezpieczeństwo](prywatnosc.md)
