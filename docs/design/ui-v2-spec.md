# LocalTorrent UI v2: specification

- **Status:** phase 1 proposal (2026-11-27). Clickable reference: `docs/design/mockup-v2.html` (open it in Edge; no network needed).
- **Replaces:** the visual direction of `docs/design/mockup.html` and `ui/src/styles.css`. Same stack: plain React, CSS and i18next. No new UI library.
- **Scope of phase 2:** rewrite `ui/src` to match this file. Where a screen needs data the backend does not expose yet, §11 lists the gap. Do not invent the data: hide the element until the contract exists.

Mockup deep links, for review and screenshots: `#theme=dark`, `#sel=<row index>[,<i>]`, `#tab=overview|files|peers|security|options`, `#view=queue|quarantine|settings`, `#sec=general|speed|seeding|queue|network|deepguard`, `#iface=down`, `#restart=1`, `#empty=1`, `#none=1`, `#dialog=add|restore|remove` (`&mode=magnet`, `&err=1`), `#menu=1`. Example: `mockup-v2.html#sel=10&tab=security&theme=dark`. The dark "Makieta" panel at the bottom left exists only in the mockup.

## 0. What changed and why (critique of v1)

| v1 problem | v2 answer |
|---|---|
| Generic dark template, no identity | Light-first Windows look. Bahnschrift (Windows' DIN-style face) for headings and numbers; amber from the logo used only for the primary action, selection marker and toggles; the "10-piece" progress bar as the signature element |
| Huge empty areas | 44 px two-line rows with 10 columns; empty states are short and actionable |
| Details panel always open, half the screen | Right-hand drawer, shown **only** while something is selected; Esc or × closes it; the list hides low-priority columns while the drawer is open (container queries) |
| Flat list, weak hierarchy | Name in semibold with a size/folder line below it; state chips; tabular numbers; sortable headers |
| No status/progress language | Each state has a fixed color **plus** a glyph **plus** a word, and the same color on the progress bar. DeepGuard verdicts each have their own shield shape |
| Nothing for the new features | Queue view, Quarantine view, full Settings page, Security and Options tabs, status bar with VPN and DeepGuard state, notice banners |

## 1. Design tokens

All tokens are CSS custom properties on `:root`. Dark values sit on `:root[data-theme="dark"]`. `theme: "system"` resolves through `prefers-color-scheme` exactly as v1 does today (`App.tsx` sets `data-theme`, CSS also keeps the `@media` fallback).

### 1.1 Type

| Token | Value |
|---|---|
| `--font-ui` | `"Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif` |
| `--font-display` | `"Bahnschrift", "Segoe UI Variable Display", "Segoe UI", sans-serif`: view titles, drawer title, hero numbers, stat values, queue numbers |
| `--font-mono` | `"Cascadia Mono", Consolas, monospace`: paths, info-hash, SHA-256, finding ids, magnet input |

| Step | Size / weight | Use |
|---|---|---|
| `--fs-cap` | 11 px, 600, uppercase, +0.06em | rail section labels, card legends |
| `--fs-sm` | 12 px | table headers, meta lines, hints, status bar |
| `--fs-body` | 13 px / 1.45 | body, table cells |
| `--fs-h3` | 15 px, display 600 | section titles, drawer title, stat values |
| `--fs-h2` | 20 px, display 600 | view title in the toolbar |
| `--fs-hero` | 28 px, display 500 | drawer progress %, slot counters |

All numbers use `font-variant-numeric: tabular-nums`.

### 1.2 Spacing, radii, sizes

- Spacing is a 4 px scale: `--s1` 4, `--s2` 8, `--s3` 12, `--s4` 16, `--s5` 24, `--s6` 32. Nothing else is used.
- Radii: `--r-sm` 4 (chips, finding marks), `--r-md` 6 (buttons, inputs, cards, panels), `--r-lg` 10 (dialogs).
- Fixed sizes: rail 208 px, drawer 420 px, toolbar 52 px, status bar 28 px, table row 44 px, header row 32 px, buttons 30 px (24 px `sm`), inputs 30 px.
- Minimum window: 1024 px wide (`min-width` on `.app`); designed for 1280×800 and wider.

### 1.3 Colors

| Token | Light | Dark | Use |
|---|---|---|---|
| `--bg` | `#eceef1` | `#111316` | window behind panels |
| `--surface` | `#ffffff` | `#1a1d21` | list, drawer, dialogs, inputs |
| `--surface-2` | `#f6f7f8` | `#20242a` | rail, headers, status bar, dialog footer |
| `--sunken` | `#e4e7eb` | `#0d0f12` | toggle track (off) |
| `--line` | `#dde0e5` | `#2a2f36` | separators |
| `--line-strong` | `#8a919c` | `#6e7782` | input/button borders (≥3:1 on surface) |
| `--fg` | `#15181d` | `#e8eaed` | primary text |
| `--fg-2` | `#444b55` | `#b8bfc8` | secondary text |
| `--fg-3` | `#5b636e` | `#959ea9` | hints, meta (still ≥4.5:1) |
| `--hover` | `#f1f3f5` | `#22262c` | row/button hover |
| `--sel` | `#fdf0d5` | `#2d2816` | selected row, applied segment |
| `--sel-line` | `#e09612` | `#f2b23a` | 3 px selection marker, active tab underline, active nav marker |
| `--accent` / `--accent-hover` | `#e8a21a` / `#d6900c` | `#f2b23a` / `#f6c25c` | primary button fill, toggles, checkboxes (`accent-color`) |
| `--accent-ink` | `#1d1400` | `#1d1400` | text on accent |
| `--accent-text` | `#8a5100` | `#f2b23a` | accent used as text (sort arrow) |
| `--focus` / `--focus-halo` | `#15181d` / `#fff` | `#fff` / `#111316` | focus ring: 2 px outline + 4 px halo |
| `--track` | `#e3e6ea` | `#2c3138` | empty part of progress bars |

Status colors (text-safe; same token colors the chip, bar and glyph):

| Token | Light | Dark | State |
|---|---|---|---|
| `--c-down` | `#1a56b0` | `#78aeff` | Downloading; also `--c-meta` (FetchingMetadata) |
| `--c-seed` | `#146b42` | `#5fd39a` | Seeding, verdict NoFindings, goals |
| `--c-done` | `#444b55` | `#b8bfc8` | Completed |
| `--c-queue` | `#5b3fa6` | `#bba6ff` | Queued |
| `--c-check` | `#0b6574` | `#5fcfdd` | Checking, scan in progress |
| `--c-pause` | `#5b636e` | `#959ea9` | Paused, NotScanned |
| `--c-err` | `#b3261e` | `#ff8a80` | Error, Malicious, interface down |
| `--c-warn` | `#8a5100` | `#f3bb4f` | Suspicious, Low, warnings, restart required |

Contrast was computed (WCAG 2.1 formula): every text color is ≥5.2:1 on `--bg`, `--surface` and `--sel` in both themes (lowest: light `--fg-3` on `--bg`, 5.23:1). Primary button text 8.3:1 (light) / 9.7:1 (dark). Danger button: white on `#b3261e` 6.5:1; dark uses `#1d0b09` on `#ff8a80` 8.3:1. Borders `--line-strong` on `--surface`: 3.18:1 light, 3.72:1 dark. Tinted backgrounds are `color-mix(in srgb, <status> 11%, transparent)`; text on them stays above 5:1.

## 2. Status language

Every state is shown as color + glyph + word, so it reads without color (and in high-contrast mode the glyph and word remain).

| `TorrentState.kind` | Chip text (pl / en) | Glyph | Chip style | Bar |
|---|---|---|---|---|
| fetchingMetadata | Metadane… / Metadata… | ⋯ dots | filled, `--c-meta` | full width, hatched, animated |
| checking | Sprawdzanie / Checking (+ "· pozostanie wstrzymany" when `paused`) | ↻ sync | filled, `--c-check` | hatched, animated, at progress |
| downloading | Pobieranie / Downloading | ↓ | filled, `--c-down` | solid |
| seeding | Seedowanie / Seeding | ↑ | filled, `--c-seed` | solid (100%) |
| completed | Ukończony / Completed | ✓ | outline, `--c-done` | solid `--c-seed` |
| queued | W kolejce · #n / Queued · #n | clock | outline, `--c-queue` | solid at progress |
| paused | Wstrzymany / Paused | ❚❚ | outline, `--c-pause` | solid grey |
| error | short error label (e.g. "Brak folderu"), full text in `title` and drawer | ⚠ | filled, `--c-err` | solid red at progress |

Filled = "something is happening", outline = "at rest". Animations stop under `prefers-reduced-motion`.

**Progress bar** (`.bar`): 6 px (10 px in the drawer), `--track` background, fill width = progress, and 10 one-pixel gaps drawn with a `repeating-linear-gradient` in the row's background color. The gaps evoke pieces without pretending to be a real piece map (no bitfield command exists). It has `role="progressbar"` with `aria-valuenow`.

**DeepGuard badge** (`.dg`), from `SecurityReport.verdict` (torrent = worst file):

| Verdict | Shield | Label (list) | Long text (tooltip, sr-only, drawer) |
|---|---|---|---|
| (not yet scanned, torrent incomplete) | dashed + clock | Po ukończeniu | Skan nastąpi po ukończeniu pobierania |
| scanning | lines | Skanowanie… | Trwa skanowanie |
| noFindings | outline + check, green | Brak zagrożeń | Nie znaleziono znanych zagrożeń |
| low | outline + "!", warn | Uwagi | Drobne uwagi, bez zagrożenia |
| suspicious | outline + "!", warn | Podejrzany | Podejrzane pliki: decyzja należy do Ciebie |
| malicious | filled + ×, red | Kwarantanna | Wykryto złośliwy plik: przeniesiono do kwarantanny |
| notScanned{reason} | dashed + dash, grey | Nie skanowano | Nie wszystkie warstwy zostały sprawdzone + reason |

Copy rule: never "bezpieczny", "czysty", "safe" or "clean". NoFindings is always "nie znaleziono znanych zagrożeń" and the Security tab adds "To nie jest gwarancja bezpieczeństwa".

## 3. Layout

```
┌ rail 208 ┬──────────────── content ─────────────────┬─ drawer 420 (only with selection) ┐
│ brand    │ toolbar 52: title · count · actions · search│ title · chip · badge · actions     │
│ + Dodaj  │ notice banners (0..n)                       │ tabs                               │
│ Torrenty │ table (sticky header, scrolls)              │ pane (scrolls)                     │
│ filters  │                                             │                                    │
│ Zarządz. │                                             │                                    │
│ footer   │                                             │                                    │
├──────────┴─────────────────────────────────────────────┴────────────────────────────────────┤
│ status bar 28: ↓ ↑ limit │ interface/VPN │ DeepGuard │ … restart notice │ DHT · port           │
└───────────────────────────────────────────────────────────────────────────────────────────────┘
```

CSS grid: `.app { grid-template-columns: 208px 1fr; grid-template-rows: 1fr 28px }`; `.main { grid-template-columns: 1fr auto }`, where the drawer is the `auto` column and `hidden` when nothing is selected. Queue, Quarantine and Settings replace the content column and never show the drawer.

## 4. Components

One file per group is enough. Names are suggestions; keep them flat.

| Component | Props / notes |
|---|---|
| `Icon` | `name`, `size: 12 \| 16`. One inline SVG sprite (`<symbol>`s copied from the mockup) rendered once in `App`; icons are `<svg><use href="#i-…"/></svg>`, stroke `currentColor`. No icon library. |
| `Shield` | `verdict`; uses the `sh-*` symbols |
| `Button` | variants `default`, `primary`, `danger`, `ghost`; `icon` (square), `sm`. Icon-only buttons need `aria-label` and `title` with the shortcut |
| `StateChip` | `state: TorrentState`, optional `queuePos`; table in §2 |
| `ProgressBar` | `fraction`, `state`, `large?` |
| `DgBadge` | `verdict \| "pending" \| "scanning"`, `compact?` (icon only) |
| `Rail` / `NavItem` | filter id, label, icon, count, `alert \| warn` count style; `aria-current="true"` when active |
| `Toolbar` | title, selection info (`aria-live="polite"`), action buttons, search |
| `Banner` | `level: error \| warn \| info`, text, optional action, dismiss; `role="alert"` for error, `status` otherwise |
| `TorrentTable` | rows, sort, selection, focus, context menu. `role="grid"`, `aria-multiselectable` |
| `Drawer` + `Tabs` | WAI-ARIA tabs, roving tabindex, ←/→ |
| `StatGrid` / `Stat` | label, value, optional goal meter |
| `FileList` | files, draft selection, apply/undo bar |
| `SecurityReport` | verdict card, per-file `<details>` with layer rows |
| `Segmented` | `role="radiogroup"` of `role="radio"` buttons |
| `Toggle` | real `<input type="checkbox">` inside a label with the visual switch |
| `Dialog` | native `<dialog>` + `showModal()` (keep v1's `Modal`), header / body / footer |
| `ContextMenu` | `role="menu"`, `menuitem`s, ↑/↓, Esc, focus back to the row |
| `Toast` | `role="status"`, 2.6 s, for confirmations only (never for errors) |
| `StatusBar` | §8 |

## 5. Torrents view

### 5.1 Rail filters

Order and predicates (counts always over all torrents):

| Filter | Predicate |
|---|---|
| Wszystkie | all |
| Pobierane | `downloading`, `fetchingMetadata`, `checking` |
| Seedowane | `seeding` |
| W kolejce | `queued` |
| Ukończone | `completed`, or `seeding` with progress 100% |
| Wstrzymane | `paused` |
| Błędy | `error` (count drawn as a red pill when >0) |
| Bezpieczeństwo | verdict `suspicious`, `malicious`, `low` or `notScanned` (count in `--c-warn` when >0) |

Below them, "Zarządzanie": Kolejka, Kwarantanna (count of unrestored entries), Ustawienia.

### 5.2 Table

Columns (header click sorts, second click reverses; `aria-sort` on the active header; default sort = queue position ascending):

| Col | Width | Content | Hidden when list < 900 px | < 760 px |
|---|---|---|---|---|
| # | 40 | queue position | yes | |
| Nazwa | flex | name (semibold, ellipsis, full name in `title`); line 2: size, or "magnet · abcd1234…ef01" while pending; `· <savePath>` when it differs from the default folder | | |
| Postęp | 150 | % and (while incomplete) done bytes, bar | | |
| Stan | 150 | StateChip | | |
| ↓ | 84 | speed or "—" | | |
| ↑ | 84 | speed or "—" | | yes |
| ETA | 72 | ETA or "—" | | yes |
| Ratio | 92 | `1,42 / 2,0` (goal shown for seeding/completed: per-torrent override, else global) | yes | |
| Peery | 56 | count or "—" | yes | |
| DeepGuard | 132 | DgBadge | | icon only (48 px) |

Use `container-type: inline-size` on the scroll wrapper; the breakpoints are container queries, so opening the drawer adapts the list without JS.

Numbers use `Intl.NumberFormat(lang)` (`formatBytes`, `formatSpeed`, `formatEta` exist in `format.ts`).

### 5.3 Selection and keyboard

- Click selects one; Ctrl+click toggles; Shift+click selects a range from the anchor; Ctrl+A selects all visible.
- Rows use a roving tabindex (one row has `tabIndex=0`). ↑/↓/Home/End move focus and selection; Shift+↑/↓ extends; Space toggles the focused row; Enter moves focus into the drawer tabs.
- Delete opens the remove dialog; Ctrl+P pause; Ctrl+R resume; Alt+↑/↓ move in queue; Ctrl+N add; Esc closes the drawer (clears selection) and returns focus to the row.
- Context menu: right-click, the Menu key or Shift+F10. Items: Wznów, Wstrzymaj | Na początek / W górę / W dół / Na koniec kolejki | (single selection) Skanuj ponownie (disabled before completion), Raport bezpieczeństwa (opens the Security tab), Kopiuj info-hash | Usuń…
- **v1 behaviour to drop:** auto-selecting the first torrent. Nothing is selected on start, so the drawer is closed.
- Bulk actions call the per-torrent command for each selected id, in sequence; per-torrent errors show as a banner naming the torrent.

### 5.4 Toolbar

Title = current filter name; "Zaznaczono: n" or "n na liście"; buttons Wznów, Wstrzymaj, W górę, W dół, Usuń (disabled with no selection); search filters by name (case-insensitive, current filter).

### 5.5 Banners (above the table)

Driven by `notice` events and torrent errors. Rules:

| Source | Level | Text (pl) | Action |
|---|---|---|---|
| `network.interface_down` | error | **Interfejs {name} jest niedostępny.** Wszystkie transfery wstrzymano (kill switch). Wznowią się automatycznie, gdy interfejs wróci. (second sentence depends on `network.killSwitch`, §7.5) | Ustawienia sieci |
| `network.interface_up` | info | Interfejs {name} znów działa. Transfery są kontynuowane. | auto-hide after 8 s |
| `network.bind_failed`, `network.bind_not_supported` | error | from the locale | Ustawienia sieci |
| any torrent in `error(storage.path_missing)` | warn | **Brak folderu {path}.** {n} torrent(y) zatrzymany. Podłącz dysk ponownie, a potem wznów torrent. | Wznów (resumes those torrents) |
| `storage.disk_full` | error | Dysk jest pełny… | — |
| settings `restartRequired` | warn | in Settings and the status bar only (§7.5) | Uruchom ponownie |

Banners are dismissible except the interface-down one, which stays until `interface_up`. At most 3 are shown; the rest are counted in the status bar.

### 5.6 Empty states

- No torrents: "Nic tu jeszcze nie ma", "Wklej link magnet albo upuść plik .torrent w dowolnym miejscu okna.", primary "Dodaj torrent", hint with Ctrl+N and the default folder.
- Filter/search gives nothing: "Brak pasujących torrentów", the filter and query named, button "Pokaż wszystkie".
- Drop overlay (keep v1 behaviour): full-window dashed accent border, "Upuść plik .torrent".

## 6. Drawer

Header: name (display 15 px, wraps), StateChip, DgBadge, the main action (Wznów for paused/error/queued, otherwise Wstrzymaj; disabled for completed), "…" opening the context menu, × close. With several rows selected, it shows a summary instead (count, total size, current ↓/↑, bulk Wznów / Wstrzymaj / Usuń…).

Tabs: Przegląd, Pliki, Peery, Bezpieczeństwo (with a small colored square when the verdict is suspicious/malicious/notScanned), Opcje. **Trackery** is not shown: no command returns trackers (§11). The selected tab persists across selections.

Data: poll `torrent_details` every 2 s while the drawer is open (v1 `usePoll`), `torrent_peers` only while Peery is visible, `security_report` when Bezpieczeństwo opens and again on `scanFinished` / `quarantined` for that id.

### 6.1 Przegląd

1. Error card (state error): label, locale text for the code, "Spróbuj ponownie" (= `resume`), collapsible "Szczegóły techniczne" with `code` and `errorDetail`.
2. Metadata card (fetchingMetadata): "Czekam na metadane od peerów", peers, the 10-minute timeout.
3. Hero: progress % (28 px) + "3,8 GB z 6,1 GB", large bar, one-line context: ETA at speed / checking / "Czeka na wolny slot pobierania (2 z 2 zajęte)" / "Cel seedowania osiągnięty…".
4. Stat grid (2 columns): Ratio (`ratio` / goal + green goal meter; "(globalny)" when no override), Czas seedowania (`seedingSecs` / minutes goal + meter), Pobrano łącznie (`downloadedTotal`), Wysłano łącznie (`uploadedTotal`), ↓, ↑.
5. Key–value list: Folder zapisu (mono), Peery, Pozycja w kolejce (with ▲▼), Nieudane hashe (`hashFailedPieces`), Info-hash (mono, copy button).

### 6.2 Pliki

- Header: tri-state "Wszystkie" checkbox, "Wybrano n z m · size".
- Rows: checkbox, path (directory part in `--fg-3`), size, per-file progress. Unselected rows use `--fg-3`.
- **Cannot select zero:** when exactly one file is selected, its checkbox is disabled with `title` "Musi zostać wybrany co najmniej jeden plik", and a hint below says "Ostatniego wybranego pliku nie można odznaczyć. Aby nic nie pobierać, wstrzymaj albo usuń torrent." Clearing "Wszystkie" keeps the first selectable file.
- Quarantined files: lock tag "W kwarantannie", checkbox disabled (restore happens in the Quarantine view).
- Edits are a draft. An apply bar appears ("Zmieniono wybór plików. Odznaczone pliki nie będą pobierane ani seedowane; już pobrane dane zostają na dysku.") with Cofnij / Zastosuj. Zastosuj calls `set_file_selection(id, selectedIndices)`; on error the draft stays and the error shows in the bar. The draft is dropped when the selection changes.
- No metadata yet: "Lista plików pojawi się po pobraniu metadanych."

### 6.3 Peery

Hint "n połączonych · odświeżane co 2 s"; table Adres (mono), Klient ("nieznany" when null), Poł. (TCP/uTP), Odebrano, Wysłano. Sorted by total transfer, at most 50 rows. Inactive torrent: "Torrent nie jest aktywny, więc nie ma połączeń."

### 6.4 Bezpieczeństwo

- Not scanned yet (incomplete): dashed shield, "Jeszcze nie skanowano", "DeepGuard sprawdza pliki dopiero po ukończeniu pobierania wybranych plików. Częściowe dane nie są oceniane."
- Verdict card: shield, headline, explanation (texts in the mockup `VERD` table; NoFindings always carries the "nie jest gwarancja" sentence).
- Actions: Skanuj ponownie (`rescan`), Otwórz kwarantannę (malicious), scan time.
- One `<details>` per file, open by default when its verdict is not noFindings. Layer rows:

| Row | Source in `FileReport` |
|---|---|
| Typ pliku | `detectedType` vs the extension; a `heuristic.type_mismatch`-style finding marks it |
| Heurystyki | `heuristics` LayerStatus + heuristics findings without `location` |
| Archiwa | heuristics/YARA findings with `location` (inside an archive) and archive-limit notes from `Partial{note}`; "Nie dotyczy" when the file is not an archive |
| YARA | `yara` LayerStatus + YARA findings |
| Antywirus | `antivirus` LayerStatus + findings; text always names the engine from `engines.antivirus` (e.g. "Norton Security (AMSI): nie wykryto") |
| SHA-256 | `sha256` when present |

  Each row shows ✓ (scanned, no finding), ⚠ partial (warn), × not scanned (grey, with the reason text), ⚠ hit (red/warn per severity). A finding shows its `description` and its stable `id` in mono.
- Suspicious file: button "Nie pobieraj i nie seeduj tego pliku" (= `set_file_selection` without that index). There is no "delete" button anywhere.
- Footer: engines line ("Silniki: Norton Security (AMSI) · yara-x … · rules …") and "Pliki nie są uruchamiane ani otwierane podczas skanowania."

### 6.5 Opcje

- Cel seedowania: radio "Ustawienia globalne (ratio 2,0 albo 24 h, co nastąpi pierwsze)" vs "Własne dla tego torrenta" with Ratio and Czas (min) inputs; Zapisz calls `set_torrent_options(id, { seedRatio, seedMinutes })`. Global = both `null`. Hint: when a goal is reached the torrent becomes Completed; a manual resume seeds again.
- Usuwanie: "Usuń z listy…" opens the remove dialog.

## 7. Other views

### 7.1 Kolejka

- Two slot cards: "Aktywne pobierania 2 / 2" and "Aktywne seedy 3 / 5", each with pips and a number input that writes `queue.maxActiveDownloads` / `maxActiveSeeds` (applies immediately).
- One ordered table of all non-completed torrents: #, name, StateChip, slot note (uses a download slot / uses a seed slot / waiting for a slot / paused or error or checking: no slot), and four icon buttons Na początek / W górę / W dół / Na koniec (`move_in_queue(id, position)`; first/last disabled at the ends).
- Hint: completed torrents are not queued; Alt+↑/↓ works in the list.

### 7.2 Kwarantanna

- Lead text: files are moved, never deleted, stored without an extension in `%LOCALAPPDATA%\LocalTorrent\quarantine`, not seeded or re-downloaded.
- Table: file (red filled shield; plain file icon once restored) + original path (mono, ellipsis), torrent, reason, date (+ "Przywrócono …"), actions Raport (opens the torrent's Security tab; disabled with a tooltip when the torrent was removed) and Przywróć….
- **Restore dialog:** red card "Ten plik został uznany za złośliwy" + reason + "Przywrócenie nie zmienia tej oceny. Twój antywirus może go ponownie zablokować lub usunąć — to jego prawo, nie omijamy go."; file, target path and SHA-256; "Plik zostanie z powrotem zaznaczony w torrencie, więc będzie też **wysyłany innym**."; checkbox "Rozumiem ryzyko i chcę przywrócić ten plik" enables the danger button "Przywróć plik". Default focus: "Zostaw w kwarantannie". Calls `quarantine_restore(quarantineId)`.

### 7.3 Ustawienia

A page with its own section nav (not a modal). Every control saves on change through `update_settings` (optimistic, rolled back on error, as v1 does). Sections:

| Section | Controls | Settings field | Applies |
|---|---|---|---|
| Ogólne | Język: Systemowy / Polski / English (segmented) | `language` | now |
| | Motyw: Systemowy / Jasny / Ciemny | `theme` | now |
| | Domyślny folder pobierania + "Zmień…" | `downloadDir` | now, new torrents only |
| Prędkość | per direction: "Bez limitu" checkbox + KiB/s input + ≈ MB/s hint | `limits.downKibps/upKibps` | now |
| Seedowanie | Ratio checkbox + number; Czas seedowania checkbox + minutes; "Bez żadnego celu torrenty seedują bez końca." | `seeding.ratio/minutes` | now |
| Kolejka | max active downloads, max active seeds | `queue.*` | now |
| Sieć | status box (§7.4); interface `<select>` from `list_network_interfaces` ("Brak — dowolny interfejs" + `name — address` + "(rozłączony)" when `!up`); toggle "Wznawiaj automatycznie po powrocie interfejsu"; collapsible "Ograniczenia" (DNS through the OS resolver, LSD/UPnP off while bound) | `network.bindInterface`, `network.killSwitch` | **restart** |
| | Port nasłuchu, DHT, UPnP (disabled and explained while an interface is bound) | `listenPort`, `dht`, `upnp` | **restart** |
| DeepGuard | toggle "Skanuj ukończone torrenty"; toggle "Używaj zainstalowanego antywirusa" with the detected provider; card "Co znaczą wyniki" | `deepguard.*` (§11) | now |

### 7.4 Network status box

| Condition | Look | Text |
|---|---|---|
| no interface bound | grey | **Bez przypięcia.** Ruch może wyjść dowolnym interfejsem, także poza VPN. |
| bound, up | green | **VPN połączony: NordLynx (10.5.0.2).** Cały ruch BitTorrent (peery, DHT, trackery) wychodzi tylko przez ten adres. ("Interfejs aktywny" when it is not a VPN adapter; see §11 about detecting that) |
| bound, down | red, `role="alert"` | **Interfejs NordLynx niedostępny — transfery wstrzymane.** Nic nie zostanie wysłane innym interfejsem. + auto-resume sentence |

### 7.5 Restart required

When `update_settings` returns a non-empty `restartRequired`: a warn banner inside Sieć ("**Wymagane ponowne uruchomienie.** Zmiany sieci zadziałają po ponownym uruchomieniu LocalTorrent." + "Uruchom ponownie"), a dot on the Sieć nav item and a status-bar item. They stay until the app restarts. "Uruchom ponownie" needs a relaunch command (§11); until then show the text without the button.

## 8. Status bar

Left to right: `↓ total` · `↑ total` + "limit 5,0 MB/s" when a limit is set | interface item (grey "Dowolny interfejs" / green "VPN: NordLynx 10.5.0.2" / red bold "NordLynx niedostępny — transfery wstrzymane"); click opens Settings → Sieć | DeepGuard item ("DeepGuard aktywny · Norton (AMSI)" / "bez antywirusa" / warn "DeepGuard wyłączony"); click opens Settings → DeepGuard | spacer | restart-required item | "DHT włączone · port 50413". Totals come from `statsTick.session`. All items have text, never only an icon.

## 9. Dialogs

### 9.1 Dodaj torrent

- Segmented source: Plik .torrent / Link magnet. Opens with Ctrl+N, the rail button, a drop on the window (preselects the file) or Ctrl+V of a magnet anywhere outside an input.
- File: drop zone with the chosen file name + "Wybierz plik…"; **file preview** (name, "Wybrano n z m · size", checkbox per file, at least one) — needs a parse command (§11).
- Magnet: mono textarea; inline validation as in v1; hint "Pliki wybierzesz po pobraniu metadanych, w zakładce Pliki. Do tego czasu nic nie jest zapisywane na dysku."
- Zapisz do: path + "Zmień…". Checkboxes "Dodaj wstrzymany" and "Użyj istniejących plików" (explanation: existing files are checked; only missing or bad pieces are downloaded).
- `storage.file_exists` comes back as an inline red card: "Plik już istnieje … Nic nie nadpisano. Zaznacz „Użyj istniejących plików”, aby go sprawdzić i dokończyć, albo wybierz inny folder." The dialog stays open.
- Footer: Anuluj, primary Dodaj.

### 9.2 Usuń

Title "Usunąć torrent?" / "Usunąć n torrenty?"; checkbox "Usuń także pobrane pliki z dysku" with "Usuwamy tylko pliki należące do torrenta. Pliki w kwarantannie i pliki, które istniały wcześniej, zostają." Default focus Anuluj; danger Usuń. `storage.partial_delete` shows as a banner listing the count.

## 10. Accessibility checklist

- Focus ring visible on every control (2 px `--focus` + halo); rows use an inset outline.
- Color is never the only signal (§2); verdict shields differ in shape; sr-only text carries the long verdict.
- Landmarks: `nav` rail, `main`, `aside` drawer, `footer` status. Live regions: selection count, toasts, banners.
- Dialogs: native `<dialog>` (focus trap, Esc), labelled by their heading, destructive actions never default-focused.
- Targets ≥24×24 px; table row 44 px.
- `prefers-reduced-motion` disables the hatch animation and transitions.

## 11. Contract gaps (for the main session, see also `docs/architecture/ui-api-e7-e8.md`)

Elements depending on these stay hidden in phase 2 until the contract exists.

1. **`TorrentSummary` lacks list fields.** The list needs `queuePosition`, `ratio`, the effective seed goal and a security verdict per row without polling `torrent_details` for every torrent. Proposal: add `queuePosition: u32`, `ratio: f64`, `seedGoal: { ratio?, minutes? }` (effective) and `security: Verdict | "pending" | "scanning"` to `TorrentSummary`, and send `ratio` in `statsTick`.
2. **E8 events are not in `EventKind`.** `scanFinished { id, verdict }` and `quarantined { id, quarantineId, file }` are in contracts §6 but not in `crates/engine/src/api/event.rs`. A `scanStarted { id }` (or a scanning flag) is needed for "Skanowanie…".
3. **`notice` has no params** in code (`level`, `code` only) although §6 says `params`. Banners need at least the interface name, the folder path and affected torrent ids.
4. **No current network state query.** A notice is transient: if the app starts while the VPN is down, the UI cannot know. Proposal: `network_status → { bound: string|null, up: bool, address?: string }`, plus a `NetInterface.kind` or `isVpn` hint (otherwise the UI says "Interfejs aktywny", not "VPN połączony").
5. **`network.killSwitch` naming.** In `settings.rs` it means "resume automatically when the interface returns"; the kill switch itself is implied by `bindInterface`. The UI labels it by meaning ("Wznawiaj automatycznie…"). Consider renaming to `autoResume`.
6. **DeepGuard settings are missing.** `Settings` has no `deepguard` field. Contracts §13 says `{ enabled, autoScan }`, the scanner has `use_antivirus`. The UI needs `{ enabled, useAntivirus }` (and `autoScan` only if it differs from `enabled`).
7. **No DeepGuard status.** The Settings and status bar show the detected provider ("Norton Security (AMSI)") before any scan. Proposal: `deepguard_status → { antivirus: string|null, fallback: "defender"|null, yaraRules: string }`.
8. **`security_report` before a scan.** Define what it returns for an incomplete or never-scanned torrent (`NotFound`? an empty report?). There is no `pending` reason in `NotScannedReason`; the UI needs to tell "not yet" from "failed".
9. **Scan time missing.** `SecurityReport` has no `scannedAt` (the `scans` table has it).
10. **`QuarantineEntry` is not defined in code.** The UI needs `{ id, torrentId?, torrentName, file, originalPath, sha256, size, reason, createdAt, restoredAt? }`, and a report for entries whose torrent was removed (or the Raport button stays disabled for them).
11. **Add-dialog file preview.** No command parses a `.torrent` without adding it. Proposal: `inspect_torrent_file(bytes) → { name, totalBytes, files: { index, path, lengthBytes }[] }`. For magnets the preview is impossible before metadata; an optional `AddOptions.pauseAfterMetadata` would let the user pick files before any download.
12. **Trackers.** No tracker list command; the Trackery tab is left out.
13. **Seed-goal semantics.** `TorrentOptions { seedRatio?, seedMinutes? }` cannot express "unlimited for this torrent" (null means "use global"). Also confirm "whichever goal is reached first" and that reaching a goal moves the torrent to `Completed`.
14. **Queue semantics.** Is `move_in_queue` position 0- or 1-based, and is it one shared order for downloads and seeds? The mockup assumes one 1-based order.
15. **Restart and folder picking.** "Uruchom ponownie" needs a relaunch command (or `@tauri-apps/plugin-process`); "Zmień…" for folders needs a native picker. Proposed single small dependency: `@tauri-apps/plugin-dialog` (folder and file pickers). Not added.
16. **`storage.path_missing`** is in the code catalog but not in contracts §7; `network.interface_up` is a notice-only code. Update the doc.
17. **Copy info-hash** uses `navigator.clipboard`; check WebView2 allows it without a plugin.

## 12. Phase 2 implementation order

1. Tokens and base styles in `styles.css` (replace v1 tokens), the icon sprite, `Button`, `StateChip`, `ProgressBar`, `DgBadge` (badge hidden until gap 1).
2. Shell: rail, toolbar, status bar, banners from `notice`.
3. Table: sort, multi-select, keyboard, context menu, container-query columns.
4. Drawer: Przegląd, Pliki (selection + apply), Peery, Opcje.
5. Settings page (replaces `SettingsDialog`), Queue view.
6. E8: Bezpieczeństwo tab, Quarantine view, restore dialog (after gaps 2, 8, 10).
7. Locale keys for pl and en for every string in the mockup; update `Dialogs.test.tsx`, `store.test.ts` and add tests for file-selection rules (never zero) and sorting.
