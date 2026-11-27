# DeepGuard and quarantine

[← Contents](README.md)

DeepGuard checks downloaded files before you open them. It does not replace your antivirus; it works with it. Files are **never run or opened** during a scan.

## When a scan runs

- Automatically, once all **selected** files of a torrent have downloaded (the option **Scan torrents when they complete**, on by default). Partial data is not assessed: while downloading, the DeepGuard column shows **After completion**.
- Manually: **Scan again** (torrent menu or the **Security** tab). It works only on a fully downloaded torrent.
- The torrent keeps seeding normally while it is scanned.

Settings: **Settings → DeepGuard** (**DeepGuard**, **Scan torrents when they complete**, **Use the installed antivirus**). All are on by default.

## Layers

The result for each file is in **Details → Security**, split into layers:

| Layer | What it checks |
|---|---|
| **File type** | Recognises the real type from the content (for example **Windows program (PE)**, **ZIP archive**, **MP4 video**) and compares it with the extension. |
| **Heuristics** | Suspicious patterns: a program pretending to be a video, a double extension (`movie.mp4.exe`), hidden characters that reverse text direction in a name, programs or scripts in a torrent that looks like media. |
| **Archives** | Looks inside ZIP archives (with limits on depth, size and file count, so a "ZIP bomb" cannot hang your computer). The contents of RAR and 7z archives are not unpacked. |
| **YARA rules** | A bundled rule set that recognises known threats. |
| **Antivirus** | Your installed antivirus through the Windows **AMSI** interface (Norton, Microsoft Defender, ESET, for example). If AMSI does not work and Microsoft Defender is active, Defender (`MpCmdRun`) is used. The detected antivirus is named in **Settings → DeepGuard** and in the status bar (**DeepGuard active · …**). |

**Large files:** for files larger than 64 MiB, the YARA rules and the antivirus see only the first and last 16 MiB. That is why, for example, movie torrents usually get a "partial scan" result.

## What the results mean

| Result (DeepGuard column) | Meaning |
|---|---|
| **After completion** | Still downloading; the scan runs once it completes. |
| **Not scanned yet** | No report, for example because automatic scanning is off. You can click **Scan again**. |
| **Scanning…** | A scan is in progress. |
| **No threats found** | **No known threats found.** |
| **No threats (partial)** | No known threats found, but not everything could be checked (see the layers). |
| **Notes** | Minor notes, no threat. Worth a look. |
| **Suspicious** | The files look unusual. They are **not** quarantined: the decision is yours. You can choose **Don't download or seed this file**. Do not run them unless you know what they are. |
| **Quarantine** | A malicious file was found and moved to quarantine. The torrent's other files keep seeding. |
| **Not scanned** | Not all layers were checked, for example no usable antivirus, the antivirus returned an error, an administrator policy blocked the scan, or the file was blocked or removed by your antivirus. Try **Scan again**. |

A torrent gets the worst result among its files, and "Not scanned" always outranks "No threats found". A file that was not checked never hides behind a green result.

### "No known threats found" is not a guarantee

No scanner detects 100% of threats. Scanners only recognise what they already know, and new malware can slip through. Valid piece hashes only mean the file arrived undamaged, not that it is safe. Run programs only from sources you trust.

## Quarantine

When DeepGuard judges a file **malicious**:

1. The file is **moved** (never deleted) to the quarantine folder, without an extension, so it cannot be run by accident.
2. The file is deselected in its torrent: it is neither seeded nor downloaded again. In the file list it is marked **In quarantine**.
3. The torrent's other files keep working normally. If no other file is left in the torrent, the torrent is paused.

Quarantine folder: `%LOCALAPPDATA%\io.github.localtorrent\quarantine` (see [Privacy](privacy.md#where-your-data-lives)).
Quarantined files are **not** deleted with the torrent, even when you tick **Also delete downloaded files from disk**. The entry stays in the **Quarantine** view after the torrent is removed too (marked **(torrent removed)**).

### Restoring a file

1. Open the **Quarantine** view and click **Restore…** next to the file.
2. Read the warning and tick **I understand the risk and want to restore this file**.
3. Click **Restore file** (or **Keep in quarantine** if you change your mind).

What happens then:

- The file goes back to its original place (nothing is overwritten; if another file is there now, the restore is refused).
- The file is selected in its torrent again, so **it will be uploaded to others again**. If the torrent no longer exists, the file only goes back to disk.
- The "malicious" verdict stays in the report. Restoring does not change it.
- Your antivirus may block or remove the file again. That is its right; LocalTorrent does not bypass it.

## What DeepGuard never does

- It never turns off, pauses or bypasses your antivirus (Microsoft Defender, Norton or any other).
- It never silently deletes files.
- It never classifies an unknown file as malicious automatically.
- It never runs or opens the files it scans.

Next: [Privacy and security](privacy.md)
