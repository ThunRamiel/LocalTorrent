# FAQ

[← Spis treści](README.md)

**Czy LocalTorrent jest darmowy?**
Tak. To oprogramowanie open source na licencji Apache-2.0.

**Czy potrzebuję konta albo internetu poza samym BitTorrentem?**
Nie. Aplikacja nie łączy się z żadnym serwerem autorów (zob. [Prywatność](prywatnosc.md)).

**Dlaczego Windows lub antywirus ostrzega przed instalatorem?**
Aplikacja nie ma jeszcze podpisu cyfrowego. Szczegóły: [Pierwsze kroki](pierwsze-kroki.md#ostrzeżenie-smartscreen-lub-antywirusa).

**Gdzie są moje pobrane pliki?**
Domyślnie w `Pobrane\LocalTorrent`. Dokładny folder danego torrenta znajdziesz w **Szczegóły → Przegląd → Folder zapisu**.

**Magnet od dawna pokazuje „Metadane…” i 0 peerów. Co robić?**
Najczęściej to VPN bez obsługi P2P. Przełącz się na serwer P2P albo wyłącz VPN (wtedy Twój IP będzie widoczny). Zob. [Rozwiązywanie problemów](rozwiazywanie-problemow.md#brak-połączeń-p2p--sprawdź-vpn).

**Torrent ma stan „Ukończony” i nic nie wysyła. Czy to błąd?**
Nie: osiągnął cel seedowania. Aby seedować dalej, podnieś cel i kliknij **Wznów** (zob. [Cele seedowania](lista-i-szczegoly.md#cele-seedowania)).

**Dlaczego nie mogę odznaczyć ostatniego pliku?**
Torrent musi mieć wybrany co najmniej jeden plik. Jeśli nie chcesz nic pobierać, wstrzymaj albo usuń torrent.

**Zmieniłem ustawienia sieci i nic się nie zmieniło.**
Ustawienia w sekcji **Sieć** (port, DHT, UPnP, interfejs) działają po ponownym uruchomieniu. Zamknij i otwórz aplikację.

**Czy zamknięcie okna zatrzymuje pobieranie?**
Tak, zamknięcie okna kończy aplikację. Przy następnym uruchomieniu torrenty wracają do stanu sprzed zamknięcia.

**DeepGuard pokazał „Brak zagrożeń”. Czyli plik jest bezpieczny?**
Niekoniecznie. To znaczy tylko „nie znaleziono znanych zagrożeń”. Zob. [DeepGuard](deepguard.md#nie-znaleziono-znanych-zagrożeń-to-nie-gwarancja).

**Dlaczego prawie każdy film ma wynik „Brak zagrożeń (częściowo)”?**
Z plików większych niż 64 MiB sprawdzany jest tylko początek i koniec. Zob. [DeepGuard](deepguard.md#warstwy).

**Czy DeepGuard usunie moje pliki?**
Nie. Pliki uznane za złośliwe są przenoszone do kwarantanny, skąd możesz je przywrócić. Podejrzane pliki są tylko oznaczane.

**Czy mogę wyłączyć DeepGuard?**
Tak: **Ustawienia → DeepGuard**. Twój antywirus nadal będzie działał niezależnie od LocalTorrent.

**Czy LocalTorrent obsługuje szyfrowanie połączeń (MSE/PE)?**
Jeszcze nie. Peery, które wymagają szyfrowania, nie połączą się.

**Czy jest RSS, wyszukiwarka, Web UI albo streaming?**
Nie. Zob. [listę rzeczy, których nie ma](README.md#czego-localtorrent-jeszcze-nie-ma).

**Czy mogę uruchomić dwie kopie aplikacji?**
Nie, działa tylko jedna. Zob. [LocalTorrent już działa](rozwiazywanie-problemow.md#localtorrent-już-działa).
