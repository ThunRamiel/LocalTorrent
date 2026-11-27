# Rozwiązywanie problemów

[← Spis treści](README.md)

## „Brak połączeń P2P – sprawdź VPN”

**Objawy:** na pasku stanu widać **Brak połączeń P2P – sprawdź VPN**, pojawia się komunikat „Od kilku minut nie udało się połączyć z żadnym trackerem, węzłem DHT ani peerem…”. Często magnet stoi w stanie **Metadane…** z 0 peerów, a pobieranie nie rusza.

LocalTorrent pokazuje to ostrzeżenie, gdy przez ok. 2,5 minuty aktywnej pracy nie odpowiedział żaden tracker, węzeł DHT ani peer.

**Najczęstsza przyczyna: VPN bez obsługi P2P.** Wiele VPN-ów na zwykłych serwerach po cichu blokuje ruch BitTorrent (strony WWW działają, torrenty nie). Co zrobić:

1. **Przełącz się na serwer P2P swojego VPN-a** (często oznaczony jako „P2P” lub „torrent”). To najlepsze rozwiązanie.
2. Albo **wyłącz VPN**. Pamiętaj: wtedy Twój prawdziwy adres IP będzie widoczny dla innych uczestników sieci BitTorrent.
3. Jeśli przypiąłeś ruch do interfejsu VPN, zmiana serwera zwykle zmienia adres interfejsu: LocalTorrent wstrzyma wtedy transfery (kill switch) i potem użyje nowego adresu. Bez opcji **Wznawiaj automatycznie po powrocie interfejsu** kliknij następnie **Wznów**. Jeśli VPN po zmianie serwera używa innego interfejsu, wybierz go w ustawieniach i uruchom aplikację ponownie (zob. [Sieć i VPN](siec-i-vpn.md)).

**Inne możliwe przyczyny:**

- **Zapora** (Windows lub innego programu zabezpieczającego) blokuje LocalTorrent. Sprawdź, czy aplikacja ma dostęp do sieci.
- **Dostawca internetu lub sieć firmowa/szkolna/hotelowa** blokuje BitTorrent.
- Torrent po prostu nie ma teraz żadnych seedów ani peerów. Wtedy pomaga tylko czekanie albo inne źródło.

Gdy połączenia wrócą, zobaczysz „Połączenia BitTorrent znów działają.”

### Magnet „wisi” na metadanych

Magnet potrzebuje od peerów listy plików. Jeśli w 10 minut żaden peer jej nie prześle, torrent przechodzi w **Błąd** (**Brak metadanych**). Najpierw sprawdź powyższe przyczyny (VPN!), potem kliknij **Wznów** albo **Spróbuj ponownie**.

## „Brak folderu pobierania”

**Objawy:** baner „Brak folderu …. Zatrzymane torrenty: N. Podłącz dysk ponownie, a potem wznów.”, torrenty w stanie **Błąd** z opisem **Brak folderu**.

Folder zapisu zniknął, najczęściej dlatego, że odłączyłeś dysk zewnętrzny lub sieciowy albo zmieniła się jego litera.

1. Podłącz dysk ponownie (z tą samą literą dysku).
2. Kliknij **Wznów** przy torrentach.

## LocalTorrent już działa

Jednocześnie może działać tylko jedna kopia LocalTorrent (obie korzystałyby z tej samej bazy danych). Jeśli uruchomisz aplikację drugi raz, druga kopia się nie uruchomi, a w logu pojawi się błąd `storage.file_locked`.

- Sprawdź pasek zadań. Jeśli okna nie widać, poszukaj procesu LocalTorrent w Menedżerze zadań.
- Jeśli poprzednia kopia „zawisła”, zakończ ją w Menedżerze zadań i uruchom aplikację ponownie.

Ten sam kod (**Plik w użyciu**) może pojawić się przy torrencie, gdy inny program trzyma otwarty jego plik (np. odtwarzacz wideo albo antywirus). Zamknij ten program i kliknij **Wznów**.

## Peery, które wymagają szyfrowania

LocalTorrent nie obsługuje jeszcze szyfrowania protokołu BitTorrent (MSE/PE). Peery ustawione na „wymagaj szyfrowania” nie połączą się z LocalTorrent. Zwykle to niewielka część roju, ale przy torrentach z bardzo małą liczbą peerów może to mieć znaczenie. To znane ograniczenie.

## Antywirus blokuje nowe pliki

Antywirus z ochroną w czasie rzeczywistym może zablokować, wstrzymać lub usunąć plik w trakcie zapisu albo zaraz po pobraniu. Wtedy:

- przy torrencie pojawia się **Zablokował antywirus** („Antywirus zablokował lub usunął ten plik.”),
- w raporcie DeepGuard plik ma wynik **Nie skanowano** z powodem „Plik został zablokowany lub usunięty, zwykle przez antywirusa.”

Co zrobić:

1. Sprawdź historię/kwarantannę swojego antywirusa: zobaczysz, co i dlaczego zablokował.
2. Jeśli antywirus uznał plik za groźny, najbezpieczniej go nie przywracać.
3. Jeśli jesteś pewien, że to fałszywy alarm, zgłoś go producentowi antywirusa i postępuj zgodnie z jego instrukcją. Potem kliknij **Wznów**; brakujące fragmenty zostaną pobrane ponownie.

LocalTorrent nigdy nie wyłącza ani nie omija Twojego antywirusa.

## Inne błędy

| Komunikat | Co zrobić |
|---|---|
| **Pełny dysk** | Zwolnij miejsce, potem **Wznów**. |
| **Brak uprawnień** | Wybierz folder, do którego masz prawo zapisu (np. w swoim profilu). |
| „Torrent zawiera niebezpieczną ścieżkę pliku i został odrzucony.” | Torrent próbował zapisać plik poza folderem docelowym lub z niedozwoloną nazwą. To ochrona, nie błąd aplikacji. |
| „Torrenty wyłącznie BitTorrent v2 nie są jeszcze obsługiwane.” | Potrzebna jest wersja v1 lub hybrydowa tego torrenta. |
| „Ten torrent jest już na liście.” | Torrent o tym info-hashu już jest dodany. |
| „Nieoczekiwany błąd. Szczegóły są w logu.” | Zajrzyj do logów (zob. [Prywatność](prywatnosc.md#logi)) i zgłoś problem. |

Jeśli przy błędzie widać pole **Szczegóły techniczne**, dołącz jego treść do zgłoszenia problemu.

Dalej: [DeepGuard i kwarantanna](deepguard.md)
