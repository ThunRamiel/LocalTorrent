# FAQ

[← Contents](README.md)

**Is LocalTorrent free?**
Yes. It is open source software under the Apache-2.0 license.

**Do I need an account, or internet access beyond BitTorrent itself?**
No. The app does not connect to any server run by its authors (see [Privacy](privacy.md)).

**Why does Windows or my antivirus warn about the installer?**
The app is not code-signed yet. Details: [Getting started](getting-started.md#smartscreen-or-antivirus-warning).

**Where are my downloaded files?**
In `Downloads\LocalTorrent` by default. The exact folder of a torrent is in **Details → Overview → Save folder**.

**A magnet has shown "Metadata…" and 0 peers for a long time. What now?**
Most often it is a VPN without P2P support. Switch to a P2P server or turn the VPN off (your IP then becomes visible). See [Troubleshooting](troubleshooting.md#no-p2p-connections--check-your-vpn).

**A torrent shows "Completed" and uploads nothing. Is that a bug?**
No: it reached its seeding goal. To keep seeding, raise the goal and click **Resume** (see [Seeding goals](torrents.md#seeding-goals)).

**Why can't I clear the last file?**
A torrent must have at least one file selected. If you do not want to download anything, pause or remove the torrent.

**I changed network settings and nothing happened.**
Settings in the **Network** section (port, DHT, UPnP, interface) apply after a restart. Close and reopen the app.

**Does closing the window stop downloads?**
Yes, closing the window quits the app. On the next start torrents come back in the state they were in.

**DeepGuard says "No threats found". So the file is safe?**
Not necessarily. It only means "no known threats found". See [DeepGuard](deepguard.md#no-known-threats-found-is-not-a-guarantee).

**Why does almost every movie get "No threats (partial)"?**
For files larger than 64 MiB only the beginning and the end are checked. See [DeepGuard](deepguard.md#layers).

**Will DeepGuard delete my files?**
No. Files judged malicious are moved to quarantine, where you can restore them. Suspicious files are only flagged.

**Can I turn DeepGuard off?**
Yes: **Settings → DeepGuard**. Your antivirus keeps working independently of LocalTorrent.

**Does LocalTorrent support connection encryption (MSE/PE)?**
Not yet. Peers that require encryption will not connect.

**Is there RSS, search, a Web UI or streaming?**
No. See [what LocalTorrent does not have](README.md#what-localtorrent-does-not-have-yet).

**Can I run two copies of the app?**
No, only one runs at a time. See [LocalTorrent is already running](troubleshooting.md#localtorrent-is-already-running).
