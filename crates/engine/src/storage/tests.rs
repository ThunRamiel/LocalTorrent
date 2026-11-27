use std::sync::Arc;

use super::*;
use crate::api::{Language, Theme};

const A: &str = "d016d558f3b9944505ae2a2ea87ec12749f3add9";
const B: &str = "0123456789abcdef0123456789abcdef01234567";

fn id(s: &str) -> TorrentId {
    TorrentId::parse(s).unwrap()
}

fn torrent(s: &str, added_at: i64) -> StoredTorrent {
    StoredTorrent {
        id: id(s),
        name: format!("name-{s}"),
        metainfo: None,
        magnet: Some(format!("magnet:?xt=urn:btih:{s}")),
        save_path: PathBuf::from(r"C:\Downloads\ąę"),
        desired_state: DesiredState::Running,
        only_files: None,
        owns_files: false,
        added_at,
        completed_at: None,
        uploaded: 0,
        downloaded: 0,
        queue_pos: None,
        seed_ratio: None,
        seed_minutes: None,
        seeding_secs: 0,
    }
}

fn defaults() -> Settings {
    Settings::with_download_dir(PathBuf::from(r"C:\Default"))
}

fn tmp() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir
        .path()
        .join("nested")
        .join("sub")
        .join("localtorrent.db");
    (dir, path)
}

fn raw(path: &Path) -> Connection {
    Connection::open(path).unwrap()
}

#[test]
fn open_creates_dirs_migrates_and_reopens() {
    let (_d, path) = tmp();
    let s = Store::open(&path).unwrap();
    s.upsert_torrent(&torrent(A, 1)).unwrap();
    drop(s);
    let v: i64 = raw(&path)
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(v, SCHEMA_VERSION);
    let s = Store::open(&path).unwrap();
    assert_eq!(s.torrents().unwrap(), vec![torrent(A, 1)]);
}

#[test]
fn pragmas_are_effective() {
    let (_d, path) = tmp();
    let s = Store::open(&path).unwrap();
    let c = s.conn();
    let mode: String = c
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .unwrap();
    let sync: i64 = c.query_row("PRAGMA synchronous", [], |r| r.get(0)).unwrap();
    let fk: i64 = c
        .query_row("PRAGMA foreign_keys", [], |r| r.get(0))
        .unwrap();
    assert_eq!((mode.as_str(), sync, fk), ("wal", 2, 1));
}

#[test]
fn future_schema_is_refused_and_left_untouched() {
    let (_d, path) = tmp();
    drop(Store::open(&path).unwrap());
    raw(&path).pragma_update(None, "user_version", 99).unwrap();
    let err = Store::open(&path).err().expect("must refuse");
    assert_eq!(err.code(), "storage.io");
    assert!(err.to_string().contains("v99"), "{err}");
    let v: i64 = raw(&path)
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(v, 99, "never downgrade");
}

#[test]
fn corrupt_file_is_reported_not_overwritten() {
    let (_d, path) = tmp();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let junk = vec![0x5Au8; 8192];
    std::fs::write(&path, &junk).unwrap();
    let err = Store::open(&path).err().expect("must refuse");
    assert_eq!(err.code(), "storage.io");
    assert!(err.to_string().contains("corrupt"), "{err}");
    assert_eq!(std::fs::read(&path).unwrap(), junk);
}

#[test]
fn crud() {
    let (_d, path) = tmp();
    let s = Store::open(&path).unwrap();
    assert!(s.torrents().unwrap().is_empty());

    s.upsert_torrent(&torrent(B, 2)).unwrap();
    s.upsert_torrent(&torrent(A, 1)).unwrap();
    let ids: Vec<_> = s.torrents().unwrap().into_iter().map(|t| t.id).collect();
    assert_eq!(ids, vec![id(A), id(B)], "ordered by added_at");

    let a = id(A);
    s.set_desired_state(&a, DesiredState::Paused).unwrap();
    s.set_metainfo(&a, "real name", b"d4:infod...ee").unwrap();
    s.set_owns_files(&a, true).unwrap();
    s.set_only_files(&a, Some(&[0, 3, 7])).unwrap();
    s.add_transfer(&a, 10, 20).unwrap();
    s.add_transfer(&a, 5, 1).unwrap();
    s.mark_completed(&a, 1234).unwrap();

    let got = s.torrents().unwrap().remove(0);
    assert_eq!(
        got,
        StoredTorrent {
            name: "real name".into(),
            metainfo: Some(b"d4:infod...ee".to_vec()),
            desired_state: DesiredState::Paused,
            only_files: Some(vec![0, 3, 7]),
            owns_files: true,
            completed_at: Some(1234),
            uploaded: 15,
            downloaded: 21,
            ..torrent(A, 1)
        }
    );

    s.set_only_files(&a, None).unwrap();
    s.set_desired_state(&a, DesiredState::Completed).unwrap();
    let got = s.torrents().unwrap().remove(0);
    assert_eq!(got.only_files, None);
    assert_eq!(got.desired_state, DesiredState::Completed);

    s.delete_torrent(&a).unwrap();
    s.delete_torrent(&a).unwrap(); // idempotent
    let ids: Vec<_> = s.torrents().unwrap().into_iter().map(|t| t.id).collect();
    assert_eq!(ids, vec![id(B)]);
}

#[test]
fn updates_on_missing_torrent_are_not_found() {
    let (_d, path) = tmp();
    let s = Store::open(&path).unwrap();
    let a = id(A);
    let codes = [
        s.set_desired_state(&a, DesiredState::Paused),
        s.set_metainfo(&a, "n", b"x"),
        s.set_owns_files(&a, true),
        s.set_only_files(&a, None),
        s.add_transfer(&a, 1, 1),
        s.mark_completed(&a, 1),
    ]
    .map(|r| r.unwrap_err().code());
    assert!(codes.iter().all(|c| *c == "torrent.not_found"), "{codes:?}");
}

#[test]
fn upsert_keeps_lifetime_counters_and_added_at() {
    let (_d, path) = tmp();
    let s = Store::open(&path).unwrap();
    s.upsert_torrent(&torrent(A, 1)).unwrap();
    s.add_transfer(&id(A), 100, 200).unwrap();
    let mut t = torrent(A, 999);
    t.name = "renamed".into();
    t.desired_state = DesiredState::Paused;
    s.upsert_torrent(&t).unwrap();
    let got = s.torrents().unwrap().remove(0);
    assert_eq!(
        (
            got.name.as_str(),
            got.added_at,
            got.uploaded,
            got.downloaded
        ),
        ("renamed", 1, 100, 200)
    );
    assert_eq!(got.desired_state, DesiredState::Paused);
}

#[test]
fn add_transfer_saturates() {
    let (_d, path) = tmp();
    let s = Store::open(&path).unwrap();
    s.upsert_torrent(&torrent(A, 1)).unwrap();
    s.add_transfer(&id(A), u64::MAX, i64::MAX as u64 - 1)
        .unwrap();
    s.add_transfer(&id(A), 1, 5).unwrap();
    let got = s.torrents().unwrap().remove(0);
    assert_eq!(
        (got.uploaded, got.downloaded),
        (i64::MAX as u64, i64::MAX as u64)
    );
}

#[test]
fn bad_rows_are_reported_not_panicked() {
    let (_d, path) = tmp();
    let s = Store::open(&path).unwrap();
    s.upsert_torrent(&torrent(A, 1)).unwrap();
    let c = || s.conn();
    c().execute("UPDATE torrents SET id = 'not-a-hash'", [])
        .unwrap();
    let e = s.torrents().unwrap_err();
    assert_eq!(e.code(), "storage.io");
    assert!(e.to_string().contains("not-a-hash"), "{e}");

    c().execute("UPDATE torrents SET id = ?1, only_files = '[1,\"x\"]'", [A])
        .unwrap();
    assert!(s.torrents().unwrap_err().to_string().contains("only_files"));

    c().execute("UPDATE torrents SET only_files = NULL, uploaded = -5", [])
        .unwrap();
    assert!(s.torrents().unwrap_err().to_string().contains("uploaded"));
}

#[test]
fn unicode_path_round_trips() {
    let (_d, path) = tmp();
    let s = Store::open(&path).unwrap();
    let mut t = torrent(A, 1);
    t.save_path = PathBuf::from(r"D:\Pobrane\żółw 日本");
    s.upsert_torrent(&t).unwrap();
    assert_eq!(s.torrents().unwrap()[0].save_path, t.save_path);
}

#[test]
fn settings_round_trip() {
    let (_d, path) = tmp();
    let s = Store::open(&path).unwrap();
    assert_eq!(s.load_settings(&defaults()).unwrap(), None);
    let mut set = Settings::with_download_dir(PathBuf::from(r"E:\Torrents"));
    set.theme = Theme::Dark;
    set.language = Language::Pl;
    set.limits.up_kibps = Some(512);
    set.listen_port = 1234;
    set.dht = false;
    s.save_settings(&set).unwrap();
    s.save_settings(&set).unwrap(); // overwrite, not duplicate
    assert_eq!(s.load_settings(&defaults()).unwrap(), Some(set));
}

fn store_raw_settings(s: &Store, json: &str) {
    s.conn()
        .execute(
            "INSERT OR REPLACE INTO settings (key, value) VALUES ('settings', ?1)",
            [json],
        )
        .unwrap();
}

#[test]
fn settings_tolerant_decode() {
    let (_d, path) = tmp();
    let s = Store::open(&path).unwrap();

    // Missing fields (old DB) and unknown fields (newer DB) fall back / are ignored.
    store_raw_settings(
        &s,
        r#"{"theme":"dark","limits":{"downKibps":10},"futureThing":{"a":1}}"#,
    );
    let got = s.load_settings(&defaults()).unwrap().unwrap();
    let mut want = defaults();
    want.theme = Theme::Dark;
    want.limits.down_kibps = Some(10);
    assert_eq!(got, want);

    // A wrong-typed field falls back alone; the rest is kept.
    store_raw_settings(&s, r#"{"theme":"neon","listenPort":"x","dht":false}"#);
    let got = s.load_settings(&defaults()).unwrap().unwrap();
    let mut want = defaults();
    want.dht = false;
    assert_eq!(got, want);

    for garbage in ["not json {", "[1,2]", "null", "42", ""] {
        store_raw_settings(&s, garbage);
        assert_eq!(
            s.load_settings(&defaults()).unwrap(),
            Some(defaults()),
            "{garbage:?}"
        );
    }
}

#[test]
fn deleting_torrent_cascades_to_scans() {
    let (_d, path) = tmp();
    let s = Store::open(&path).unwrap();
    s.upsert_torrent(&torrent(A, 1)).unwrap();
    s.upsert_torrent(&torrent(B, 2)).unwrap();
    let insert = "INSERT INTO scans (torrent_id, file_path, verdict, findings, engines, scanned_at)
                  VALUES (?1, 'f', 'clean', '[]', '{}', 0)";
    s.conn().execute(insert, [A]).unwrap();
    s.conn().execute(insert, [B]).unwrap();
    // FK enforced: a scan for an unknown torrent is rejected.
    assert!(s.conn().execute(insert, ["ffff"]).is_err());

    s.delete_torrent(&id(A)).unwrap();
    let left: Vec<String> = {
        let c = s.conn();
        let mut st = c.prepare("SELECT torrent_id FROM scans").unwrap();
        st.query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    assert_eq!(left, vec![B.to_string()]);
}

#[test]
fn concurrent_use_from_two_threads() {
    let (_d, path) = tmp();
    let s = Arc::new(Store::open(&path).unwrap());
    s.upsert_torrent(&torrent(A, 1)).unwrap();
    let handles: Vec<_> = (0..2)
        .map(|_| {
            let s = Arc::clone(&s);
            std::thread::spawn(move || {
                for _ in 0..200 {
                    s.add_transfer(&id(A), 1, 2).unwrap();
                    s.torrents().unwrap();
                }
            })
        })
        .collect();
    for h in handles {
        h.join().unwrap();
    }
    let got = s.torrents().unwrap().remove(0);
    assert_eq!((got.uploaded, got.downloaded), (400, 800));
}

#[test]
fn durable_after_drop_without_close() {
    let (_d, path) = tmp();
    {
        let s = Store::open(&path).unwrap();
        s.upsert_torrent(&torrent(A, 1)).unwrap();
        s.add_transfer(&id(A), 7, 8).unwrap();
        s.save_settings(&defaults()).unwrap();
        // Leak instead of drop: simulates a crash (no close, no WAL checkpoint).
        std::mem::forget(s);
    }
    // The leaked connection still holds the instance lock, so open a copy of the files as a
    // crash would leave them.
    let copy = path.with_file_name("copy.db");
    std::fs::copy(&path, &copy).unwrap();
    let wal = |p: &Path| PathBuf::from(format!("{}-wal", p.display()));
    std::fs::copy(wal(&path), wal(&copy)).unwrap();
    let s = Store::open(&copy).unwrap();
    let got = s.torrents().unwrap().remove(0);
    assert_eq!((got.uploaded, got.downloaded), (7, 8));
    assert_eq!(s.load_settings(&defaults()).unwrap(), Some(defaults()));
}

#[test]
fn sqlite_errors_map_to_storage_codes() {
    let f = |code| {
        map_err(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(code),
            None,
        ))
        .code()
    };
    use rusqlite::ffi;
    assert_eq!(f(ffi::SQLITE_FULL), "storage.disk_full");
    assert_eq!(f(ffi::SQLITE_READONLY), "storage.permission_denied");
    assert_eq!(f(ffi::SQLITE_PERM), "storage.permission_denied");
    assert_eq!(f(ffi::SQLITE_BUSY), "storage.file_locked");
    assert_eq!(f(ffi::SQLITE_LOCKED), "storage.file_locked");
    assert_eq!(f(ffi::SQLITE_CORRUPT), "storage.io");
    assert_eq!(f(ffi::SQLITE_NOTADB), "storage.io");
    assert_eq!(f(ffi::SQLITE_IOERR), "storage.io");
}

#[test]
fn store_is_send_sync() {
    fn assert<T: Send + Sync>() {}
    assert::<Store>();
}

#[test]
fn queue_seed_options_and_seeding_secs() {
    let (_d, p) = tmp();
    let s = Store::open(&p).unwrap();
    let a = id(A);
    s.upsert_torrent(&StoredTorrent {
        queue_pos: Some(4),
        seed_ratio: Some(1.5),
        seed_minutes: Some(90),
        seeding_secs: 999, // a new row takes the given value
        ..torrent(A, 1)
    })
    .unwrap();
    let got = s.torrents().unwrap().remove(0);
    assert_eq!(
        (
            got.queue_pos,
            got.seed_ratio,
            got.seed_minutes,
            got.seeding_secs
        ),
        (Some(4), Some(1.5), Some(90), 999)
    );

    s.set_queue_pos(&a, Some(0)).unwrap();
    s.set_seed_options(&a, None, Some(5)).unwrap();
    s.add_seeding_secs(&a, 1).unwrap();
    s.add_seeding_secs(&a, u64::MAX).unwrap(); // saturates
    let got = s.torrents().unwrap().remove(0);
    assert_eq!(
        (
            got.queue_pos,
            got.seed_ratio,
            got.seed_minutes,
            got.seeding_secs
        ),
        (Some(0), None, Some(5), i64::MAX as u64)
    );

    // Upsert of an existing row keeps the counter but takes the user options.
    s.upsert_torrent(&StoredTorrent {
        queue_pos: Some(2),
        seeding_secs: 0,
        ..torrent(A, 1)
    })
    .unwrap();
    let got = s.torrents().unwrap().remove(0);
    assert_eq!(got.seeding_secs, i64::MAX as u64);
    assert_eq!((got.queue_pos, got.seed_minutes), (Some(2), None));

    let b = id(B);
    for r in [
        s.set_queue_pos(&b, Some(1)),
        s.set_seed_options(&b, Some(1.0), None),
        s.add_seeding_secs(&b, 1),
    ] {
        assert_eq!(r.unwrap_err().code(), "torrent.not_found");
    }
}

#[test]
fn second_open_of_the_same_db_is_refused_until_closed() {
    let (_d, path) = tmp();
    let s = Store::open(&path).unwrap();
    let err = Store::open(&path)
        .err()
        .expect("second instance must be refused");
    assert_eq!(err.code(), "storage.file_locked");
    // The first instance still works after the refused open.
    s.upsert_torrent(&torrent(A, 1)).unwrap();
    drop(s);
    assert_eq!(Store::open(&path).unwrap().torrents().unwrap().len(), 1);
}

#[test]
fn v1_database_migrates_to_v2_keeping_rows() {
    let (_d, path) = tmp();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    {
        let c = raw(&path);
        c.execute_batch(SCHEMA_V1).unwrap();
        c.pragma_update(None, "user_version", 1).unwrap();
        c.execute(
            "INSERT INTO torrents (id, name, save_path, desired_state, added_at)
             VALUES (?1, 'old', 'C:/x', 'running', 1)",
            [A],
        )
        .unwrap();
        c.execute(
            "INSERT INTO scans (torrent_id, file_path, verdict, findings, engines, scanned_at)
             VALUES (?1, 'f', '{}', '[]', '{}', 0)",
            [A],
        )
        .unwrap();
    }
    let s = Store::open(&path).unwrap();
    assert_eq!(s.torrents().unwrap()[0].name, "old");
    let rows = s.scans(&id(A)).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].layers, "{}", "v1 rows get the column default");
    let v: i64 = s
        .conn()
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(v, 2);
}

#[test]
fn scans_are_replaced_per_torrent() {
    let (_d, path) = tmp();
    let s = Store::open(&path).unwrap();
    s.upsert_torrent(&torrent(A, 1)).unwrap();
    s.upsert_torrent(&torrent(B, 2)).unwrap();
    let row = |f: &str, at| ScanRow {
        file_path: PathBuf::from(f),
        sha256: None,
        verdict: r#"{"kind":"noFindings"}"#.into(),
        findings: "[]".into(),
        engines: "{}".into(),
        layers: "{}".into(),
        scanned_at: at,
    };
    assert!(s.scans(&id(A)).unwrap().is_empty());
    s.replace_scans(&id(A), &[row("a1", 1), row("a2", 1)])
        .unwrap();
    s.replace_scans(&id(B), &[row("b", 1)]).unwrap();
    s.replace_scans(&id(A), &[row("a3", 2)]).unwrap();
    assert_eq!(s.scans(&id(A)).unwrap(), vec![row("a3", 2)]);
    assert_eq!(s.scans(&id(B)).unwrap(), vec![row("b", 1)]);
    // Scan of an unknown torrent: FK error, nothing replaced.
    assert!(
        s.replace_scans(
            &id("ffffffffffffffffffffffffffffffffffffffff"),
            &[row("x", 3)]
        )
        .is_err()
    );
}

#[test]
fn quarantine_records() {
    let (_d, path) = tmp();
    let s = Store::open(&path).unwrap();
    s.upsert_torrent(&torrent(A, 1)).unwrap();
    assert!(s.list_quarantine().unwrap().is_empty());
    let q1 = s
        .insert_quarantine(&id(A), Path::new(r"C:\d\bad.exe"), "aa", "yara.X", 5)
        .unwrap();
    let q2 = s
        .insert_quarantine(&id(A), Path::new(r"C:\d\b2.exe"), "bb", "yara.Y", 6)
        .unwrap();
    assert_ne!(q1, q2);
    s.set_quarantine_sha256(q2, "cc").unwrap();
    // Entries outlive their torrent (no FK): the files are still in quarantine.
    s.delete_torrent(&id(A)).unwrap();
    let all = s.list_quarantine().unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].original_path, PathBuf::from(r"C:\d\bad.exe"));
    assert_eq!(all[0].torrent_id, Some(id(A)));
    assert_eq!(all[1].sha256, "cc");
    s.mark_restored(q1, 9).unwrap();
    assert!(
        s.quarantine_entry(q1).unwrap().is_none(),
        "restored is gone"
    );
    assert_eq!(s.quarantine_entry(q2).unwrap().unwrap().reason, "yara.Y");
    s.delete_quarantine(q2).unwrap();
    assert!(s.list_quarantine().unwrap().is_empty());
}
