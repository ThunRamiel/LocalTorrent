# E10: Kampania QA przed BETA. Plan i macierz testów

- **Data:** 2026-11-27
- **Wykonawca:** `qa-engineer`
- **Baza:** main `dcd3d1b`, `CARGO_TARGET_DIR=C:/ltt/e10`
- **Status:** pierwszy przebieg. Testy automatyczne dodane (pliki `crates/engine/tests/e10_*.rs`), wyniki w sekcji „Wyniki”. Interop, dysk pełny, 24 h, AV i VPN czekają na zgodę właściciela.

## Macierz

| # | Obszar | Pokryte już | Brakuje | Jak testuję | Kryterium zaliczenia |
|---|---|---|---|---|---|
| 1 | Interop qBittorrent | nic (testy używają tylko librqbit jako drugiej strony) | wszystko | ręcznie/skrypt, sekcja „Interop” niżej; WebUI qBittorrenta na 127.0.0.1 do sterowania | oba kierunki kończą się, pliki identyczne (SHA-256), brak `hash_failed_pieces`, brak rozłączeń w pętli; BEP 6/choke działa (seed qB nas dławi i odblokowuje) |
| 2 | Interop Transmission | nic | **Transmission nie jest zainstalowany** (sprawdzone: brak w Program Files i w rejestrze uninstall; jest tylko qBittorrent 5.3.1 w `C:\Program Files\qBittorrent`) | jak 1, po instalacji przez właściciela (Transmission 4.x, `transmission-daemon` + `transmission-remote` z instalatora MSI) | jak 1 |
| 3 | uTP | silnik słucha `TcpAndUtp` (`core/mod.rs:1969`); brak testu end-to-end | test z seederem tylko-uTP | **nowy** `e10_utp.rs::downloads_from_utp_only_seeder` (seeder librqbit `ListenerMode::UtpOnly`, loopback); w interop: qB z „uTP only” | pobranie kończy się, wszyscy partnerzy mają `connection = "utp"`, pliki identyczne |
| 4 | Uszkodzone kawałki / kłamiący partner | licznik `hash_failed_pieces` istnieje (§8 p. 5), test tylko `== 0` (`core_e2e.rs::torrent_file_download_pause_resume_remove`); vendor `e2e_scheduler.rs` (wstrzykiwanie błędów zapisu) | partner, który rozgłasza wszystkie kawałki i wysyła złe bajty | **nowy** `e10_corruption.rs`: kłamca + uczciwy seeder; sam kłamca przez 40 s | kawałki od kłamcy odrzucone i pobrane ponownie, wynik identyczny bajt w bajt; z samym kłamcą 0 B zweryfikowanych, 0 B w bitfieldzie, brak stanu Error |
| 5 | Kill w trakcie pobierania | `kill.rs::kill_during_download_never_corrupts_data` (5 kill-i, TerminateProcess) | — | bez zmian, wchodzi do regresji | jak w E6 |
| 6 | Kill w trakcie Checking | brak | kill w trakcie sprawdzania istniejących plików | **nowy** `e10_kill_check.rs`: 256 MiB z jednym uszkodzonym kawałkiem, 3 kill-e w 15/40/65 % sprawdzania | po ostatnim restarcie zweryfikowane dokładnie wszystko oprócz uszkodzonego kawałka; bajty pliku niezmienione; brak Error |
| 7 | Kill w trakcie kwarantanny | `e8.rs::interrupted_quarantine_move_is_repaired_at_start` (symulowany crash po kopii między wolumenami) | prawdziwy kill procesu w trakcie przenoszenia | plan: dziecko jak w `kill.rs` ze skanerem testowym (`ScanHook`) oznaczającym plik 200 MiB jako Malicious, kwarantanna na innym wolumenie niż `save_path` (wymaga drugiego wolumenu, patrz p. 8), kill w losowym momencie kopii | po restarcie: dokładnie jedna kopia pliku (oryginał albo kwarantanna), rekord zgodny z sha256, żaden plik nie zniknął |
| 8 | Dysk pełny | mapowanie kodów 112/39 → `storage.disk_full` (`api/error.rs:67`); brak testu end-to-end | wszystko | propozycja niżej (VHDX 64 MiB). **Nie tworzę dysków bez zgody** | torrent większy niż wolne miejsce przechodzi w `Error(storage.disk_full)`; żaden kawałek nie jest oznaczony jako zweryfikowany bez zapisu; po zwolnieniu miejsca `resume` kończy pobieranie, pliki identyczne; aplikacja nie panikuje |
| 9 | Ścieżki w .torrent (§8.4) | unit: `core/paths.rs::rejects_unsafe_components`, `joined_path_stays_under_base`, `overlong_full_path_is_rejected`; e2e: `core_e2e.rs::unsafe_paths_are_rejected_before_any_file_is_created` (`C:`, `CON`, `con.txt`, `a:b`, `trailing.`), `colliding_paths_are_rejected`, `junction_inside_save_path_is_rejected` | e2e dla `..`, `\abs`, `/abs`, UNC, ADS, `::$DATA`, `NUL`, `COM1.log`, `aux\`, spacja/kropka na końcu, `*`, znaki sterujące, długi komponent, ścieżka > 32 767; **trasa magnet** (metadane od partnera) | **nowy** `e10_paths.rs`: 18 przypadków przez `.torrent`, 7 przez magnet z fałszywym partnerem BEP 9 | każdy przypadek odrzucony (`storage.path_invalid` albo `input.invalid`), magnet kończy w `Error(storage.path_invalid)`, w `save_path` nie powstaje żaden plik |
| 10 | Duże torrenty (wiele plików) | brak | 5 000 plików | **nowy** `e10_many_files.rs` (5 000 plików 0,5–3,5 KiB, 100 katalogów) | pobranie ≤ 300 s, restart do Seeding ≤ 60 s bez partnerów (debug build), pliki identyczne |
| 11 | 24 h soak | brak | wszystko | plan niżej | brak wzrostu pamięci > 20 % po 2 h rozgrzewki, brak wzrostu uchwytów, brak Error, ratio i liczniki zgodne po restarcie |
| 12 | DeepGuard z prawdziwym AV | AMSI sprawdzone z Nortonem w E8 (raport E8); testy używają `use_antivirus = false` | pobranie EICAR przez aplikację end-to-end | plan niżej, **wymaga zgody właściciela** (Norton zaalarmuje) | AMSI zgłasza EICAR, plik w kwarantannie, raport widoczny w UI, brak twierdzenia „bezpieczny”; Norton nie usuwa pliku przed nami albo zdarzenie jest poprawnie raportowane (`storage.blocked_by_av`) |
| 13 | P2P zablokowane na VPN właściciela | `p2p.rs` (5 testów: odpalenie raz, restart timera, seeder, tracker, kill switch) | prawdziwy VPN | plan niżej, **uruchamia właściciel** | baner `network.p2p_blocked` po ~150 s na serwerze bez P2P; `network.p2p_ok` po przełączeniu na serwer P2P; brak fałszywego alarmu na serwerze P2P przez 30 min |
| 14 | UI smoke w prawdziwej aplikacji Tauri | testy frontendu/komend (E4–E8) | ręczny przebieg | lista niżej; **nie uruchamiam GUI bez informacji** | wszystkie kroki listy bez błędu w konsoli i w logu |

## Interop: konfiguracja (czeka na zgodę, nic nie uruchomiono)

Wspólne zasady:
- Tylko loopback `127.0.0.1`. DHT, LSD, UPnP/NAT-PMP, PeX wyłączone po obu stronach; trackerów publicznych brak.
- Dane testowe: własne torrenty (`data()` z `tests/common`, 3 pliki: 64 MiB, 1 MiB, 17 B; kawałek 256 KiB i 16 KiB), nic z internetu.
- Katalog roboczy: `C:\ltt\interop\{qb,tr,lt}\…`, usuwany po teście.

**qBittorrent 5.3.1** (`C:\Program Files\qBittorrent\qbittorrent.exe`, GUI; brak `-nox` na Windows):
- Osobny profil, żeby nie ruszyć profilu właściciela (`%APPDATA%\qBittorrent` istnieje i jest używany): `qbittorrent.exe --profile=C:\ltt\interop\qb\profile --configuration=e10 --webui-port=18080 --torrenting-port=16881 --skip-dialog=true`.
- Przed startem wpisuję do `C:\ltt\interop\qb\profile\qBittorrent_e10\config\qBittorrent.ini`: `Session\Interface`=loopback, `Session\DHTEnabled=false`, `Session\LSDEnabled=false`, `Session\PeXEnabled=false`, `Session\Port=16881`, `Network\PortForwardingEnabled=false`, `WebUI\Address=127.0.0.1`, `WebUI\LocalHostAuth=false`, `Session\BTProtocol` = TCP / uTP / Both zależnie od przebiegu, `Session\Encryption` = 0 (preferuj) i osobny przebieg z 1 (wymuś).
- Sterowanie przez WebUI API (`/api/v2/torrents/add`, `/info`) z PowerShella, bez klikania.
- Uwaga: qBittorrent i właściciela instancja nie mogą działać równocześnie z tym samym profilem; z osobnym `--profile` mogą (inna blokada instancji). Proszę jednak o zamknięcie qB właściciela na czas testu, żeby wykluczyć pomyłki.

**Transmission** (po instalacji): `transmission-daemon -f -g C:\ltt\interop\tr\config -w C:\ltt\interop\tr\dl -p 19091 -P 51413 -r 127.0.0.1 --no-dht --no-lpd --no-portmap --allowed 127.0.0.1`, sterowanie `transmission-remote 127.0.0.1:19091`. Bez GUI.

**LocalTorrent:** test integracyjny `crates/engine/tests/e10_interop.rs` (`#[ignore]`, uruchamiany ręcznie, port w env `LT_INTEROP_PEER`), silnik z `listen_ip=127.0.0.1`, port 16900, `dht=false`, `use_antivirus=false`.

Przebiegi (każdy: TCP, potem uTP-only, potem szyfrowanie wymuszone po stronie obcego klienta):
1. **Oni seedują → my pobieramy** (.torrent): qB/Tr dostaje torrent i dane, my `add(TorrentFile, initial_peers=[127.0.0.1:16881])`. Sprawdzam SHA-256, `hash_failed_pieces == 0`, czas.
2. **My seedujemy → oni pobierają:** seedujemy z silnika, oni dostają `.torrent` i dodają peer ręcznie (qB: `/api/v2/torrents/addPeers`, Tr: `transmission-remote -t N --add-peer` nie istnieje → Tr przez lokalny tracker, p. 3).
3. **Magnet przez lokalny tracker:** minimalny HTTP tracker na `127.0.0.1:16969` (jest już w `tests/p2p.rs::http_tracker`, rozszerzę o listę partnerów); magnet z `tr=http://127.0.0.1:16969/announce`, DHT wyłączone. Oba kierunki, sprawdza ut_metadata (BEP 9) i przy okazji §8.4 po stronie magnetu.
4. **Rój mieszany:** qB + Tr seedują częściowo (po 50 % różnych kawałków), my pobieramy całość: sprawdza BEP 6/choke, rarest-first, wiele źródeł.
5. **Restart w trakcie:** kill naszego procesu w 50 %, restart, dokończenie od obcego klienta.

Kryterium: wszystkie przebiegi kończą się, pliki identyczne, 0 hash fail, żaden klient nie banuje drugiego (log qB `Peer banned`, Tr `banned`).

## Dysk pełny: propozycja (czeka na zgodę)

Opcja A (preferowana): **VHDX 64 MiB** dynamiczny, zamontowany jako folder (bez litery dysku): `New-VHD -Path C:\ltt\e10\full.vhdx -SizeBytes 64MB -Dynamic`, `Mount-VHD`, `Initialize-Disk`, `New-Partition -UseMaximumSize`, `Format-Volume NTFS`, `Add-PartitionAccessPath -AccessPath C:\ltt\e10\fullmnt`. Wymaga administratora. Na Windows 11 Home nie ma cmdletów Hyper-V, więc w praktyce `diskpart` skrypt `create vdisk file=… maximum=64 type=expandable` / `attach vdisk` / `create partition primary` / `format fs=ntfs quick` / `assign mount=…`. Sprzątanie: `detach vdisk`, usunięcie pliku. Nie dotyka istniejących partycji.

Opcja B (bez administratora, słabsza): **quota NTFS** na katalogu nie istnieje (quota jest per wolumen i per użytkownik, wymaga admina) — odpada. Folder z FSRM to Windows Server — odpada.

Opcja C (bez dysku): wstrzyknięcie błędu 112 w warstwie storage przez test jednostkowy — tylko mapowanie, nie prawdziwe zachowanie librqbit; już częściowo pokryte.

Test po zgodzie (`e10_disk_full.rs`, `#[ignore]`, ścieżka mount w env): torrent 100 MiB do folderu na VHDX 64 MiB → oczekuję `Error(storage.disk_full)`, bitfield nie twierdzi więcej niż zapisano, potem `save_path` zwalniam (usuwam plik-wypełniacz) i `resume` kończy. Osobno: dysk pełny podczas zapisu SQLite (data_dir na VHDX) → komunikat, brak uszkodzenia bazy (`PRAGMA integrity_check`).

## 24 h soak: plan

- Release build aplikacji, `data_dir` osobny. Zestaw: 3 własne torrenty seedowane z lokalnych librqbit (wolny limit 2 MiB/s, kill i restart seedera co 30 min skryptem), 1 legalny torrent publiczny (Debian netinst, jak w E-real) seedowany do ratio 2, kolejka 5 pobrań z limitem 2 aktywnych.
- Co 5 min logger PowerShell: `WorkingSet64`, `HandleCount`, liczba wątków procesu, rozmiar `data_dir`, liczba zdarzeń błędu w logu `tracing`.
- Raz na godzinę: pause/resume wszystkiego, raz na 6 h: zamknięcie i start aplikacji.
- Wynik: wykres pamięci/uchwytów, lista błędów. Kryterium jak w macierzy p. 11.

## DeepGuard z prawdziwym AV (EICAR): plan, wymaga zgody

- Zasady: nie dodajemy wykluczeń w Nortonie, nie wyłączamy go. EICAR powstaje dopiero w chwili testu (właściciel wkleja 68-bajtowy ciąg do pliku), usuwany zaraz po.
- Przebieg: qBittorrent z profilu testowego (patrz Interop) seeduje własny torrent z `eicar.com.txt` + zwykły plik; LocalTorrent (release, `use_antivirus = true`) pobiera przez `127.0.0.1`.
- Możliwe wyniki, oba zaliczają: (a) Norton blokuje plik już po stronie seedera lub naszego zapisu → u nas `storage.blocked_by_av` (kod 225) widoczny w UI, żadnego „bezpieczny”; (b) plik dociera → AMSI (Norton) zgłasza EICAR → kwarantanna, raport w widoku bezpieczeństwa, zwykły plik oznaczony bez fałszywego „100 % bezpieczny”. Każdy inny wynik (brak wykrycia, „bezpieczny”, plik po cichu usunięty bez raportu) to błąd.
- Po teście: usunięcie plików i torrenta, sprawdzenie historii Nortona, wpis do raportu.

## P2P zablokowane na VPN: plan dla właściciela

1. VPN włączony, serwer bez P2P. Start aplikacji, dodanie magnetu Debiana. Oczekiwane: po ~2,5 min baner w pasku stanu i powiadomienie `network.p2p_blocked`, tekst o VPN bez P2P.
2. Przełączenie na serwer P2P (bez restartu aplikacji): pause/resume torrenta → oczekiwane `network.p2p_ok`, baner znika, pobieranie startuje. Zapisać, czy bez pause/resume też znika (znane ograniczenie §12.1).
3. Serwer P2P od startu, 30 min: brak banera.
4. Zrzuty ekranu i fragment logu do raportu.

## UI smoke (prawdziwa aplikacja Tauri)

Dodanie .torrent i magnetu (PL i EN), pauza/wznowienie/usunięcie z plikami i bez, wybór plików, limity prędkości, kolejka (przeciąganie), ustawienia (zapis i restart), widok partnerów, widok bezpieczeństwa z kwarantanną i przywróceniem (skaner testowy), powiadomienie o dysku pełnym (po p. 8), zamknięcie okna i ponowny start (stan zachowany), drugi start odmawia (jedna instancja). Uruchamiam dopiero po informacji.

## Wyniki pierwszego przebiegu

Uruchomione 2026-11-27, debug, `CARGO_TARGET_DIR=C:/ltt/e10`, każdy plik osobno z `--nocapture`. Wszystkie przechodzą; clippy i rustfmt czyste dla nowych plików.

| Test | Wynik | Pomiar |
|---|---|---|
| `e10_corruption::corrupted_pieces_are_rejected_and_redownloaded` | ok | 3,1 s, `hash_failed_pieces=1` z 64 kawałków, bajty identyczne |
| `e10_corruption::liar_only_never_yields_verified_bytes` | ok | (hash_failed, partnerzy) co 5 s: 1,1,1,2,2,2,2,2 / 0 partnerów; 0 B zweryfikowanych, 0 B w bitfieldzie |
| `e10_paths::malicious_torrent_file_paths_are_rejected` | ok | 18/18 odrzucone; `..`, `\abs`, `/abs`, UNC → `input.invalid` (parser librqbit), reszta → `storage.path_invalid` |
| `e10_paths::malicious_magnet_metadata_paths_are_rejected` | ok | 7/7 → `Error(storage.path_invalid)`, żaden plik nie powstał |
| `e10_utp::downloads_from_utp_only_seeder` | ok | 3,1 s, partnerzy tylko `utp` |
| `e10_kill_check::kill_during_checking_never_claims_unverified_pieces` | ok | kill przy 47/108/176 MB z 268 MB; po restarcie brakuje dokładnie 1 kawałka (uszkodzonego), sprawdzanie 0,4 s, bajty niezmienione |
| `e10_many_files::five_thousand_files_download_and_restore` | ok | 5 000 plików / 9,97 MB: add 1,3 s, pobranie 20,7 s, `Engine::start` 7,0 s, do Seeding po restarcie 7,2 s |

Ustalenia:
1. **Kłamiący partner (zachowanie, nie błąd):** po pierwszym złym kawałku librqbit rozłącza partnera (`"i am probably a bogus peer. dying."`, `live/mod.rs` ~2408) i łączy się ponownie dopiero po wykładniczym opóźnieniu (10 s, potem ×6). Nie ma trwałego bana ani liczenia złych kawałków na partnera. Koszt jednego kłamcy: 1 kawałek na próbę połączenia, więc szkoda jest ograniczona. Rój z wieloma kłamcami pod różnymi adresami to dalej 1 kawałek na adres. Rekomendacja (po BETA, niski priorytet): ban adresu po N złych kawałkach na sesję, jak libtorrent.
2. **Wolny start przy wielu plikach (minor, wydajność):** `Engine::start` czeka sekwencyjnie na `restore` każdego torrenta (`core/mod.rs:439-444`), więc torrent z 5 000 plików opóźnia start silnika (i okna aplikacji, jeśli UI czeka na `start`) o ~7 s w debug. Nie zmierzyłem, która część (`prepare`/sprawdzanie linków per plik czy `add_torrent` librqbit) dominuje, ani builda release. Do sprawdzenia przez `bittorrent-core`: pomiar w release; jeśli > 1 s, przywracać w tle po `start`.
3. **Transmission nie jest zainstalowany**, choć roadmapa zakłada oba klienty. Do decyzji właściciela.
4. Brak błędów produktu w pozostałych testach.

## Interop z qBittorrentem: przebieg 2026-11-27 (przerwany przed pierwszym transferem)

Zgoda właściciela przekazana przez sesję główną. Transmission pominięty (niezainstalowany, nic nie instalowano).

Zrobione:
- Test `crates/engine/tests/e10_interop.rs` (`#[ignore]`, uruchamianie: `cargo test -p engine --test e10_interop -- --ignored --nocapture --exact interop_qbittorrent`). Zawiera: klienta WebUI API na surowym HTTP (bez nowych zależności), minimalny tracker HTTP na `127.0.0.1:16969` (compact peers), przebiegi A–D w trzech trybach (qB TCP, qB uTP-only, qB TCP + wymuszone szyfrowanie) i przebieg K (kill procesu potomnego przy 50 %, restart, dokończenie od qB), sprawdzenie SHA-256 każdego pliku po stronie odbierającej. Kompiluje się, clippy czysty. **Nie został uruchomiony** (patrz blokada).
- qBittorrent 5.3.1 uruchomiony z osobnym profilem `C:\ltt\interop\qb\profile` (`--configuration=e10`). Sprawdzone `Get-NetTCPConnection`: nasłuch tylko na `127.0.0.1` (TCP+UDP 16881, WebUI 18080). Log qB: DHT, LSD, PeX OFF.
- Ustalenia konfiguracyjne: qB 5.3.1 **nie uruchamia WebUI bez ustawionych poświadczeń** (log `WebUI: Credentials are not set`), nawet z `LocalHostAuth=false`; trzeba wpisać `WebUI\Username` i `WebUI\Password_PBKDF2` (PBKDF2-SHA512, 100 000 iteracji) do ini. Przy pierwszym starcie qB **pobrał z internetu bazę geolokalizacji IP** (HTTPS, nie P2P); wyłączone potem przez `Connection\ResolvePeerCountries=false`, w kolejnym przebiegu wpisać to przed pierwszym startem.

Blokada (środowisko, nie produkt): budowanie binarki testu wymaga ponownego uruchomienia build-skryptu librqbit (vendor zmieniany równolegle przez innego agenta; librqbit `build.rs` bez `rerun-if-changed` przy wyłączonym `webui`, więc każda zmiana w crate uruchamia go ponownie). Proces `build_script_build.exe` zatrzymuje się w chwili tworzenia (jedyny wątek w stanie `Initialized`, 0 CPU, bez procesów potomnych) na > 10 min, powtarzalnie 4 razy: w `C:/ltt/e10` (nowy exe) **i** w `target/` (stary exe z 26.11, wcześniej działał). Wygląda na wstrzymanie procesu przez AV (Norton); nie ruszałem AV. Procesy zakończone.

Sprzątanie: qBittorrent zamknięty przez `/api/v2/app/shutdown` (PID 20684 nie istnieje, żaden `qbittorrent.exe` nie działa, porty 16881/18080 wolne), `C:\ltt\interop` usunięty.

Do następnego przebiegu: właściciel sprawdza w Nortonie historię/wstrzymane pliki dla `...\build\librqbit-*\out\build_script_build.exe` albo przebieg robimy, gdy nikt nie zmienia `vendor/` (wtedy build-skrypt nie startuje i binarka testu powstaje bez niego).
