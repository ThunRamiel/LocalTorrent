//! Windows path policy (contracts.md §8.4) and the on-disk layout of a torrent.
//! Unsafe names are rejected, never escaped.

use std::{
    collections::HashSet,
    io,
    path::{Component, Path, PathBuf},
};

use crate::api::{EngineError, StorageError, TorrentId};

use super::input::ParsedTorrent;

/// NTFS limit for one path component, in UTF-16 units.
const MAX_COMPONENT: usize = 255;
/// Win32 limit for an extended-length path (std adds the `\\?\` prefix for long paths).
const MAX_PATH: usize = 32_767;

/// Checks one path component from a torrent.
pub fn check_component(c: &str) -> Result<(), String> {
    if c.is_empty() || c == "." || c == ".." {
        return Err(format!("{c:?} is not a file name"));
    }
    if c.encode_utf16().count() > MAX_COMPONENT {
        return Err(format!("{c:?} is longer than {MAX_COMPONENT} characters"));
    }
    if let Some(ch) = c
        .chars()
        .find(|ch| ch.is_control() || "<>:\"|?*/\\".contains(*ch))
    {
        return Err(format!("{c:?} contains the forbidden character {ch:?}"));
    }
    if c.ends_with('.') || c.ends_with(' ') {
        return Err(format!("{c:?} ends with a dot or a space"));
    }
    // Windows maps `CON`, `con.txt` and `CON .txt` to the device.
    let stem = c.split('.').next().unwrap_or(c).trim_end_matches(' ');
    if is_reserved_device(stem) {
        return Err(format!("{c:?} is a reserved device name"));
    }
    Ok(())
}

fn is_reserved_device(stem: &str) -> bool {
    let s = stem.to_uppercase();
    if ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&s.as_str()) {
        return true;
    }
    match s.strip_prefix("COM").or_else(|| s.strip_prefix("LPT")) {
        Some(n) => [
            "1", "2", "3", "4", "5", "6", "7", "8", "9", "\u{b9}", "\u{b2}", "\u{b3}",
        ]
        .contains(&n),
        None => false,
    }
}

/// Joins checked components onto `base` and proves the result stays under it.
pub fn safe_join<'a>(
    base: &Path,
    components: impl IntoIterator<Item = &'a str>,
) -> Result<PathBuf, String> {
    let mut p = base.to_path_buf();
    for c in components {
        check_component(c)?;
        p.push(c);
    }
    let rest = p
        .strip_prefix(base)
        .map_err(|_| "path escapes the save folder")?;
    if rest.as_os_str().is_empty() || !rest.components().all(|c| matches!(c, Component::Normal(_)))
    {
        return Err(format!("{} escapes the save folder", p.display()));
    }
    if p.to_string_lossy().encode_utf16().count() > MAX_PATH {
        return Err(format!("path is longer than {MAX_PATH} characters"));
    }
    Ok(p)
}

pub(super) struct LayoutFile {
    /// `/`-joined path inside the torrent.
    pub rel: String,
    pub path: PathBuf,
    pub len: u64,
    /// BEP 47 padding: never created on disk by librqbit.
    pub padding: bool,
}

/// Where every file of a torrent goes. Building it applies the path policy.
pub(super) struct Layout {
    pub save_path: PathBuf,
    /// librqbit `output_folder`: `save_path` for single-file torrents, `save_path\<name>` otherwise.
    pub output_folder: PathBuf,
    pub files: Vec<LayoutFile>,
}

impl Layout {
    pub fn new(save_path: &Path, t: &ParsedTorrent, id: &TorrentId) -> Result<Self, EngineError> {
        let invalid = |r: String| EngineError::from(StorageError::PathInvalid(r));
        let output_folder = if t.single_file {
            save_path.to_path_buf()
        } else {
            let name = t.name.clone().unwrap_or_else(|| id.to_string());
            safe_join(save_path, [name.as_str()]).map_err(invalid)?
        };
        let files = t
            .files
            .iter()
            .map(|f| {
                let path = safe_join(&output_folder, f.components.iter().map(String::as_str))
                    .map_err(invalid)?;
                Ok(LayoutFile {
                    rel: f.components.join("/"),
                    path,
                    len: f.len,
                    padding: f.padding,
                })
            })
            .collect::<Result<Vec<LayoutFile>, EngineError>>()?;
        // NTFS is case-insensitive: `a.txt` and `A.txt` are one file, and `x` cannot be both
        // a file and the folder of `x/y`.
        let mut seen = HashSet::new();
        let mut dirs = HashSet::new();
        for f in files.iter().filter(|f| !f.padding) {
            let rel = f.rel.to_lowercase();
            let mut prefix = rel.as_str();
            while let Some((parent, _)) = prefix.rsplit_once('/') {
                dirs.insert(parent.to_string());
                prefix = parent;
            }
            if !seen.insert(rel) {
                return Err(invalid(format!(
                    "{:?} appears twice (ignoring case)",
                    f.rel
                )));
            }
        }
        if let Some(clash) = seen.intersection(&dirs).next() {
            return Err(invalid(format!("{clash:?} is both a file and a folder")));
        }
        Ok(Self {
            save_path: save_path.to_path_buf(),
            output_folder,
            files,
        })
    }

    fn disk_files(&self) -> impl Iterator<Item = &Path> {
        self.files
            .iter()
            .filter(|f| !f.padding)
            .map(|f| f.path.as_path())
    }

    /// Directories strictly below `save_path` that hold torrent files, deepest first.
    fn dirs(&self) -> Vec<PathBuf> {
        let mut dirs: Vec<PathBuf> = self
            .disk_files()
            .flat_map(|f| f.ancestors().skip(1))
            .filter(|d| d.starts_with(&self.save_path) && *d != self.save_path)
            .map(Path::to_path_buf)
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        dirs.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
        dirs
    }

    /// First existing symlink or junction between `save_path` (exclusive) and `path` (inclusive).
    /// Such a link could redirect writes or deletes outside `save_path`.
    fn link_in(&self, path: &Path) -> Option<PathBuf> {
        path.ancestors()
            .take_while(|p| p.starts_with(&self.save_path) && *p != self.save_path)
            .find(|p| p.symlink_metadata().is_ok_and(|m| is_link(&m)))
            .map(Path::to_path_buf)
    }

    /// Rejects the layout if an existing link sits on any torrent path. Run before creating files.
    pub fn check_links(&self) -> Result<(), EngineError> {
        match self.disk_files().find_map(|f| self.link_in(f)) {
            Some(l) => Err(StorageError::PathInvalid(format!(
                "{} is a symbolic link or junction",
                l.display()
            ))
            .into()),
            None => Ok(()),
        }
    }

    pub fn first_existing_file(&self) -> Option<&Path> {
        self.disk_files().find(|p| p.symlink_metadata().is_ok())
    }

    /// Every file and directory of this layout that exists right now.
    pub fn existing(&self) -> HashSet<PathBuf> {
        self.disk_files()
            .map(Path::to_path_buf)
            .chain(self.dirs())
            .filter(|p| p.symlink_metadata().is_ok())
            .collect()
    }

    /// After a failed add: removes only what did not exist in `before`.
    pub fn remove_created(&self, before: &HashSet<PathBuf>) {
        for f in self.disk_files().filter(|f| !before.contains(*f)) {
            if let Err(e) = std::fs::remove_file(f)
                && e.kind() != io::ErrorKind::NotFound
            {
                tracing::warn!(path = %f.display(), "cleanup after failed add: {e}");
            }
        }
        for d in self.dirs().iter().filter(|d| !before.contains(*d)) {
            // Fails when not empty or already gone; both mean there is nothing of ours to remove.
            let _ = std::fs::remove_dir(d);
        }
    }

    /// `remove(delete_files)`: deletes only this torrent's files; returns the ones that failed.
    // shortcut: Core deletes files itself; moves to storage in E6 (and must skip quarantined files from E8).
    pub fn delete_files(&self) -> Vec<PathBuf> {
        let failed = self
            .disk_files()
            .filter(|f| {
                // Never delete through a link: the target may lie outside save_path.
                if self.link_in(f).is_some() {
                    return true;
                }
                match std::fs::remove_file(f) {
                    Ok(()) => false,
                    Err(e) => e.kind() != io::ErrorKind::NotFound,
                }
            })
            .map(Path::to_path_buf)
            .collect();
        for d in self.dirs().iter().filter(|d| self.link_in(d).is_none()) {
            // Non-empty directories hold files that are not ours; keep them.
            let _ = std::fs::remove_dir(d);
        }
        failed
    }
}

/// Symlink, or any reparse point (junction, mount point) on Windows.
pub(super) fn is_link(m: &std::fs::Metadata) -> bool {
    // On Windows std reports name-surrogate reparse points (symlinks, junctions) as symlinks, but
    // not cloud placeholders (OneDrive), which must not be treated as an escape.
    m.file_type().is_symlink()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A junction created after the add (inside save_path, pointing outside) must not let
    /// `delete_files` or `check_links` reach the target.
    #[cfg(windows)]
    #[test]
    fn links_block_add_and_delete() {
        let root = std::env::temp_dir().join(format!("lt-junction-{}", std::process::id()));
        let (save, outside) = (root.join("save"), root.join("outside"));
        std::fs::create_dir_all(&save).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("a.bin"), b"keep").unwrap();
        let st = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(save.join("t"))
            .arg(&outside)
            .output()
            .unwrap();
        assert!(st.status.success(), "mklink failed: {st:?}");
        let file = save.join("t").join("a.bin");
        let layout = Layout {
            save_path: save.clone(),
            output_folder: save.join("t"),
            files: vec![LayoutFile {
                rel: "a.bin".into(),
                path: file.clone(),
                len: 4,
                padding: false,
            }],
        };
        assert_eq!(
            layout.check_links().unwrap_err().code(),
            "storage.path_invalid"
        );
        assert_eq!(layout.delete_files(), vec![file]);
        assert_eq!(std::fs::read(outside.join("a.bin")).unwrap(), b"keep");
        assert!(save.join("t").exists(), "the junction itself is kept");
        std::fs::remove_dir(save.join("t")).unwrap(); // removes the junction, not the target
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn rejects_unsafe_components() {
        let long = "a".repeat(256);
        for bad in [
            "C:",
            "c:",
            "a:b",
            "CON",
            "con",
            "con.txt",
            "CON .txt",
            "Nul.tar.gz",
            "COM1",
            "lpt9.log",
            "COM\u{b9}",
            "CONIN$",
            "x.",
            "x ",
            ".",
            "..",
            "",
            "a<b",
            "a>b",
            "a\"b",
            "a|b",
            "a?b",
            "a*b",
            "a\u{0}b",
            "a\nb",
            "a\u{1f}b",
            "a/b",
            "a\\b",
            &long,
        ] {
            assert!(check_component(bad).is_err(), "{bad:?} must be rejected");
        }
    }

    #[test]
    fn accepts_normal_components() {
        let max = "a".repeat(255);
        for ok in [
            "file.txt",
            ".hidden",
            "CONFIG",
            "console.log",
            "COM0",
            "COM10",
            "LPT",
            "a b",
            "zażółć",
            "x.y.z",
            "..a",
            &max,
        ] {
            assert!(check_component(ok).is_ok(), "{ok:?} must be accepted");
        }
    }

    #[test]
    fn joined_path_stays_under_base() {
        let base = std::env::temp_dir().join("lt-base");
        let p = safe_join(&base, ["dir", "file.bin"]).unwrap();
        assert!(p.starts_with(&base));
        assert_eq!(p, base.join("dir").join("file.bin"));
        // On Windows `push("C:")` would replace the whole base.
        assert!(safe_join(&base, ["dir", "C:", "x"]).is_err());
        assert!(safe_join(&base, ["..", "x"]).is_err());
        assert!(safe_join(&base, std::iter::empty()).is_err());
    }

    #[test]
    fn overlong_full_path_is_rejected() {
        let base = std::env::temp_dir();
        let part = "a".repeat(200);
        let many = vec![part.as_str(); 170]; // > 32 767 UTF-16 units in total
        assert!(safe_join(&base, many).is_err());
        assert!(safe_join(&base, vec![part.as_str(); 10]).is_ok());
    }
}
