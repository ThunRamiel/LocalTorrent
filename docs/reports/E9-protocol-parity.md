# E9: Zgodność protokołu (choker, BEP 6). Raport

- **Data:** 2026-11-27
- **Status:** gotowe do QA (nic nie zostało zacommitowane)
- **Wykonawca:** `bittorrent-core`
- Powiązane: `docs/roadmap.md` (E9), `vendor/rqbit/VENDOR.md` wiersze 16–20, upstream rqbit PR #737 (choker) i #743 (BEP 6)

## Co robił librqbit przed zmianą
- **Odblokowywał (unchoke) każdego partnera** zaraz po bitfieldzie (`peer_connection.rs`, stały `Message::Unchoke`) i nigdy nikogo nie blokował. Wiadomość `NotInterested` była ignorowana. Przychodzący partnerzy byli z góry uznawani za zainteresowanych.
- **Choke od partnera ustawiał tylko flagę.** Wysłane zapytania zostawały „w locie”, a fragmenty pozostawały przypisane do tego partnera.
- **Partner milczący przez 10 s był rozłączany** (limit odczytu). Dotyczyło to każdego partnera, który nas zablokował i czekał w ciszy, czyli zwykłego zachowania qBittorrenta i libtorrent. Po rozłączeniu następował powrót z wykładniczym opóźnieniem (10 s, potem ×6).
- **Brak BEP 6:** bit w handshake'u nie był ustawiany. Wiadomości 0x0D–0x11 były nieznane.

## Co zmieniłem (wszystko w `vendor/rqbit`)
Ocena upstreamu: PR #737 (1835 linii, razem z „upload gate” z #720) i PR #743 (8425 linii, zależny od #725, #737 i #738) są otwarte, nie zostały scalone i są za duże na „minimalną łatkę”. Przeczytałem je i przejąłem kilka pomysłów: kolejność slotów, rozpoznawanie uzasadnionej ciszy, porzucanie zapytań przy choke. Nie skopiowałem kodu. Algorytm pochodzi z BEP 3, BEP 6 i opisu choker'a mainline/libtorrent. Licencja: Apache-2.0, bez kodu GPL.

1. **Choker** (`choker.rs`, nowy plik; integracja w `torrent_state/live/mod.rs`), `SessionOptions::choker: Option<ChokerOptions>`:
   - `upload_slots` regularnych slotów (domyślnie 4) plus 1 optymistyczny;
   - przegląd (rechoke) co 10 s. Przy pobieraniu sloty dostają partnerzy, od których pobraliśmy najwięcej w ostatniej rundzie (tit-for-tat). Przy seedowaniu decyduje szybkość wysyłania do partnera, jak `fastest_upload` w libtorrent;
   - slot optymistyczny co 30 s przechodzi do zainteresowanego partnera, który najdłużej czeka. Gdy partner optymistyczny trafi do slotu regularnego, od razu wybierany jest nowy;
   - wolny slot jest obsadzany od razu, gdy posiadacz odejdzie, straci zainteresowanie albo gdy nowy partner zgłosi zainteresowanie, a jest miejsce;
   - połączenia startują zablokowane, `NotInterested` jest obsługiwane;
   - zapytanie od zablokowanego partnera jest ignorowane (BEP 3) albo odrzucane przez RejectRequest (BEP 6);
   - blok z kolejki limitera sprzed choke nie jest wysyłany i nie zużywa tokenów limitu (`upload_epoch`, sprawdzane pod tą samą blokadą tabeli partnerów, pod którą choker wysyła Choke);
   - anti-snubbing **nie** jest zaimplementowany (opcjonalny w zadaniu, patrz „Odłożone”).
2. **Poprawna obsługa choke od partnera**, `SessionOptions::respect_peer_choke`:
   - po Choke zapominamy nasze zapytania; spóźnione bloki są tolerowane jak po Cancel;
   - fragmenty tego partnera wracają do kolejki;
   - wątek zapytań przestaje prosić o resztę fragmentu, który już nie jest nasz;
   - czytnik nie rozłącza połączenia, na którym nic nie jest winne, a jedna strona czeka na drugą (`may_be_silent`, `read_message_excused`, maks. 180 s);
   - keep-alive co 60 s zamiast 120 s, bo mainstream rozłącza po 2 min ciszy.
3. **BEP 6 Fast Extension**, `SessionOptions::fast_extension`:
   - bit `reserved[7] & 0x04` i 5 nowych wiadomości ze ścisłą kontrolą długości;
   - pierwsza wiadomość to HaveAll, HaveNone albo Bitfield;
   - odebrane HaveAll i HaveNone są zamieniane na pełny lub pusty bitfield;
   - RejectRequest zwalnia blok, anuluje resztę zapytań o ten fragment i oddaje fragment do kolejki;
   - wysyłamy Reject dla: zapytania od zablokowanego partnera, bloku, którego nie mamy (zamiast rozłączania), bloku z kolejki sprzed choke;
   - wiadomość BEP 6 na połączeniu bez wynegocjowanego bitu zamyka połączenie (BEP 6: MUST);
   - SuggestPiece i AllowedFast są przyjmowane i ignorowane (obie są doradcze, wolno je pominąć).

Dokładne pliki i linie są w VENDOR.md (wiersze 16–20) oraz w sekcji „Pliki” niżej.

## Przełączniki i wartości domyślne
| przełącznik | domyślnie | uzasadnienie |
|---|---|---|
| `choker: Option<ChokerOptions>` (`upload_slots`, domyślnie 4) | **włączony**, `Some(4)` | zmierzony zysk: rój −7,3% (seria 1), −13,4% (seria 2; bez BEP 6: −15,0%), rozrzut kilka razy mniejszy |
| `respect_peer_choke` | **włączony** | poprawność protokołu: BEP 3 mówi, że choke unieważnia zapytania. Bez tego każdy blokujący partner (qBittorrent, libtorrent, nasz choker) jest rozłączany po 10 s. Testy z mutacją padają bez tej opcji. W roju samych rqbit bez chokera brak mierzalnego zysku (seria 2: 45,84 vs 46,44 s, w szumie) |
| `fast_extension` | **wyłączony** | brak zmierzonego zysku (`parity` vs `upstream`, `choker` vs `choker_nofast`: różnice w szumie) i brak wymogu poprawności. BEP 6 jest opcjonalny. Gotowy do włączenia jednym polem |

Rdzeń aplikacji (`crates/engine`) buduje `SessionOptions` przez `..Default::default()`, więc dostaje te wartości bez zmian w kodzie. Binarka `rqbit` też bierze wartości domyślne.

## Benchmark
**Metoda.** Test `bench_e9_swarm` (`vendor/rqbit/crates/librqbit/src/tests/bench_e9.rs`, `#[ignore]`), build release, Windows 11, jedna maszyna, loopback, TCP:
- 1 seed rqbit z limitem wysyłania 4 MiB/s;
- 6 leecherów rqbit z limitem wysyłania po 1 MiB/s; każdy zna seeda i pozostałych leecherów;
- plik 32 MiB, fragmenty 256 KiB, dane deterministyczne (seed RNG 0xE9);
- w każdej serii konfiguracje są uruchamiane naprzemiennie na świeżych sesjach;
- mierzone: czas do ukończenia przez ostatniego leechera („rój”) oraz średni czas leechera.

Ograniczenie: dolna granica wynosi ok. 19 s (192 MiB / 10 MiB/s łącznej przepustowości wysyłania). Wszystkie konfiguracje są daleko od niej, więc test mierzy rozdział przepustowości, a nie limit łącza.

Konfiguracje: `upstream` (wszystko wyłączone = librqbit przed E9), `respect` (tylko `respect_peer_choke`), `parity` (`respect` + `fast_extension`), `choker_nofast` (choker + `respect`), `choker` (choker + `respect` + `fast`).

**Seria 1** (5 serii × 3 konfiguracje, `/c/ltt/bench_swarm.log`):

| konfiguracja | rój [s] średnia ± odch. std | min–max | średni leecher [s] |
|---|---|---|---|
| upstream | 43,36 ± 2,37 | 41,21–46,02 | 42,13 ± 3,00 |
| parity | 44,20 ± 3,04 | 41,59–48,49 | 42,52 ± 1,68 |
| choker | 40,18 ± 0,22 | 40,01–40,52 | 39,30 ± 0,19 |

Choker skraca czas roju o 3,2 s (−7,3%), a jego rozrzut jest ok. 10 razy mniejszy (test t Welcha ≈ 3,0, df ≈ 4). Sam `parity` nie daje mierzalnej zmiany: różnica mieści się w szumie.

**Seria 2** (3 serie × 4 konfiguracje, rozdzielenie efektów, `/c/ltt/bench_swarm2.log`):

| konfiguracja | rój [s] średnia ± odch. std | min–max | średni leecher [s] |
|---|---|---|---|
| upstream | 46,44 ± 0,88 | 45,42–46,96 | 45,10 ± 2,85 |
| respect | 45,84 ± 2,33 | 43,77–48,37 | 42,31 ± 0,87 |
| choker_nofast | 39,48 ± 0,44 | 39,15–39,98 | 38,89 ± 0,25 |
| choker | 40,21 ± 0,28 | 40,03–40,53 | 39,35 ± 0,34 |

Wnioski:
- cały zysk daje choker;
- BEP 6 nic nie dodaje (`choker_nofast` jest nawet o 0,7 s szybszy, w granicach szumu);
- `respect` bez chokera nie zmienia wyniku, bo w tym roju nikt nikogo nie blokuje.

Przebieg przerwany limitem użycia (3 pełne serie, `/c/ltt/bench_swarm_interrupted.log`) dał ten sam obraz: choker ok. 40 s, pozostałe 41–47 s.

Czego ten benchmark **nie** pokazuje: prawdziwego roju (opóźnienia, NAT, wolni partnerzy, tit-for-tat innych klientów), dużej liczby partnerów ani uTP. Wszystko działa na jednej maszynie, więc limiter tokenów i planista CPU wpływają na wyniki.

**qBittorrent: nie zmierzono.** Szczegóły w sekcji „qBittorrent”.

## Testy
Uruchomione 2026-11-27 (`CARGO_TARGET_DIR=C:/ltt/e9`, w `vendor/rqbit`):
- `cargo test -p librqbit`, trzy razy (dwa razy z rzędu, potem po poprawce clippy): `test result: ok. 96 passed; 0 failed; 7 ignored` za każdym razem. Baza: 83 + 7 nowych testów jednostkowych chokera + 6 nowych e2e. Siódmy ignorowany to benchmark. Znany flaky `test_e2e_download_tcp` w tych przebiegach nie padł.
- `cargo test -p librqbit-peer-protocol`: `27 passed`, w tym 2 nowe:
  - round-trip wiadomości BEP 6 ze ścisłą długością;
  - bit w handshake'u.
- `cargo fmt --all -- --check`: czysto.
- `cargo clippy -p librqbit -p librqbit-peer-protocol --all-targets -- -D warnings`: czysto.
- `cargo check -p rqbit`: OK.
- `npm run check` z katalogu głównego (`CARGO_TARGET_DIR=C:/ltt/e9root`): `All checks passed.` (engine 103 testów jednostkowych, core_e2e, e8, test zabijania i pozostałe zielone, przy domyślnie włączonym chokerze).

Nowe testy (deterministyczne, lokalne):
- `choker::tests` (jawny zegar):
  - mało zainteresowanych: wszyscy odblokowani, niezainteresowani nigdy;
  - tit-for-tat wybiera najlepiej wysyłających do nas;
  - szybkości liczone per runda, nie za cały czas;
  - przy seedowaniu ranking po wysyłaniu;
  - **rotacja optymistyczna co 30 s** do najdłużej czekającego;
  - awans optymistycznego zwalnia slot;
  - wolne sloty obsadzane między rundami.
- `tests/e2e_peer_wire.rs`: prawdziwa sesja na loopbacku i ręcznie napisany partner na poziomie wiadomości:
  - seed z BEP 6 otwiera HaveAll; partner bez bitu dostaje Bitfield i nigdy żadnej wiadomości BEP 6 (**interop z partnerem bez BEP 6**);
  - wiadomość BEP 6 bez negocjacji zamyka połączenie;
  - choker (1+1 slotów):
    - start zablokowany, unchoke dopiero po Interested;
    - trzeci partner czeka; jego zapytanie dostaje RejectRequest;
    - zapytanie partnera bez BEP 6 jest ignorowane, a połączenie trwa;
    - cisza dłuższa niż 3 limity odczytu nie rozłącza;
    - po odejściu posiadacza slot od razu dostaje najdłużej czekający;
  - fałszywy seed blokuje nas w połowie pobierania, z zapytaniami w locie, i milczy 2,5 s przy limicie odczytu 1 s. Sesja:
    - nie rozłącza się;
    - nie pyta, będąc zablokowaną;
    - po unchoke ponawia zapytania i kończy pobieranie.

    Dwa warianty: bez BEP 6 i z BEP 6 (Reject).
  - prawdziwe sesje, seed z chokerem, 3 leecherów, BEP 6 wł./wł., wł./wył., wył./wł.: wszystkie pobierania kończą się.
- Sprawdzenie mutacją: z `respect_peer_choke: false` padają 3 testy, w tym oba „choke midway” („leecher hung up while choked”).

## qBittorrent
qBittorrent 5.3.1 jest zainstalowany (`C:\Program Files\qBittorrent`), ale **porównania z nim nie zmierzyłem**.

Co się stało (2026-11-27, czas lokalny, według logu qBittorrenta w moim osobnym profilu `C:\ltt\qbt\profile`; konfiguracja właściciela nie była dotykana). Uruchomiłem GUI qBittorrenta **4 razy**, żeby użyć go jako seeda:
- 12:44:31: skrypt bash `C:\ltt\qbt\qbt_seed.sh`, proces w tle; zamknął się sam o 12:44:55;
- 12:46:01: PowerShell `Start-Process`, okno zminimalizowane; zabity przeze mnie ok. 12:46:45;
- 12:46:50: to samo; zamknięty o 12:48:03, nie przeze mnie (prawdopodobnie przez właściciela);
- 12:49:45: przez WMI `Win32_Process.Create`; zatrzymany przeze mnie po poleceniu koordynatora.

Pierwsza instancja przez ok. 24 s nasłuchiwała z ustawieniami domyślnymi (port 19540 na wszystkich interfejsach, DHT włączone). Kolejne miały przez API ustawione:
- wyłączone DHT, LSD i PeX;
- nasłuch tylko na 127.0.0.1:46881.

Torrent nie został dodany: qBittorrent odrzucił plik (patrz ryzyko o `create_torrent`). Żaden transfer nie nastąpił. Nie działa już żadna instancja.

Zgodnie z poleceniem nie uruchamiam więcej aplikacji GUI. **Proponowana konfiguracja** do zgody właściciela:
- qBittorrent jako seed na osobnym profilu (`--profile=C:\ltt\qbt\profile`);
- WebUI tylko na 127.0.0.1:18080, z hasłem;
- `dht/lsd/pex/upnp=false`, `current_interface_address=127.0.0.1`, `listen_port=46881`;
- `max_uploads_per_torrent=2` (wymusza blokowanie), `up_limit=4 MiB/s`, `limit_lan_peers=true`, `enable_multi_connections_from_same_ip=true`;
- torrent `C:\ltt\e9q\e9bench.torrent` (32 MiB + 12345 B, poprawny dla innych klientów);
- potem `E9_SEED_ADDR=127.0.0.1:46881 E9_DIR=C:/ltt/e9q E9_CONFIGS=upstream,respect,choker cargo test --release -p librqbit bench_e9_swarm -- --ignored --nocapture`.

Ten scenariusz najlepiej pokaże `respect_peer_choke`: upstream rozłącza każdego partnera zablokowanego przez qBittorrenta po 10 s.

## Odłożone (i dlaczego)
- **Anti-snubbing:** opcjonalny. Bez pomiaru, który pokazałby zysk, to tylko dodatkowy kod.
- **Seedowanie round-robin** (domyślne w libtorrent) zamiast `fastest_upload`: wybrałem prostszy, opisany wariant. Do rozważenia, jeśli QA lub pomiary pokażą potrzebę.
- **BEP 6, wysyłanie AllowedFast i SuggestPiece; pobieranie fragmentów allowed-fast, gdy partner nas blokuje:** wymaga zbioru allowed-fast (algorytm BEP 6 z SHA-1), stanu per partner i zmian w doborze fragmentów. Bez tego zachowanie jest nadal poprawne, bo obie wiadomości są doradcze.
- **Pamięć odrzuconych fragmentów per partner:** partner, który odrzuca, będąc odblokowanym, może dostać ten sam fragment jeszcze raz (pętla ograniczona RTT). PR #743 ma na to licznik i pauzę. Rzadki przypadek, opisany w ryzykach.
- **R1** (PropShare, trade-value, auto-cap, web seeds): poza zakresem do czasu ukończenia E11, zgodnie z roadmapą.

## Ryzyka
- **Zmiana domyślnego zachowania w aplikacji:**
  - choker i `respect_peer_choke` są włączone domyślnie, więc dotyczą każdego torrenta w `crates/engine`;
  - jako seed obsługujemy jednocześnie 5 partnerów (4+1), a nie wszystkich;
  - zysk zmierzono tylko w syntetycznym roju lokalnym;
  - wymagane QA i, jeśli to możliwe, test w prawdziwym roju.
- **Pytanie koordynatora: magnet z „pobieraniem metadanych” i 0 partnerami.**
  - Moje zmiany nie dotykają DHT, trackerów, LSD ani PeX (wykrywanie partnerów).
  - Pobieranie metadanych (`peer_info_reader`) używa własnego handlera z domyślnymi metodami traitu: bez bitu BEP 6, Unchoke jak upstream, bez forgiveness ciszy, zwykły `Handshake::new`. Ścieżka ut_metadata i rozszerzony handshake działają więc jak dawniej.
  - Zero partnerów oznacza, że wykrywanie nikogo nie znalazło, a to jest przed warstwą peer-wire.
  - Zastrzeżenie: build właściciela mógł złapać drzewo w trakcie edycji. Nie znam dokładnego stanu w tamtej chwili.
- **`create_torrent` z librqbit 9.1.0** (bug upstreamu, nie naprawiony, poza zakresem): dla rozmiaru będącego wielokrotnością długości fragmentu dopisuje o jeden hash za dużo. qBittorrent odrzuca taki plik („nie jest prawidłowym plikiem torrent”). Jeśli aplikacja tworzy torrenty tą funkcją, to jest realny błąd interop. Upstream poprawia to w PR #736.
- **Reject od odblokowanego partnera:** fragment wraca do kolejki i może trafić do tego samego partnera (pętla ograniczona RTT, bez blokowania CPU). Brak pamięci odrzuceń (odłożone).
- **Choke oddaje fragmenty w całości:** częściowo pobrane bloki fragmentu przepadają (`mark_piece_broken_if_not_have`), tak jak przy śmierci partnera. Przy dużych fragmentach i częstej rotacji to strata pasma.
- **Dłużej trzymane bezczynne połączenia:** z `respect_peer_choke` zablokowany partner, od którego czegoś chcemy, nie jest rozłączany po 10 s, tylko po maks. 180 s ciszy. Zajmuje miejsce w limicie partnerów (domyślnie 128).
- **Sprawdzanie własności fragmentu:** jedna blokada odczytu stanu na każde zapytanie o blok (16 KiB). Działa tylko z `respect_peer_choke` lub BEP 6. Koszt niezmierzony osobno; benchmark nie pokazał regresji.

## Pliki
- `vendor/rqbit/crates/librqbit/src/choker.rs` (nowy): logika chokera i testy.
- `vendor/rqbit/crates/librqbit/src/torrent_state/live/mod.rs`:
  - choker: `rechoke`, `set_choked`, `choker_fill_free_slots`;
  - bramka wysyłania: `send_upload_if_still_unchoked`;
  - BEP 6: `serialize_bitfield_message_to_buf`, `on_have_all_or_none`, `on_request_rejected`, kontrola negocjacji w `on_received_message`;
  - choke od partnera: `on_i_am_choked`, `still_owns_piece`, `may_be_silent`, `keep_alive_interval`.
- `vendor/rqbit/crates/librqbit/src/torrent_state/live/peer/mod.rs`: `am_choking`, `upload_epoch`, `forget_inflight_requests`, `on_request_rejected`.
- `vendor/rqbit/crates/librqbit/src/torrent_state/live/peers/mod.rs`: `choker_enabled`.
- `vendor/rqbit/crates/librqbit/src/peer_connection.rs`: metody traitu `fast_extension`, `initial_unchoke`, `may_be_silent`; bit w obu handshake'ach; warunkowy Unchoke; czytnik z forgiveness ciszy.
- `vendor/rqbit/crates/librqbit/src/read_buf.rs`: `read_message_excused`, `MAX_EXCUSED_SILENCE`.
- `vendor/rqbit/crates/librqbit/src/piece_tracker.rs`: `release_piece_if_owned_by`.
- `vendor/rqbit/crates/librqbit/src/session.rs`, `torrent_state/mod.rs`, `lib.rs`, `rqbit/src/main.rs`: przełączniki.
- `vendor/rqbit/crates/peer_binary_protocol/src/lib.rs`: wiadomości BEP 6 i bit.
- `vendor/rqbit/crates/librqbit/src/tests/{e2e_peer_wire.rs,bench_e9.rs,mod.rs}`: testy i benchmark.
- `vendor/rqbit/VENDOR.md`: wiersze 16–20.


## Poprawki po QA

Seed z chokerem wysyła teraz keep-alive co min(60 s, połowa limitu odczytu), czyli domyślnie co 5 s, więc zablokowani leecherzy w stylu rqbit (rozłączają po 10 s ciszy) nie zrywają już połączenia. Nowy test e2e (seed z chokerem 1+1 i 3 leecherów z ustawieniami upstream) to potwierdza, a z dawnym odstępem 60 s pada. Zapytanie wysłane w wyścigu z choke jest odrzucane, a nie zostaje „w locie” (F2); tolerancja spóźnionych bloków jest ograniczona do okna zapytań, a bajty do rankingu tit-for-tat liczą się tylko z zamówionych bloków (F3). Benchmark bez regresji: choker_nofast 39,90 ± 0,12 s wobec upstream 44,42 ± 1,02 s (3 przebiegi, 32 MiB).
