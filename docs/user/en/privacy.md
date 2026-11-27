# Privacy and security

[← Contents](README.md)

## No cloud, no telemetry

LocalTorrent has no account, server or cloud. It sends no usage statistics, no crash reports and no data about you or your torrents to the app's authors. It does not check for updates on its own either (the current version has no automatic updates).

### What network traffic the app sends

Only the traffic BitTorrent needs:

- **peers**: connections to other members of the swarm (TCP and uTP), including peer exchange (PEX);
- **trackers** listed in the .torrent file or magnet link (HTTP, HTTPS, UDP);
- **DHT**: the trackerless peer-finding network; to get started it contacts the public nodes `dht.transmissionbt.com` and `dht.libtorrent.org` (turn DHT off in **Settings → Network**);
- **DNS lookups** of tracker and DHT node names, through the Windows system resolver;
- on the local network only: **UPnP** (asking the router to forward the port) and **LSD** (local peer discovery), unless you pinned traffic to an interface.

Keep in mind that every BitTorrent client works this way: trackers and the peers you connect to see your IP address. To hide it, use a VPN that supports P2P and pin traffic to its interface (see [Network and VPN](network-vpn.md)).

### Antivirus

DeepGuard hands files to your installed antivirus for scanning through the Windows AMSI interface (or through Microsoft Defender). LocalTorrent itself sends nothing, but your antivirus may, according to **its own** settings, send suspicious samples to its vendor's cloud (for example "cloud-delivered protection" and "automatic sample submission" in Microsoft Defender). You find those settings in your antivirus. You can also turn off **Use the installed antivirus** in **Settings → DeepGuard**; the results are then marked as incomplete.

## Where your data lives

| What | Where |
|---|---|
| Downloaded files | by default `Downloads\LocalTorrent` (`%USERPROFILE%\Downloads\LocalTorrent`), or the folder chosen when adding |
| App data | `%LOCALAPPDATA%\io.github.localtorrent\` |
| ↳ database (torrent list, settings, DeepGuard reports) | `localtorrent.db` |
| ↳ download state (which pieces are done) | `fastresume\` |
| ↳ DHT state | `dht\` |
| ↳ quarantine | `quarantine\` |
| ↳ logs | `logs\` |

To open that folder, type `%LOCALAPPDATA%\io.github.localtorrent` in the File Explorer address bar. Windows also keeps the data of the WebView2 component, which draws the app window, in the same folder.

Downloaded files are never stored in the database, only as regular files on disk.

## Logs

- Folder: `%LOCALAPPDATA%\io.github.localtorrent\logs\`.
- One file per day (`localtorrent.YYYY-MM-DD.log`); the last 14 days are kept.
- Logs stay on your computer. They may contain torrent names, file paths and network addresses, so look through them before you send them to anyone (when reporting a bug, for example).
- Advanced: set the detail level with the `LOCALTORRENT_LOG` environment variable (for example `debug`); the default is `info`.

## Uninstalling

Uninstall LocalTorrent from **Windows Settings → Apps**. Downloaded files stay in the download folder. To remove everything, check after uninstalling whether the `%LOCALAPPDATA%\io.github.localtorrent` folder is gone and delete it manually if needed. **Note:** the `quarantine\` subfolder may contain files judged malicious.

Next: [FAQ](faq.md)
