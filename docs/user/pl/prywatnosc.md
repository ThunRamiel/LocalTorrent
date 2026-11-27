# Prywatność i bezpieczeństwo

[← Spis treści](README.md)

## Bez chmury, bez telemetrii

LocalTorrent nie ma konta, serwera ani chmury. Nie wysyła statystyk użycia, raportów awarii ani żadnych danych o Tobie lub Twoich torrentach do autorów aplikacji. Nie sprawdza też samodzielnie dostępności aktualizacji (w obecnej wersji nie ma automatycznych aktualizacji).

### Jaki ruch sieciowy wysyła aplikacja

Wyłącznie ruch potrzebny do działania BitTorrent:

- **peery**: połączenia z innymi uczestnikami roju (TCP i uTP), w tym wymiana peerów (PEX);
- **trackery** podane w pliku .torrent lub linku magnet (HTTP, HTTPS, UDP);
- **DHT**: sieć wyszukiwania peerów bez trackera; na start łączy się z publicznymi węzłami `dht.transmissionbt.com` i `dht.libtorrent.org` (DHT wyłączysz w **Ustawienia → Sieć**);
- **zapytania DNS** o nazwy trackerów i węzłów DHT, przez systemowy resolver Windows;
- tylko w sieci lokalnej: **UPnP** (prośba do routera o przekierowanie portu) i **LSD** (wykrywanie peerów w sieci lokalnej), jeśli nie przypiąłeś ruchu do interfejsu.

Pamiętaj, że tak działa każdy klient BitTorrent: Twój adres IP widzą trackery i peery, z którymi się łączysz. Jeśli chcesz go ukryć, używaj VPN-a obsługującego P2P i przypnij ruch do jego interfejsu (zob. [Sieć i VPN](siec-i-vpn.md)).

### Antywirus

DeepGuard przekazuje pliki do skanowania Twojemu zainstalowanemu antywirusowi przez interfejs Windows AMSI (albo przez Microsoft Defender). LocalTorrent sam niczego nie wysyła, ale Twój antywirus może, zgodnie z **własnymi** ustawieniami, przesyłać podejrzane próbki do chmury swojego producenta (np. „ochrona dostarczana z chmury” i „automatyczne przesyłanie próbek” w Microsoft Defender). Te ustawienia znajdziesz w swoim antywirusie. Możesz też wyłączyć opcję **Używaj zainstalowanego antywirusa** w **Ustawienia → DeepGuard**; wtedy wyniki będą oznaczone jako niepełne.

## Gdzie są dane

| Co | Gdzie |
|---|---|
| Pobrane pliki | domyślnie `Pobrane\LocalTorrent` (`%USERPROFILE%\Downloads\LocalTorrent`) albo folder wybrany przy dodawaniu |
| Dane aplikacji | `%LOCALAPPDATA%\io.github.localtorrent\` |
| ↳ baza danych (lista torrentów, ustawienia, raporty DeepGuard) | `localtorrent.db` |
| ↳ stan pobierania (które fragmenty są gotowe) | `fastresume\` |
| ↳ stan DHT | `dht\` |
| ↳ kwarantanna | `quarantine\` |
| ↳ logi | `logs\` |

Aby otworzyć ten folder, wpisz `%LOCALAPPDATA%\io.github.localtorrent` w pasku adresu Eksploratora plików. W tym samym folderze Windows trzyma też dane komponentu WebView2, którym rysowane jest okno aplikacji.

Pobrane pliki nigdy nie są zapisywane w bazie danych, tylko jako zwykłe pliki na dysku.

## Logi

- Folder: `%LOCALAPPDATA%\io.github.localtorrent\logs\`.
- Jeden plik na dzień (`localtorrent.RRRR-MM-DD.log`), przechowywane są pliki z ostatnich 14 dni.
- Logi zostają na Twoim komputerze. Mogą zawierać nazwy torrentów, ścieżki plików i adresy sieciowe, więc zanim komuś je wyślesz (np. zgłaszając błąd), przejrzyj je.
- Zaawansowane: poziom szczegółowości ustawisz zmienną środowiskową `LOCALTORRENT_LOG` (np. `debug`); domyślnie `info`.

## Odinstalowanie

Odinstaluj LocalTorrent z **Ustawienia systemu Windows → Aplikacje**. Pobrane pliki zostają w folderze pobierania. Jeśli chcesz usunąć wszystko, sprawdź po odinstalowaniu, czy folder `%LOCALAPPDATA%\io.github.localtorrent` zniknął, i w razie potrzeby usuń go ręcznie. **Uwaga:** w podfolderze `quarantine\` mogą być pliki uznane za złośliwe.

Dalej: [FAQ](faq.md)
