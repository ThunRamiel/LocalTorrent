# Lista i szczegóły

[← Spis treści](README.md)

## Lista torrentów

Każdy wiersz pokazuje m.in. **Nazwa**, **Postęp**, **Stan**, **Pobieranie**, **Wysyłanie**, **Pozostały czas**, **Ratio**, **Peery** i **DeepGuard**. Kliknij nagłówek kolumny, aby sortować. Pole **Szukaj po nazwie** filtruje listę.

Kliknięcie wiersza otwiera panel szczegółów po prawej (zamkniesz go **Esc** lub ×). Zaznaczając kilka torrentów (Ctrl/Shift + klik), dostajesz akcje zbiorcze **Wznów wszystkie** i **Wstrzymaj wszystkie**.

### Stany

| Stan | Znaczenie |
|---|---|
| **Metadane…** | Magnet czeka na listę plików od peerów. Nic nie jest jeszcze zapisywane. |
| **Sprawdzanie** | LocalTorrent sprawdza dane już zapisane na dysku (np. po **Użyj istniejących plików**). |
| **Pobieranie** | Trwa pobieranie wybranych plików. |
| **Seedowanie** | Wybrane pliki są kompletne; torrent wysyła dane innym. |
| **W kolejce** | Czeka na wolny slot (zob. [Kolejka](#kolejka)). |
| **Wstrzymany** | Zatrzymany przez Ciebie (albo przez kill switch). |
| **Ukończony** | Osiągnięto cel seedowania; torrent nie wysyła już danych (zob. [Cele seedowania](#cele-seedowania)). |
| **Błąd** | Coś wymaga Twojej uwagi, np. **Brak folderu**, **Pełny dysk**, **Brak uprawnień**, **Plik w użyciu**, **Zablokował antywirus**, **Brak metadanych**. W szczegółach jest przycisk **Spróbuj ponownie**; **Wznów** też ponawia próbę. |

Po zamknięciu i ponownym otwarciu aplikacji torrenty wracają do stanu, w jakim były.

### Postęp

Pasek postępu dotyczy **wybranych** plików. „Seedowanie” oznacza, że wszystkie wybrane pliki są kompletne, nawet jeśli część plików torrenta odznaczyłeś. W zakładce **Przegląd** zobaczysz też m.in. **Pobrano łącznie**, **Wysłano łącznie**, **Czas seedowania**, **Folder zapisu**, **Nieudane hashe** i **Info-hash**.

### Filtry

| Filtr | Co pokazuje |
|---|---|
| **Wszystkie** | wszystko |
| **Pobierane** | Pobieranie, Metadane… i Sprawdzanie |
| **Seedowane** | Seedowanie |
| **W kolejce** | W kolejce |
| **Ukończone** | Ukończony oraz seedowane torrenty, które mają już wszystkie wybrane pliki |
| **Wstrzymane** | Wstrzymany |
| **Błędy** | Błąd |
| **Bezpieczeństwo** | torrenty z wynikiem DeepGuard wymagającym uwagi: **Uwagi**, **Podejrzany**, **Kwarantanna**, **Nie skanowano** |

## Wybór plików

W zakładce **Pliki** zaznaczasz, które pliki pobierać. Po zmianie pojawia się pasek z przyciskami **Zastosuj** i **Cofnij**.

Zasady:

- **Musi zostać wybrany co najmniej jeden plik.** Ostatniego wybranego pliku nie da się odznaczyć. Jeśli nie chcesz nic pobierać, wstrzymaj albo usuń torrent.
- Odznaczone pliki nie są pobierane ani seedowane. Dane, które już zostały pobrane, zostają na dysku.
- W folderze torrenta mogą pojawić się puste (lub częściowo wypełnione) pliki dla odznaczonych pozycji. To normalne zachowanie silnika BitTorrent: części pliku leżące na granicy z wybranym plikiem muszą być gdzieś zapisane.
- Plików z oznaczeniem **W kwarantannie** nie można zaznaczyć. Najpierw przywróć je w widoku **Kwarantanna** (zob. [DeepGuard](deepguard.md#kwarantanna)).
- Listy plików nie da się zmienić, zanim magnet pobierze metadane, ani w trakcie sprawdzania.

## Kolejka

Kolejka decyduje, które torrenty dostaną wolny slot jako pierwsze. Limity ustawisz w **Ustawienia → Kolejka**:

- **Maks. aktywnych pobierań** (domyślnie 3),
- **Maks. aktywnych seedów** (domyślnie 5),
- 0 = bez limitu.

Torrenty ponad limit czekają w stanie **W kolejce**. Pobierania i seedy mają jedną wspólną kolejność, ale sloty liczone są osobno. Wstrzymane torrenty, torrenty z błędem i sprawdzane nie zajmują slotu. Ukończone torrenty nie są w kolejce.

Kolejność zmienisz w widoku **Kolejka** (**Na początek**, **W górę**, **W dół**, **Na koniec**) albo na liście torrentów skrótem **Alt+↑ / Alt+↓**.

## Cele seedowania

Cel seedowania określa, kiedy torrent przestaje wysyłać dane:

- **Docelowe ratio**: stosunek wysłanych danych do pobranych (np. 1,0 = wysłałeś tyle, ile pobrałeś).
- **Czas seedowania w minutach**.

Gdy torrent osiągnie **którykolwiek** włączony cel, przestaje wysyłać i przechodzi w stan **Ukończony**. Bez żadnego celu torrenty seedują bez końca (to ustawienie domyślne).

**Globalnie:** **Ustawienia → Seedowanie → Cele seedowania**. Zmiany działają od razu.

**Dla jednego torrenta:** **Szczegóły → Opcje → Cel seedowania**:

- **Ustawienia globalne**: torrent używa wartości z ustawień.
- **Własne dla tego torrenta**: wpisz **Ratio** i/lub **Czas (min)**. Uwaga: w obecnej wersji puste pole w tym trybie oznacza „użyj wartości globalnej tego rodzaju”, a nie „bez celu”. Jeśli chcesz mieć pewność, wypełnij oba pola.

Ratio i czas seedowania liczą się przez cały czas życia torrenta (także między uruchomieniami aplikacji).

**Chcesz seedować dalej po osiągnięciu celu?** Najpierw podnieś cel (np. w **Opcje → Własne dla tego torrenta**), potem kliknij **Wznów**. Jeśli wznowisz torrent bez zmiany celu, który wciąż jest osiągnięty, po chwili znowu przejdzie w stan **Ukończony**.

## Limity prędkości

**Ustawienia → Prędkość → Limity prędkości**: osobno dla pobierania i wysyłania, wspólnie dla wszystkich torrentów. Działają od razu. Nie ma limitów dla pojedynczego torrenta.

## Usuwanie

**Usuń…** (menu wiersza, klawisz Delete albo **Opcje → Usuń z listy…**) otwiera potwierdzenie. Domyślnie torrent znika tylko z listy, a pliki zostają. Po zaznaczeniu **Usuń także pobrane pliki z dysku** usuwane są wyłącznie pliki należące do torrenta. Pliki w kwarantannie i pliki, które istniały wcześniej, zostają.

Dalej: [Sieć i VPN](siec-i-vpn.md)
