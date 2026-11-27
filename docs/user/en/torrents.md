# Torrent list and details

[← Contents](README.md)

## The torrent list

Each row shows, among others, **Name**, **Progress**, **State**, **Download speed**, **Upload speed**, **ETA**, **Ratio**, **Peers** and **DeepGuard**. Click a column header to sort. The **Search by name** field filters the list.

Clicking a row opens the details panel on the right (close it with **Esc** or ×). Selecting several torrents (Ctrl/Shift + click) gives you the bulk actions **Resume all** and **Pause all**.

### States

| State | Meaning |
|---|---|
| **Metadata…** | A magnet is waiting for the file list from peers. Nothing is written yet. |
| **Checking** | LocalTorrent checks data already on disk (after **Use existing files**, for example). |
| **Downloading** | The selected files are downloading. |
| **Seeding** | The selected files are complete; the torrent uploads to others. |
| **Queued** | Waiting for a free slot (see [Queue](#queue)). |
| **Paused** | Stopped by you (or by the kill switch). |
| **Completed** | The seeding goal was reached; the torrent no longer uploads (see [Seeding goals](#seeding-goals)). |
| **Error** | Something needs your attention, for example **Folder missing**, **Disk full**, **No permission**, **File in use**, **Blocked by antivirus**, **No metadata**. The details have a **Try again** button; **Resume** retries too. |

When you close and reopen the app, torrents come back in the state they were in.

### Progress

The progress bar refers to the **selected** files. "Seeding" means all selected files are complete, even if you cleared some of the torrent's files. The **Overview** tab also shows **Downloaded in total**, **Uploaded in total**, **Seeding time**, **Save folder**, **Failed hash checks** and **Info-hash**, among others.

### Filters

| Filter | Shows |
|---|---|
| **All** | everything |
| **Downloading** | Downloading, Metadata… and Checking |
| **Seeding** | Seeding |
| **Queued** | Queued |
| **Completed** | Completed, plus seeding torrents that already have all selected files |
| **Paused** | Paused |
| **Errors** | Error |
| **Security** | torrents with a DeepGuard result that needs attention: **Notes**, **Suspicious**, **Quarantine**, **Not scanned** |

## Choosing files

In the **Files** tab you tick which files to download. After a change a bar with **Apply** and **Undo** appears.

Rules:

- **At least one file must stay selected.** The last selected file cannot be cleared. If you do not want to download anything, pause or remove the torrent.
- Cleared files are neither downloaded nor seeded. Data already downloaded stays on disk.
- The torrent folder may contain empty (or partly filled) files for cleared entries. That is normal BitTorrent engine behaviour: pieces that straddle a selected file have to be stored somewhere.
- Files marked **In quarantine** cannot be selected. Restore them in the **Quarantine** view first (see [DeepGuard](deepguard.md#quarantine)).
- The file selection cannot be changed before a magnet's metadata arrives, or during a check.

## Queue

The queue decides which torrents get a free slot first. Set the limits in **Settings → Queue**:

- **Max. active downloads** (default 3),
- **Max. active seeds** (default 5),
- 0 = no limit.

Torrents beyond the limit wait as **Queued**. Downloads and seeds share one order, but slots are counted separately. Paused torrents, torrents with an error and torrents being checked do not take a slot. Completed torrents are not queued.

Change the order in the **Queue** view (**To the top**, **Up**, **Down**, **To the bottom**) or in the torrent list with **Alt+↑ / Alt+↓**.

## Seeding goals

A seeding goal decides when a torrent stops uploading:

- **Target ratio**: uploaded data divided by downloaded data (1.0 = you uploaded as much as you downloaded).
- **Seeding time in minutes**.

When a torrent reaches **any** enabled goal, it stops uploading and becomes **Completed**. Without any goal torrents seed without end (the default).

**Globally:** **Settings → Seeding → Seeding goals**. Changes apply immediately.

**For one torrent:** **Details → Options → Seeding goal**:

- **Global settings**: the torrent uses the values from Settings.
- **Custom for this torrent**: enter **Ratio** and/or **Time (min)**. Note: in the current version an empty field in this mode means "use the global value of that kind", not "no goal". To be sure, fill in both fields.

Ratio and seeding time count over the torrent's whole lifetime (across app restarts too).

**Want to keep seeding after the goal?** Raise the goal first (for example in **Options → Custom for this torrent**), then click **Resume**. If you resume a torrent without changing a goal that is still met, it becomes **Completed** again after a moment.

## Speed limits

**Settings → Speed → Speed limits**: download and upload separately, for all torrents together. They apply immediately. There are no per-torrent limits.

## Removing

**Remove…** (row menu, the Delete key or **Options → Remove from list…**) asks for confirmation. By default the torrent only disappears from the list and the files stay. With **Also delete downloaded files from disk** ticked, only files belonging to the torrent are deleted. Quarantined files and files that existed before stay.

Next: [Network and VPN](network-vpn.md)
