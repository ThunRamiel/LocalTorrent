# Getting started

[← Contents](README.md)

## Installation

1. Download the LocalTorrent installer for Windows (an `.exe` file) and run it.
2. Follow the installer's steps.

### SmartScreen or antivirus warning

LocalTorrent is not code-signed yet. Because of that:

- **Windows SmartScreen** may show "Windows protected your PC". This only means Windows does not know this app's publisher yet; it does not mean a virus was found. If you downloaded the installer from the project's official source, you can click **More info → Run anyway**.
- **Your antivirus** (Norton, for example) may hold a new, unsigned program or move it to its own quarantine, especially because LocalTorrent itself asks the antivirus to scan files. If that happens, check your antivirus's history or quarantine and decide for yourself. If you think it is a false positive, report it to the antivirus vendor.

Do not turn off your antivirus to install LocalTorrent. The app itself never turns it off or bypasses it either.

### Windows Firewall

On the first start Windows may ask whether LocalTorrent may communicate on the network. BitTorrent works best when others can connect to you, so allowing it at least on private networks is sensible. Downloads usually work without it too, but with fewer peers.

## First start

- Downloads go to **`Downloads\LocalTorrent`** in your user profile by default. Change it in **Settings → General → Default download folder**. The change applies to new torrents; existing ones stay in their folders.
- Set the language (Polish/English) and the theme (**System**, **Light**, **Dark**) in **Settings → General**.
- Settings are saved immediately; there is no "Save" button.
- Only one copy of the app can run at a time (see [Troubleshooting](troubleshooting.md#localtorrent-is-already-running)).

## Adding a torrent

You have several options:

- **The "Add torrent" button** (or **Ctrl+N**) opens the add dialog. Under **Source**, choose **Magnet link** or **.torrent file**.
- **Ctrl+V** anywhere in the window: if the clipboard holds a magnet link, the add dialog opens with the link filled in.
- **Drag and drop** a `.torrent` file anywhere on the window. Only `.torrent` files can be dropped.

The **Magnet link or info-hash** field accepts a link starting with `magnet:?` or a bare info-hash (40 hex characters or 32 base32 characters). `http://…` links to .torrent files are not supported: download the file and add it as a **.torrent file**.

In the add dialog you can also set:

- **Save to**: the folder for this torrent (type a full path; the folder must exist).
- **Add paused**: the torrent appears in the list but does not start downloading.
- **Use existing files**: if the files are already in the folder (downloaded earlier, for example), LocalTorrent checks them and downloads only missing or damaged pieces.

If a file with the same name is already in the target folder, nothing is overwritten. You see **"The file already exists"**: tick **Use existing files** or choose another folder.

### Choosing files

- **.torrent file:** after adding, the **Files** tab opens so you can choose what to download.
- **Magnet:** the metadata (the file list) must first arrive from peers. Until then the torrent shows **Metadata…** and nothing is written to disk. You pick files afterwards in the **Files** tab.

More about the file list: [Torrent list and details](torrents.md#choosing-files).

## Keyboard shortcuts

| Shortcut | Action |
|---|---|
| Ctrl+N | Add torrent |
| Ctrl+V | Paste a magnet link (outside text fields) |
| Ctrl+R / Ctrl+P | Resume / Pause the selected torrents |
| Ctrl+A | Select all in the list |
| Delete | Remove the selected torrents (asks first) |
| Alt+↑ / Alt+↓ | Move in the queue |
| ↑ ↓ Home End, Space | Move through the list, select |
| Shift+F10 or the menu key | Action menu for the row |
| Esc | Close details / clear selection |

Next: [Torrent list and details](torrents.md)
