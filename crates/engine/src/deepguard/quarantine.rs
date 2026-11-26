//! Quarantine moves (contracts.md §9). Files are moved, never deleted without a verified copy,
//! and nothing is ever overwritten. DB records are the caller's job (integration).

use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

use sha2::{Digest, Sha256};

use crate::api::{EngineError, QuarantineId, StorageError};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredFile {
    /// `<quarantine_dir>\<id>`, no extension.
    pub stored_path: PathBuf,
    pub original_path: PathBuf,
    /// Lowercase hex sha256 of the stored file.
    pub sha256: String,
    pub size: u64,
}

fn io_err(e: io::Error, path: &Path) -> EngineError {
    if e.kind() == io::ErrorKind::AlreadyExists {
        StorageError::FileExists(path.to_path_buf()).into()
    } else {
        StorageError::from(&e).into()
    }
}

fn hex(bytes: &[u8]) -> String {
    data_encoding::HEXLOWER.encode(bytes)
}

/// Streaming sha256 (constant memory, any file size).
pub fn sha256_file(path: &Path) -> io::Result<String> {
    let mut f = File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            return Ok(hex(&h.finalize()));
        }
        h.update(&buf[..n]);
    }
}

/// Moves `src` to `<quarantine_dir>\<id>`.
pub fn quarantine_file(
    src: &Path,
    quarantine_dir: &Path,
    id: QuarantineId,
) -> Result<StoredFile, EngineError> {
    fs::create_dir_all(quarantine_dir).map_err(|e| io_err(e, quarantine_dir))?;
    let dst = quarantine_dir.join(id.to_string());
    let sha256 = move_no_replace(src, &dst)?;
    let size = fs::metadata(&dst).map_err(|e| io_err(e, &dst))?.len();
    Ok(StoredFile {
        stored_path: dst,
        original_path: src.to_path_buf(),
        sha256,
        size,
    })
}

/// Moves a quarantined file back. Refuses if `original` is taken (never overwrites) or if
/// the stored file no longer matches the recorded hash.
pub fn restore(stored: &Path, original: &Path, expected_sha256: &str) -> Result<(), EngineError> {
    if fs::symlink_metadata(original).is_ok() {
        return Err(StorageError::FileExists(original.to_path_buf()).into());
    }
    let actual = sha256_file(stored).map_err(|e| io_err(e, stored))?;
    if !actual.eq_ignore_ascii_case(expected_sha256) {
        return Err(StorageError::Io(format!(
            "quarantined file {} does not match its recorded sha256; not restored",
            stored.display()
        ))
        .into());
    }
    if let Some(parent) = original.parent() {
        fs::create_dir_all(parent).map_err(|e| io_err(e, parent))?;
    }
    move_no_replace(stored, original).map(|_| ())
}

/// Atomic rename without replacing; across volumes falls back to copy + verify + delete.
/// Returns the sha256 of the file at `dst`.
fn move_no_replace(src: &Path, dst: &Path) -> Result<String, EngineError> {
    match rename_no_replace(src, dst) {
        Ok(()) => sha256_file(dst).map_err(|e| io_err(e, dst)),
        Err(e) if is_cross_volume(&e) => copy_verify_delete(src, dst),
        Err(e) => Err(io_err(e, dst)),
    }
}

#[cfg(windows)]
fn is_cross_volume(e: &io::Error) -> bool {
    e.raw_os_error() == Some(17) // ERROR_NOT_SAME_DEVICE
}
#[cfg(not(windows))]
fn is_cross_volume(e: &io::Error) -> bool {
    e.raw_os_error() == Some(18) // EXDEV
}

#[cfg(windows)]
fn rename_no_replace(src: &Path, dst: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
    let wide = |p: &Path| -> Vec<u16> { p.as_os_str().encode_wide().chain([0]).collect() };
    let (s, d) = (wide(src), wide(dst));
    // Flags 0: no MOVEFILE_REPLACE_EXISTING, no MOVEFILE_COPY_ALLOWED (we verify copies ourselves).
    // SAFETY: both buffers are NUL-terminated UTF-16 and outlive the call.
    if unsafe { MoveFileExW(s.as_ptr(), d.as_ptr(), 0) } == 0 {
        let e = io::Error::last_os_error();
        // ERROR_ALREADY_EXISTS / ERROR_FILE_EXISTS
        return Err(match e.raw_os_error() {
            Some(183) | Some(80) => io::Error::new(io::ErrorKind::AlreadyExists, e),
            _ => e,
        });
    }
    Ok(())
}

#[cfg(not(windows))]
fn rename_no_replace(src: &Path, dst: &Path) -> io::Result<()> {
    // shortcut: check-then-rename has a small race; the app targets Windows (atomic path above).
    if fs::symlink_metadata(dst).is_ok() {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    fs::rename(src, dst)
}

/// Cross-volume move: copy to a new `dst` (never overwrite) while hashing, fsync, re-read and
/// compare, and only then delete `src`. On any failure `src` stays and the partial copy is removed.
pub fn copy_verify_delete(src: &Path, dst: &Path) -> Result<String, EngineError> {
    let mut out = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dst)
        .map_err(|e| io_err(e, dst))?;
    let copied = (|| -> io::Result<String> {
        let mut input = File::open(src)?;
        let mut h = Sha256::new();
        let mut buf = vec![0u8; 1 << 20];
        loop {
            let n = input.read(&mut buf)?;
            if n == 0 {
                break;
            }
            h.update(&buf[..n]);
            out.write_all(&buf[..n])?;
        }
        out.sync_all()?;
        Ok(hex(&h.finalize()))
    })();
    drop(out);
    let cleanup = |err: EngineError| {
        let _ = fs::remove_file(dst); // src is intact; a leftover partial copy is only clutter
        Err(err)
    };
    let src_sha = match copied {
        Ok(s) => s,
        Err(e) => return cleanup(io_err(e, src)),
    };
    match sha256_file(dst) {
        Ok(d) if d == src_sha => {}
        Ok(_) => {
            return cleanup(
                StorageError::Io(format!("copy of {} failed verification", src.display())).into(),
            );
        }
        Err(e) => return cleanup(io_err(e, dst)),
    }
    // Verify the source did not change under us before deleting it.
    match sha256_file(src) {
        Ok(s) if s == src_sha => {}
        Ok(_) => {
            return cleanup(
                StorageError::Io(format!("{} changed while copying", src.display())).into(),
            );
        }
        Err(e) => return cleanup(io_err(e, src)),
    }
    if let Err(e) = fs::remove_file(src) {
        // Keep exactly one copy: the source stays where it was.
        return cleanup(io_err(e, src));
    }
    Ok(src_sha)
}

/// Writes a Mark-of-the-Web (`Zone.Identifier`, ZoneId=3 = Internet) stream so SmartScreen and
/// Office warn when the file is opened. Main data stream is untouched. Fails on non-NTFS volumes.
#[cfg(windows)]
pub fn mark_of_the_web(path: &Path) -> Result<(), EngineError> {
    if !path.is_file() {
        return Err(StorageError::PathInvalid(path.display().to_string()).into());
    }
    let mut ads = path.as_os_str().to_owned();
    ads.push(":Zone.Identifier");
    fs::write(&ads, b"[ZoneTransfer]\r\nZoneId=3\r\n").map_err(|e| io_err(e, path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quarantine_and_restore_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("sub").join("bad.exe");
        fs::create_dir_all(src.parent().unwrap()).unwrap();
        fs::write(&src, b"pretend payload").unwrap();
        let qdir = dir.path().join("quarantine");

        let stored = quarantine_file(&src, &qdir, 42).unwrap();
        assert_eq!(stored.stored_path, qdir.join("42"));
        assert_eq!(stored.original_path, src);
        assert_eq!(stored.size, 15);
        assert_eq!(stored.sha256, hex(&Sha256::digest(b"pretend payload")));
        assert!(!src.exists());
        assert_eq!(fs::read(&stored.stored_path).unwrap(), b"pretend payload");

        // Same id twice must not overwrite the first stored file.
        fs::write(&src, b"other").unwrap();
        assert!(matches!(
            quarantine_file(&src, &qdir, 42),
            Err(EngineError::Storage(StorageError::FileExists(_)))
        ));
        fs::remove_file(&src).unwrap();

        restore(&stored.stored_path, &src, &stored.sha256).unwrap();
        assert_eq!(fs::read(&src).unwrap(), b"pretend payload");
        assert!(!stored.stored_path.exists());
    }

    #[test]
    fn restore_never_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.bin");
        fs::write(&src, b"original").unwrap();
        let stored = quarantine_file(&src, &dir.path().join("q"), 1).unwrap();
        fs::write(&src, b"new file the user created").unwrap();
        assert!(matches!(
            restore(&stored.stored_path, &src, &stored.sha256),
            Err(EngineError::Storage(StorageError::FileExists(_)))
        ));
        assert_eq!(fs::read(&src).unwrap(), b"new file the user created");
        assert!(stored.stored_path.exists());
    }

    #[test]
    fn restore_refuses_tampered_file() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.bin");
        fs::write(&src, b"original").unwrap();
        let stored = quarantine_file(&src, &dir.path().join("q"), 1).unwrap();
        fs::write(&stored.stored_path, b"changed").unwrap();
        assert!(restore(&stored.stored_path, &src, &stored.sha256).is_err());
        assert!(!src.exists());
    }

    #[test]
    fn copy_verify_delete_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src.bin");
        let data: Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();
        fs::write(&src, &data).unwrap();
        let dst = dir.path().join("dst");
        let sha = copy_verify_delete(&src, &dst).unwrap();
        assert_eq!(sha, hex(&Sha256::digest(&data)));
        assert!(!src.exists());
        assert_eq!(fs::read(&dst).unwrap(), data);

        // Existing destination: refuse, keep the source, leave the destination alone.
        fs::write(&src, b"again").unwrap();
        assert!(matches!(
            copy_verify_delete(&src, &dst),
            Err(EngineError::Storage(StorageError::FileExists(_)))
        ));
        assert_eq!(fs::read(&src).unwrap(), b"again");
        assert_eq!(fs::read(&dst).unwrap(), data);

        // Missing source: error, and no partial copy left behind.
        let dst2 = dir.path().join("dst2");
        assert!(copy_verify_delete(&dir.path().join("missing"), &dst2).is_err());
        assert!(!dst2.exists());
    }

    #[cfg(windows)]
    #[test]
    fn mark_of_the_web_writes_zone_identifier() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("download.bin");
        fs::write(&f, b"content").unwrap();
        mark_of_the_web(&f).unwrap();
        let mut ads = f.as_os_str().to_owned();
        ads.push(":Zone.Identifier");
        let zone = fs::read_to_string(&ads).unwrap();
        assert!(zone.contains("ZoneId=3"), "{zone}");
        assert_eq!(fs::read(&f).unwrap(), b"content", "main stream untouched");
        assert!(mark_of_the_web(&dir.path().join("missing")).is_err());
    }
}
