# Sieć i VPN

[← Spis treści](README.md)

## Przypinanie ruchu do interfejsu (kill switch)

Jeśli korzystasz z VPN, możesz przypiąć cały ruch BitTorrent do interfejsu sieciowego VPN-a. Wtedy LocalTorrent nigdy nie wyśle danych innym interfejsem, nawet jeśli VPN się rozłączy.

1. Otwórz **Ustawienia → Sieć → Interfejs sieciowy (VPN)**.
2. W polu **Przypnij ruch do interfejsu** wybierz interfejs VPN-a z listy (lista pochodzi z systemu; np. adapter WireGuard/OpenVPN Twojego dostawcy). **Brak — dowolny interfejs** oznacza brak przypięcia.
3. Pojawi się komunikat **Wymagane ponowne uruchomienie**. Zamknij LocalTorrent i uruchom go ponownie (w aplikacji nie ma przycisku restartu).

Po restarcie pasek stanu pokazuje **Przypięto: nazwa adres**. Cały ruch BitTorrent (peery, DHT, trackery) wychodzi tylko przez adres tego interfejsu.

### Co się dzieje, gdy VPN zniknie

- Gdy interfejs zniknie albo zmieni adres, **wszystkie transfery zostają wstrzymane** (kill switch). Zobaczysz komunikat „Interfejs … jest niedostępny. Wszystkie transfery wstrzymano (kill switch).”, a torrenty mają stan **Błąd** z opisem **Interfejs wyłączony**.
- Nic nie jest wysyłane innym interfejsem.
- Jeśli przy starcie aplikacji wybranego interfejsu nie ma, żaden torrent nie wystartuje, dopóki interfejs się nie pojawi.

### Po powrocie interfejsu

Opcja **Wznawiaj automatycznie po powrocie interfejsu** (domyślnie wyłączona):

- **włączona**: transfery wznowią się same, gdy interfejs wróci;
- **wyłączona**: torrenty zostają wstrzymane do ręcznego **Wznów**.

To ustawienie też działa po ponownym uruchomieniu.

### Wskazówka

Jeśli Twój VPN ma specjalne serwery do P2P/torrentów, wybierz taki serwer. Wiele VPN-ów na zwykłych serwerach blokuje ruch BitTorrent i wtedy nic się nie pobiera (zob. [Rozwiązywanie problemów](rozwiazywanie-problemow.md#brak-połączeń-p2p--sprawdź-vpn)).

## Ograniczenia

- **DNS:** zapytania o nazwy trackerów (i serwerów startowych DHT) idą przez systemowy resolver Windows i mogą ominąć VPN. Sama transmisja BitTorrent idzie przez VPN, ale nazwa trackera może być widoczna dla Twojego dostawcy DNS. Tak samo działa qBittorrent.
- **UPnP i LSD:** przypięcie wyłącza UPnP (automatyczne przekierowanie portu w routerze) i wykrywanie peerów w sieci lokalnej (LSD).
- **Tylko IPv4 lub tylko IPv6:** po przypięciu do adresu IPv4 sesja działa wyłącznie przez IPv4.
- **Zaawansowane:** jeśli ręcznie włączyłeś w Windows opcję „WeakHostSend” na fizycznej karcie sieciowej, ruch mógłby nią wyjść. LocalTorrent zapisuje wtedy ostrzeżenie w logu. Domyślnie ta opcja jest w Windows wyłączona.

## Pozostałe ustawienia sieci

W **Ustawienia → Sieć** znajdziesz też:

- **Port nasłuchu** (domyślnie 50413),
- **DHT**: wyszukiwanie peerów bez trackera (domyślnie włączone),
- **UPnP**: automatyczne przekierowanie portu w routerze (domyślnie włączone; niedostępne przy przypięciu).

Wszystkie ustawienia w sekcji **Sieć** działają po ponownym uruchomieniu aplikacji. PEX (wymiana peerów) jest zawsze włączony.

Dalej: [Rozwiązywanie problemów](rozwiazywanie-problemow.md)
