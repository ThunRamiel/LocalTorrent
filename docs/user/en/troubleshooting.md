# Troubleshooting

[← Contents](README.md)

## "No P2P connections – check your VPN"

**Symptoms:** the status bar shows **No P2P connections – check your VPN** and a notice says "For several minutes no tracker, DHT node or peer could be reached…". Often a magnet sits at **Metadata…** with 0 peers and the download does not start.

LocalTorrent shows this warning when no tracker, DHT node or peer has answered for about 2.5 minutes of active work.

**Most common cause: a VPN without P2P support.** Many VPNs silently block BitTorrent on their regular servers (websites work, torrents do not). What to do:

1. **Switch to your VPN's P2P server** (often labelled "P2P" or "torrent"). This is the best fix.
2. Or **turn the VPN off**. Keep in mind: your real IP address will then be visible to other BitTorrent users.
3. If you pinned traffic to the VPN interface, switching servers usually changes the interface's address: LocalTorrent then pauses transfers (kill switch) and afterwards uses the new address. Without **Resume automatically when the interface returns**, click **Resume** afterwards. If the VPN uses a different interface after switching, choose it in Settings and restart the app (see [Network and VPN](network-vpn.md)).

**Other possible causes:**

- A **firewall** (Windows or another security program) blocks LocalTorrent. Check that the app has network access.
- Your **internet provider or a company/school/hotel network** blocks BitTorrent.
- The torrent simply has no seeds or peers right now. Only waiting or another source helps then.

When connections come back, you see "BitTorrent connections work again."

### Magnet stuck on metadata

A magnet needs the file list from peers. If no peer sends it within 10 minutes, the torrent goes to **Error** (**No metadata**). First check the causes above (the VPN!), then click **Resume** or **Try again**.

## "The download folder is missing"

**Symptoms:** a banner "Folder … is missing. Stopped torrents: N. Reconnect the drive, then resume.", and torrents in **Error** with **Folder missing**.

The save folder is gone, most often because you unplugged an external or network drive, or its drive letter changed.

1. Reconnect the drive (with the same drive letter).
2. Click **Resume** on the torrents.

## LocalTorrent is already running

Only one copy of LocalTorrent can run at a time (both would use the same database). If you start the app a second time, the second copy does not start, and the log records a `storage.file_locked` error.

- Check the taskbar. If you cannot see the window, look for the LocalTorrent process in Task Manager.
- If the previous copy hangs, end it in Task Manager and start the app again.

The same code (**File in use**) can appear on a torrent when another program keeps one of its files open (a video player or an antivirus, for example). Close that program and click **Resume**.

## Peers that require encryption

LocalTorrent does not support BitTorrent protocol encryption (MSE/PE) yet. Peers set to "require encryption" will not connect to LocalTorrent. That is usually a small part of a swarm, but it can matter for torrents with very few peers. This is a known limitation.

## The antivirus blocks new files

An antivirus with real-time protection may block, hold or remove a file while it is being written or right after the download. Then:

- the torrent shows **Blocked by antivirus** ("Your antivirus blocked or removed this file."),
- in the DeepGuard report the file is **Not scanned** with the reason "The file was blocked or removed, usually by your antivirus."

What to do:

1. Check your antivirus's history or quarantine: it shows what was blocked and why.
2. If the antivirus judged the file dangerous, the safest choice is not to restore it.
3. If you are sure it is a false positive, report it to the antivirus vendor and follow their instructions. Then click **Resume**; missing pieces are downloaded again.

LocalTorrent never turns off or bypasses your antivirus.

## Other errors

| Message | What to do |
|---|---|
| **Disk full** | Free some space, then **Resume**. |
| **No permission** | Choose a folder you can write to (in your user profile, for example). |
| "The torrent contains an unsafe file path and was rejected." | The torrent tried to write a file outside the target folder or with a forbidden name. This is protection, not an app bug. |
| "BitTorrent v2-only torrents are not supported yet." | You need a v1 or hybrid version of this torrent. |
| "This torrent is already on the list." | A torrent with this info-hash has already been added. |
| "Unexpected error. Details are in the log." | Look at the logs (see [Privacy](privacy.md#logs)) and report the problem. |

If an error shows a **Technical details** field, include its text when you report a problem.

Next: [DeepGuard and quarantine](deepguard.md)
