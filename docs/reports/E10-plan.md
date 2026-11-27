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

## Interop z qBittorrentem: przebieg 2026-11-27 wieczór (po restarcie PC)

Środowisko: qBittorrent 5.3.1, osobny profil `C:\ltt\interop\qb\profile` z ini przygotowanym przed pierwszym startem (tylko `127.0.0.1`, peer 16881, WebUI 127.0.0.1:18080 z lokalnym hasłem, DHT/LSD/PeX/UPnP OFF, `ResolvePeerCountries=false`, `Advanced\updateCheck=false`, AutoRun wyłączony). Log qB: brak pobrania geolokalizacji, nasłuch tylko na loopback. Build w `target/`. Nowe exe testów startowały z opóźnieniem ~25–30 s (wątek `Initialized`), poniżej progu 60 s, bez zawieszeń. Test: `cargo test -p engine --test e10_interop -- --ignored --nocapture interop_qbittorrent` (`LT_INTEROP_MODES=tcp,utp,enc,plain`, `LT_INTEROP_SKIP_K=1` do zawężenia). Dane: 3 pliki (64 MiB, 1 MiB+3 B, 17 B), kawałek 256 KiB; SHA-256 każdego pliku po stronie odbierającej.

| Tryb qB | A: qB seeduje → my (.torrent) | B: my seedujemy → qB (.torrent + addPeers) | C: qB → my (magnet + lokalny tracker) | D: my → qB (magnet + tracker) |
|---|---|---|---|---|
| TCP (szyfrowanie „preferuj”) | PASS, SHA-256 ok, 1,1 s, tcp | PASS, SHA-256 ok, 4,0 s | PASS, SHA-256 ok, 1,8 s | PASS, SHA-256 ok, 2,4 s |
| tylko uTP | **FAIL**: 0 partnerów przez 120 s | PASS, SHA-256 ok, 6,9 s, połączenie `utp` | **FAIL**: `core.metadata_timeout` | PASS, SHA-256 ok, 3,4 s, `utp` |
| TCP, szyfrowanie wymagane | **FAIL** (oczekiwane) | **FAIL** (oczekiwane) | **FAIL** (oczekiwane) | FAIL (w tym przebiegu jeszcze z błędem testu, patrz niżej; nie powtórzony) |
| TCP, szyfrowanie wyłączone | PASS, SHA-256 ok | PASS, SHA-256 ok, 2,7 s | PASS, SHA-256 ok, 1,1 s | PASS, SHA-256 ok, 1,3 s |

K (TCP, qB seeduje z limitem 8 MiB/s, nasz proces zabity przy 50 %): **PASS**, zabity przy 34 340 864 B, restart wznowił od 36 700 160 B, dokończenie od qB, SHA-256 ok, `hash_failed=0`.

Uwagi do przebiegów:
- Wiersz TCP: A z pierwszego pełnego przebiegu (18:2x). W powtórce A miało błąd przygotowania po stronie qB (stary wpis tego samego info-hash po `delete` → 409 i `stalledDL`), to artefakt harnessu, nie produktu. B, C i D z powtórki po poprawkach harnessu.
- Wiersz „tylko uTP”: A i C z obu przebiegów, B i D z powtórki.
- Pierwszy pełny przebieg miał dwa błędy harnessu, poprawione w `e10_interop.rs`: (1) klient HTTP czekał, aż qB zamknie gniazdo (8 s na każde wywołanie WebUI), co zawyżało czasy B/D; (2) librqbit nasłuchujący na loopback ogłasza trackerowi port 4240 (`listen.rs` ~149), więc w D qB nie mógł się z nami połączyć; tracker testowy mapuje 4240 → 16900. Na produkt to nie wpływa, bo aplikacja nie nasłuchuje na loopback. `torrents/add` idzie teraz przez `curl.exe`, a odpowiedź 409 jest akceptowana, bo qB 5.3.1 czasem tak odpowiada na pierwsze dodanie, choć torrent dodaje.

Błędy interop:
1. **Wychodzące uTP do libtorrent nie działa (średni, nasza strona: vendored librqbit/uTP).** Repro: qB z `bittorrent_protocol=2` (tylko uTP), przebieg A albo C: silnik nie zestawia żadnego połączenia, 0 partnerów. Przychodzące uTP od qB działa (B i D, połączenie `utp`), uTP librqbit↔librqbit też działa (`e10_utp.rs`). Skutek: partnerzy dostępni tylko po uTP (część klientów za NAT/CGNAT) są dla nas nieosiągalni. Do zbadania przez `bittorrent-core` (handshake SYN/ST_STATE librqbit-utp vs libtorrent).
2. **Brak szyfrowania MSE/PE (średni dla interop, potwierdzone).** Z qB ustawionym na „wymagaj szyfrowania” nie ma żadnej wymiany w żadnym kierunku. Z domyślnym „preferuj” i z wyłączonym wszystko działa. Część użytkowników i trackerów prywatnych wymaga szyfrowania.
3. **`create_torrent` w librqbit dopisuje dodatkowy hash pustego kawałka, gdy rozmiar jest dokładną wielokrotnością długości kawałka (niski).** Warunek `remaining_piece_length > 0 && length > 0` po pełnym ostatnim kawałku (`create_torrent_file.rs` ~158). libtorrent odrzuca taki plik („not a valid torrent file”), librqbit go toleruje. Aplikacja nie tworzy torrentów, ale torrenty testowe o takich rozmiarach (np. `kill.rs`: 64 MiB / 64 KiB, `e10_kill_check.rs`: 256 MiB / 256 KiB) mają ten nadmiarowy hash. Repro: utworzyć torrent z pliku 512 MiB z kawałkiem 2 MiB, wynik ma 257 hashy zamiast 256.

## Potwierdzenie po poprawkach uTP i MSE (2026-11-27 noc)

Kod: `main` 138f3b5 (poprawka wychodzącego uTP w `stream_connect.rs`, VENDOR wiersz 26; MSE/PE w `mse.rs`, VENDOR wiersz 27; `network.encryption`, domyślnie `prefer`). Środowisko jak w przebiegu wieczornym: qBittorrent 5.3.1, osobny profil `C:\ltt\interop\qb\profile` z ini przed pierwszym startem (tylko `127.0.0.1`, peer 16881, WebUI 127.0.0.1:18080 z lokalnym hasłem, DHT/LSD/PeX/UPnP OFF, `ResolvePeerCountries=false`, `Advanced\updateCheck=false`, AutoRun wyłączony); `Get-NetTCPConnection`/`Get-NetUDPEndpoint`: nasłuch tylko na loopback. Build w `target/`, `CARGO_BUILD_JOBS=6`, bez zawieszeń exe. K pominięty (`LT_INTEROP_SKIP_K=1`). Dane jak wcześniej (64 MiB, 1 MiB+3 B, 17 B; kawałek 256 KiB), SHA-256 każdego pliku po stronie odbierającej: wszystkie zgodne, `hash_failed=0`.

| Tryb (qB / my) | A: qB → my (.torrent) | B: my → qB (.torrent + addPeers) | C: qB → my (magnet + tracker) | D: my → qB (magnet + tracker) |
|---|---|---|---|---|
| qB tylko uTP, szyfr. „preferuj” / my `prefer` | PASS, SHA-256 ok, 36,2 s, `utp` | PASS, SHA-256 ok, 21,2 s, `utp` | PASS, SHA-256 ok, 18,4 s, `utp` | PASS, SHA-256 ok, 3,5 s, `utp` |
| qB TCP, szyfr. wymagane / my `prefer` | PASS, SHA-256 ok, 28,9 s, `tcp` (MSE) | PASS, SHA-256 ok, 15,7 s, `tcp` (MSE) | PASS, SHA-256 ok, 17,5 s, `tcp` (MSE) | PASS, SHA-256 ok, 19,4 s, `tcp` (MSE) |
| qB TCP, szyfr. „preferuj” / my `require` | PASS, SHA-256 ok, 31,3 s, `tcp` (MSE) | PASS, SHA-256 ok, 17,6 s, `tcp` (MSE) | PASS, SHA-256 ok, 18,4 s, `tcp` (MSE) | PASS, SHA-256 ok, 87,7 s, `tcp` (MSE; qB połączył się dopiero po 71 s) |

Wniosek: błędy interop 1 (wychodzące uTP do libtorrent) i 2 (brak MSE/PE) z przebiegu wieczornego są **naprawione**. A i C w trybie uTP to połączenia wychodzące od nas (wcześniej 0 partnerów). Gdy którakolwiek strona wymaga szyfrowania, połączenie musi być RC4, więc PASS potwierdza MSE w obu kierunkach. Czasy pochodzą z buildu debug i nie da się ich porównać z benchmarkiem.

Uwagi:
- Pierwszy przebieg uTP-A: FAIL po stronie przygotowania qB, powtarzalny. Pierwsze `torrents/add` po zmianie `bittorrent_protocol` w `setPreferences` dostaje 409, a qB zostaje w `stalledDL` 0 % bez sprawdzenia danych (ręczny `recheck` → 100 %). To artefakt qB/harnessu, nie produktu. Poprawka w `e10_interop.rs`: jeśli seed nie jest gotowy po 30 s, harness robi `torrents/recheck`. Wynik uTP w tabeli pochodzi z powtórki po tej poprawce (B–D przeszły także w pierwszym przebiegu).
- Ta poprawka powiększyła future testu i debugowy exe padał na `STATUS_STACK_OVERFLOW` na wątku głównym. Wywołania `qb_seeds` są teraz w `Box::pin`. Dotyczy tylko testu.
- Nowa zmienna `LT_INTEROP_OUR_ENC=disabled|prefer|require` w `e10_interop.rs` (domyślnie ustawienie silnika, czyli `prefer`). Test wypisuje `E10_INTEROP our encryption: …`.
- D przy naszym `require` i qB „preferuj”: qB nawiązał połączenie dopiero po 71 s (przy naszym `prefer` 2–3 s). Najpewniej pierwsza próba qB jest jawna, my ją odrzucamy, a qB ponawia z szyfrowaniem dopiero po swoim odstępie ponowień. Niski: dotyczy tylko trybu `require`, a transfer kończy się poprawnie.
- Sprzątanie: qB zamknięty przez `/api/v2/app/shutdown`, żaden `qbittorrent.exe` nie działa, na portach nikt nie nasłuchuje (tylko `TIME_WAIT`), `C:\ltt\interop` usunięty.

## Benchmark lokalny vs qBittorrent

Uruchomione 2026-11-27, za zgodą właściciela. Harness: `crates/engine/tests/e10_bench_qb.rs` (`LT_QB_PID=<pid> cargo test --release -p engine --test e10_bench_qb -- --ignored --nocapture bench_vs_qbittorrent`).

Metoda:
- Seedery: sesje librqbit (vendored, TCP, `127.0.0.1`), jeden wspólny katalog danych. S1: 1 seeder bez limitu. S2: 4 seedery, każdy z limitem wysyłania 8 MiB/s (teoretyczny sufit 32 MiB/s).
- Dane deterministyczne (xorshift, nieściśliwe): plik 536 870 911 B (512 MiB minus 1 B, bo przy równych 512 MiB librqbit tworzy torrent, który qB odrzuca, błąd 3 wyżej) oraz 2 000 plików, razem 209 489 598 B (50–150 KiB, 20 katalogów). Kawałek 2 MiB (domyślny librqbit).
- LocalTorrent: silnik w buildzie release w osobnym procesie potomnym, ustawienia domyślne z choker'em, DHT/UPnP off, AV off. qBittorrent 5.3.1: domyślne ustawienia poza loopback/DHT off oraz `enable_multi_connections_from_same_ip=true`. Bez tej opcji libtorrent łączy się tylko z jednym seederem, bo wszystkie mają ten sam adres IP; w pierwszej próbie S2 qB zajęło to 65,9 s (7,8 MiB/s). Zapisane ustawienia qB: `max_connec=500`, `max_connec_per_torrent=100`, `max_uploads=20`, `max_uploads_per_torrent=4`, `queueing_enabled=false`, `bittorrent_protocol=1` (TCP, zostało po teście interop; seedery i tak mówią tylko TCP), `encryption=0`, `async_io_threads=10`, `hashing_threads=1`, `disk_cache=-1`, `disk_io_type=0`, `preallocate_all=false`.
- Czas: od wywołania `add` do stanu „kompletny, zweryfikowany hashami” (u nas `Seeding`, w qB `progress==1` poza sprawdzaniem). Odpytywanie co 10 ms (u nas w procesie, qB przez WebUI). Za każdym razem świeży stan (nowe katalogi, w qB `delete` z plikami). Kolejność naprzemienna (LT, qB, qB, LT, …), 5 przebiegów na komórkę.
- CPU: `TotalProcessorTime` z `Get-Process`. U nas cały proces potomny w chwili ukończenia, łącznie ze startem silnika. W qB różnica przed/po, łącznie z obsługą ~100 zapytań WebUI na sekundę z naszego odpytywania, więc CPU qB jest zawyżone.
- Maszyna: AMD Ryzen 7 8700F (16 wątków), 32 GB RAM, dysk C:, Windows 11.

| dane | scenariusz | klient | czas s (średnia ± sd) | min / max s | MiB/s (średnia ± sd) | CPU s (średnia ± sd) |
|---|---|---|---|---|---|---|
| 512 MiB | S1: 1 seeder bez limitu | LocalTorrent | 3,09 ± 0,02 | 3,06 / 3,12 | 165,7 ± 1,3 | 3,20 ± 0,15 |
| 512 MiB | S1: 1 seeder bez limitu | qBittorrent | 5,00 ± 0,56 | 4,20 / 5,47 | 103,5 ± 12,3 | 2,82 ± 0,60 |
| 512 MiB | S2: 4 × 8 MiB/s | LocalTorrent | 15,04 ± 0,01 | 15,04 / 15,06 | 34,0 ± 0,0 | 4,44 ± 0,46 |
| 512 MiB | S2: 4 × 8 MiB/s | qBittorrent | 17,65 ± 0,44 | 17,18 / 18,35 | 29,0 ± 0,7 | 3,84 ± 0,49 |
| 2 000 plików | S1: 1 seeder bez limitu | LocalTorrent | 3,51 ± 0,09 | 3,39 / 3,62 | 56,9 ± 1,5 | 2,12 ± 0,07 |
| 2 000 plików | S1: 1 seeder bez limitu | qBittorrent | 5,83 ± 0,38 | 5,46 / 6,34 | 34,4 ± 2,2 | 2,83 ± 0,37 |
| 2 000 plików | S2: 4 × 8 MiB/s | LocalTorrent | 5,94 ± 0,14 | 5,83 / 6,11 | 33,7 ± 0,8 | 2,74 ± 0,15 |
| 2 000 plików | S2: 4 × 8 MiB/s | qBittorrent | 9,84 ± 0,46 | 9,06 / 10,31 | 20,3 ± 1,0 | 2,88 ± 0,11 |

Interpretacja i ograniczenia:
- Na loopback LocalTorrent kończy szybciej we wszystkich czterech komórkach. Część przewagi to stały narzut qB po `add`: w diagnostyce (`probe_qb_connect_delay`) qB był ~2 s w `checkingResumeData`, zanim połączył się z seederem. Przy małych danych waży to najwięcej (2 000 plików: 9,8 s vs 5,9 s w S2).
- W S2 LocalTorrent osiąga ~34 MiB/s, czyli powyżej sumy limitów 32 MiB/s (burst kubełka tokenów w limiterze seederów). Wynik oznacza, że wyciągamy z czterech ograniczonych źródeł tyle, ile dają.
- To nie jest pomiar Internetu: brak opóźnień, strat i różnorodnych partnerów, jeden komputer, seedery librqbit (nie libtorrent). Nie wolno z tego wnioskować o „szybszym od qBittorrenta” w prawdziwych rojach; do tego służy benchmark 2.
- Liczby z jednego wieczoru, n = 5 na komórkę. Logi surowe były w scratchpadzie sesji (nie w repo).

## Benchmark 2 (Internet, Debian netinst): plan, nie uruchomiony

Warunki: VPN wyłączony (decyzja i obecność właściciela), legalny torrent Debiana, dane usuwane po każdym przebiegu. Uruchamia koordynator po zgodzie właściciela.

1. Profil qB `C:\ltt\bench2\qb\profile` (osobny od interop): `Session\InterfaceAddress` puste (wszystkie interfejsy), `Session\Port=16881`, DHT ON, PeX ON, LSD OFF, UPnP OFF (nie ruszamy routera; zapisać, czy port jest dostępny z zewnątrz), `ResolvePeerCountries=false`, `Advanced\updateCheck=false`, WebUI 127.0.0.1:18080 z lokalnym hasłem, reszta domyślna.
2. Torrent: aktualny `debian-*-amd64-netinst.iso.torrent` z `https://cdimage.debian.org/debian-cd/current/amd64/bt-cd/` (nazwa pliku z indeksu katalogu; zapisać wersję i info-hash). Ten sam plik .torrent dla obu klientów.
3. LocalTorrent: wariant harnessu (`bench_internet_debian`, `#[ignore]`, release) jak `real_network.rs`: `listen_port` 16882, DHT ON, UPnP OFF, AV off, katalog `C:\ltt\bench2\lt\<n>`; pomiar od `add` do `Seeding`, potem od razu `remove(delete_files=true)`.
4. qBittorrent: `torrents/add` z plikiem .torrent, pomiar do `progress==1`, potem `torrents/delete` z `deleteFiles=true`.
5. Kolejność LT, qB, LT, qB, LT, qB (3 × każdy), 2 min przerwy między przebiegami, ten sam stan sieci. Zapis: czas, średnia i szczytowa prędkość (próbki co 1 s), liczba partnerów, `hash_failed_pieces`, CPU.
6. Po zakończeniu: zamknięcie qB przez API, usunięcie `C:\ltt\bench2`, sprawdzenie, że żaden proces nie seeduje. Raport w tym pliku: średnia ± sd i min/max. Zastrzeżenie: różne pory i stan roju, więc n = 3 to wskazówka, nie dowód.

Sprzątanie po przebiegu 2026-11-27: qBittorrent zamknięty przez `/api/v2/app/shutdown` (PID 12140 nie istnieje, brak procesów `qbittorrent.exe`), `C:\ltt\interop` usunięty (łącznie z danymi benchmarku).
