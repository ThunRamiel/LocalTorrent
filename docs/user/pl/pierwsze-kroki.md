# Pierwsze kroki

[← Spis treści](README.md)

## Instalacja

1. Pobierz instalator LocalTorrent dla Windows (plik `.exe`) i uruchom go.
2. Przejdź przez kolejne kroki instalatora.

### Ostrzeżenie SmartScreen lub antywirusa

LocalTorrent nie ma jeszcze podpisu cyfrowego (code signing). Dlatego:

- **Windows SmartScreen** może pokazać okno „System Windows ochronił ten komputer”. To znaczy tylko tyle, że Windows nie zna jeszcze wydawcy tej aplikacji, a nie że wykryto wirusa. Jeśli pobrałeś instalator z oficjalnego źródła projektu, możesz kliknąć **Więcej informacji → Uruchom mimo to**.
- **Antywirus** (np. Norton) może wstrzymać lub przenieść do swojej kwarantanny nowy, niepodpisany program, zwłaszcza że LocalTorrent sam wywołuje skanowanie antywirusowe plików. Jeśli tak się stanie, sprawdź historię/kwarantannę swojego antywirusa i zdecyduj sam. Jeśli uważasz, że to fałszywy alarm, zgłoś go producentowi antywirusa.

Nie wyłączaj antywirusa, żeby zainstalować LocalTorrent. Aplikacja sama też nigdy go nie wyłącza ani nie omija.

### Zapora Windows

Przy pierwszym uruchomieniu Windows może zapytać, czy pozwolić LocalTorrent na komunikację w sieci. BitTorrent działa najlepiej, gdy inni mogą łączyć się z Tobą, więc zezwolenie przynajmniej dla sieci prywatnych jest rozsądne. Bez tego pobieranie zwykle też działa, ale z mniejszą liczbą peerów.

## Pierwsze uruchomienie

- Pobrane pliki trafiają domyślnie do folderu **`Pobrane\LocalTorrent`** (`Downloads\LocalTorrent` w Twoim profilu). Zmienisz to w **Ustawienia → Ogólne → Domyślny folder pobierania**. Zmiana dotyczy nowych torrentów, istniejące zostają w swoich folderach.
- Język (polski/angielski) i motyw (**Systemowy**, **Jasny**, **Ciemny**) ustawisz w **Ustawienia → Ogólne**.
- Ustawienia zapisują się od razu, nie ma przycisku „Zapisz”.
- Jednocześnie może działać tylko jedna kopia aplikacji (zob. [Rozwiązywanie problemów](rozwiazywanie-problemow.md#localtorrent-już-działa)).

## Dodawanie torrenta

Masz kilka sposobów:

- **Przycisk „Dodaj torrent”** (lub **Ctrl+N**) otwiera okno dodawania. W polu **Źródło** wybierz **Link magnet** albo **Plik .torrent**.
- **Ctrl+V** w dowolnym miejscu okna: jeśli w schowku jest link magnet, od razu otworzy się okno dodawania z wklejonym linkiem.
- **Przeciągnij i upuść** plik `.torrent` w dowolne miejsce okna. Upuścić można tylko pliki `.torrent`.

Pole **Link magnet lub info-hash** przyjmuje link zaczynający się od `magnet:?` albo sam info-hash (40 znaków szesnastkowych lub 32 znaki base32). Adresy `http://…` do plików .torrent nie są obsługiwane: pobierz plik i dodaj go jako **Plik .torrent**.

W oknie dodawania możesz też ustawić:

- **Zapisz do**: folder dla tego torrenta (wpisz pełną ścieżkę; folder musi istnieć).
- **Dodaj wstrzymany**: torrent pojawi się na liście, ale nie zacznie pobierać.
- **Użyj istniejących plików**: jeśli pliki już są w folderze (np. pobrane wcześniej), LocalTorrent je sprawdzi i pobierze tylko brakujące lub uszkodzone fragmenty.

Jeśli w folderze docelowym już jest plik o tej samej nazwie, nic nie zostanie nadpisane. Zobaczysz komunikat **„Plik już istnieje”**: zaznacz **Użyj istniejących plików** albo wybierz inny folder.

### Wybór plików

- **Plik .torrent:** po dodaniu otwiera się zakładka **Pliki**, w której wybierzesz, co pobrać.
- **Magnet:** najpierw trzeba pobrać od peerów metadane (listę plików). Do tego czasu torrent ma stan **Metadane…** i nic nie jest zapisywane na dysku. Pliki wybierzesz potem w zakładce **Pliki**.

Więcej o liście plików: [Lista i szczegóły](lista-i-szczegoly.md#wybór-plików).

## Skróty klawiszowe

| Skrót | Działanie |
|---|---|
| Ctrl+N | Dodaj torrent |
| Ctrl+V | Wklej link magnet (poza polami tekstowymi) |
| Ctrl+R / Ctrl+P | Wznów / Wstrzymaj zaznaczone |
| Ctrl+A | Zaznacz wszystkie na liście |
| Delete | Usuń zaznaczone (z potwierdzeniem) |
| Alt+↑ / Alt+↓ | Przesuń w kolejce |
| ↑ ↓ Home End, Spacja | Poruszanie się po liście, zaznaczanie |
| Shift+F10 lub klawisz menu | Menu akcji dla wiersza |
| Esc | Zamknij szczegóły / odznacz |

Dalej: [Lista i szczegóły](lista-i-szczegoly.md)
