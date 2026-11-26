use std::{
    fs::OpenOptions,
    io::IoSlice,
    ops::Range,
    path::{Path, PathBuf},
};

use anyhow::Context;
use librqbit_core::lengths::ValidPieceIndex;
use tracing::warn;

use crate::{
    storage::{StorageFactoryExt, filesystem::opened_file::OurFileExt},
    torrent_state::{ManagedTorrentShared, TorrentMetadata},
};

use crate::storage::{StorageFactory, TorrentStorage};

use super::opened_file::OpenedFile;

#[derive(Default, Clone, Copy)]
pub struct FilesystemStorageFactory {}

impl StorageFactory for FilesystemStorageFactory {
    type Storage = FilesystemStorage;

    fn create(
        &self,
        shared: &ManagedTorrentShared,
        _metadata: &TorrentMetadata,
    ) -> anyhow::Result<FilesystemStorage> {
        Ok(FilesystemStorage {
            output_folder: shared.options.output_folder.clone(),
            opened_files: Default::default(),
            piece_ranges: Default::default(),
        })
    }

    fn clone_box(&self) -> crate::storage::BoxStorageFactory {
        self.boxed()
    }
}

pub struct FilesystemStorage {
    pub(crate) output_folder: PathBuf,
    pub(crate) opened_files: Vec<OpenedFile>,
    /// Per file (same index as `opened_files`): the pieces it overlaps, empty for padding.
    piece_ranges: Vec<Range<u32>>,
}

impl FilesystemStorage {
    #[allow(dead_code)]
    pub(crate) fn take_fs(&self) -> anyhow::Result<Self> {
        Ok(Self {
            opened_files: self
                .opened_files
                .iter()
                .map(|f| f.take_clone())
                .collect::<anyhow::Result<Vec<_>>>()?,
            output_folder: self.output_folder.clone(),
            piece_ranges: self.piece_ranges.clone(),
        })
    }
}

impl TorrentStorage for FilesystemStorage {
    fn pread_exact(&self, file_id: usize, offset: u64, buf: &mut [u8]) -> anyhow::Result<()> {
        self.opened_files
            .get(file_id)
            .context("no such file")?
            .lock_read()?
            .pread_exact(offset, buf)
    }

    fn pwrite_all(&self, file_id: usize, offset: u64, buf: &[u8]) -> anyhow::Result<()> {
        let of = self.opened_files.get(file_id).context("no such file")?;
        #[cfg(windows)]
        return of.try_mark_sparse()?.pwrite_all(offset, buf);
        #[cfg(not(windows))]
        return of.lock_read()?.pwrite_all(offset, buf);
    }

    fn pwrite_all_vectored(
        &self,
        file_id: usize,
        offset: u64,
        bufs: [IoSlice<'_>; 2],
    ) -> anyhow::Result<usize> {
        let of = self.opened_files.get(file_id).context("no such file")?;
        #[cfg(windows)]
        return of.try_mark_sparse()?.pwrite_all_vectored(offset, bufs);
        #[cfg(not(windows))]
        return of.lock_read()?.pwrite_all_vectored(offset, bufs);
    }

    fn remove_file(&self, _file_id: usize, filename: &Path) -> anyhow::Result<()> {
        Ok(std::fs::remove_file(self.output_folder.join(filename))?)
    }

    fn ensure_file_length(&self, file_id: usize, len: u64) -> anyhow::Result<()> {
        let f = &self.opened_files.get(file_id).context("no such file")?;
        #[cfg(windows)]
        f.try_mark_sparse()?;
        Ok(f.lock_read()?.set_len(len)?)
    }

    fn take(&self) -> anyhow::Result<Box<dyn TorrentStorage>> {
        Ok(Box::new(Self {
            opened_files: self
                .opened_files
                .iter()
                .map(|f| f.take_clone())
                .collect::<anyhow::Result<Vec<_>>>()?,
            output_folder: self.output_folder.clone(),
            piece_ranges: self.piece_ranges.clone(),
        }))
    }

    fn remove_directory_if_empty(&self, path: &Path) -> anyhow::Result<()> {
        let path = self.output_folder.join(path);
        if !path.is_dir() {
            anyhow::bail!("cannot remove dir: {path:?} is not a directory")
        }
        if std::fs::read_dir(&path)?.count() == 0 {
            std::fs::remove_dir(&path).with_context(|| format!("error removing {path:?}"))
        } else {
            warn!("did not remove {path:?} as it was not empty");
            Ok(())
        }
    }

    fn init(
        &mut self,
        shared: &ManagedTorrentShared,
        metadata: &TorrentMetadata,
    ) -> anyhow::Result<()> {
        let mut files = Vec::<OpenedFile>::new();
        for file_details in metadata.file_infos.iter() {
            let mut full_path = self.output_folder.clone();
            let relative_path = &file_details.relative_filename;
            full_path.push(relative_path);

            if file_details.attrs.padding {
                files.push(OpenedFile::new_dummy());
                continue;
            };
            std::fs::create_dir_all(full_path.parent().context("bug: no parent")?)?;
            let f = if shared.options.allow_overwrite {
                OpenOptions::new()
                    .create(true)
                    .truncate(false)
                    .read(true)
                    .write(true)
                    .open(&full_path)
                    .with_context(|| format!("error opening {full_path:?} in read/write mode"))?
            } else {
                // create_new does not seem to work with read(true), so calling this twice.
                OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .open(&full_path)
                    .with_context(|| {
                        format!(
                            "error creating a new file (because allow_overwrite = false) {:?}",
                            full_path
                        )
                    })?;
                OpenOptions::new().read(true).write(true).open(&full_path)?
            };
            files.push(OpenedFile::new(full_path.clone(), f));
        }

        self.opened_files = files;
        self.piece_ranges = metadata
            .file_infos
            .iter()
            .map(|fi| {
                if fi.attrs.padding {
                    0..0
                } else {
                    fi.piece_range.clone()
                }
            })
            .collect();
        Ok(())
    }

    // LocalTorrent E6: the piece's bytes reach stable storage before Core marks it as had,
    // so a flushed have-bit never claims data a power loss could take back.
    fn on_piece_completed(&self, piece_index: ValidPieceIndex) -> anyhow::Result<()> {
        for (file_id, range) in self.piece_ranges.iter().enumerate() {
            if range.contains(&piece_index.get()) {
                self.opened_files[file_id]
                    .lock_read()?
                    .sync_data()
                    .with_context(|| {
                        format!("error syncing file {file_id} (piece {piece_index})")
                    })?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::fs::OpenOptions;

    use librqbit_core::lengths::Lengths;

    use super::*;

    // Observes the sync itself: FlushFileBuffers fails on a handle without write access,
    // so on_piece_completed() fails exactly for the pieces that overlap the read-only file.
    // (Unix allows fsync on a read-only fd, so this only works on Windows.)
    #[cfg(windows)]
    #[test]
    fn test_on_piece_completed_syncs_overlapping_files() {
        let dir = tempfile::TempDir::with_prefix("fs_sync").unwrap();
        let open = |name: &str, write: bool| {
            let path = dir.path().join(name);
            std::fs::write(&path, b"x").unwrap();
            let f = OpenOptions::new()
                .read(true)
                .write(write)
                .open(&path)
                .unwrap();
            OpenedFile::new(path, f)
        };
        let storage = FilesystemStorage {
            output_folder: dir.path().to_owned(),
            opened_files: vec![open("a", true), open("b", false), OpenedFile::new_dummy()],
            // b overlaps pieces 1-2; the padding file (dummy) overlaps none.
            piece_ranges: vec![0..2, 1..3, 0..0],
        };
        let lengths = Lengths::new(4 * 16384, 16384).unwrap();
        let piece = |i| lengths.validate_piece_index(i).unwrap();

        storage.on_piece_completed(piece(0)).unwrap();
        for i in [1, 2] {
            let e = storage.on_piece_completed(piece(i)).unwrap_err();
            assert!(format!("{e:#}").contains("error syncing file 1"), "{e:#}");
        }
        storage.on_piece_completed(piece(3)).unwrap();
    }
}
