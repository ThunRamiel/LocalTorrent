use std::{
    io::Write,
    path::{Path, PathBuf},
};

use anyhow::{Context, bail};
use bitvec::vec::BitVec;
use sha1w::{ISha1, Sha1};
use tracing::{debug, warn};

use crate::{
    api::TorrentIdOrHash,
    bitv::{BitV, DiskBackedBitV},
    spawn_utils::BlockingSpawner,
    type_aliases::BF,
};

#[async_trait::async_trait]
pub trait BitVFactory: Send + Sync {
    async fn load(&self, id: TorrentIdOrHash) -> anyhow::Result<Option<Box<dyn BitV>>>;
    async fn clear(&self, id: TorrentIdOrHash) -> anyhow::Result<()>;
    async fn store_initial_check(
        &self,
        id: TorrentIdOrHash,
        b: BF,
    ) -> anyhow::Result<Box<dyn BitV>>;
}

pub struct NonPersistentBitVFactory {}

#[async_trait::async_trait]
impl BitVFactory for NonPersistentBitVFactory {
    async fn load(&self, _: TorrentIdOrHash) -> anyhow::Result<Option<Box<dyn BitV>>> {
        Ok(None)
    }

    async fn clear(&self, _id: TorrentIdOrHash) -> anyhow::Result<()> {
        Ok(())
    }

    async fn store_initial_check(
        &self,
        _id: TorrentIdOrHash,
        b: BF,
    ) -> anyhow::Result<Box<dyn BitV>> {
        Ok(Box::new(b))
    }
}

/// LocalTorrent E6: fastresume bitfields in `<folder>/<info-hash-hex>.bitv`, without session
/// persistence. Plug it in with `SessionOptions::bitv_factory` (and `fastresume: true`).
///
/// The file holds the raw bitfield followed by its SHA-1. Every write goes to a fresh temp
/// file, is fsynced and then renamed over the old file, so a crash leaves either the old
/// or the new bitfield. A missing, unreadable, short or corrupt file loads as `None`, which
/// makes the torrent run a full check; the bitfield length is then validated against the
/// torrent's piece count on load (`validate_fastresume`).
pub struct FileBitVFactory {
    folder: PathBuf,
    spawner: BlockingSpawner,
}

impl FileBitVFactory {
    /// Creates `folder` if needed. Must be called inside a Tokio runtime.
    pub fn new(folder: PathBuf) -> anyhow::Result<Self> {
        std::fs::create_dir_all(&folder).with_context(|| format!("error creating {folder:?}"))?;
        Ok(Self {
            folder,
            spawner: BlockingSpawner::new(1),
        })
    }

    fn path(&self, id: TorrentIdOrHash) -> anyhow::Result<PathBuf> {
        match id {
            TorrentIdOrHash::Hash(h) => Ok(self.folder.join(format!("{}.bitv", h.as_string()))),
            TorrentIdOrHash::Id(id) => bail!("FileBitVFactory needs an info hash, got id {id}"),
        }
    }

    fn open(&self, path: PathBuf, bv: BF) -> Box<dyn BitV> {
        let p = path.clone();
        // On error the previous file is still a consistent (older) state; the flusher logs
        // and retries with the next snapshot.
        DiskBackedBitV::with_writer(bv, path, self.spawner.clone(), move |bytes| {
            write_bitv_atomic(&p, bytes).context("previous bitfield kept")
        })
        .into_dyn()
    }
}

fn bitv_checksum(bits: &[u8]) -> [u8; 20] {
    let mut h = Sha1::new();
    h.update(bits);
    h.finish()
}

/// The bitfield bytes if `buf` is a complete file written by `write_bitv_atomic`.
fn verified_bitv(buf: &[u8]) -> Option<&[u8]> {
    let (bits, sum) = buf.split_at_checked(buf.len().checked_sub(20)?)?;
    (bitv_checksum(bits) == sum).then_some(bits)
}

fn write_bitv_atomic(path: &Path, bits: &[u8]) -> anyhow::Result<()> {
    // Unique temp name: a dropped bitv's flusher may still be writing the same torrent.
    let tmp = path.with_extension(format!("bitv.{:016x}.tmp", rand::random::<u64>()));
    let res = (|| -> anyhow::Result<()> {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bits)?;
        f.write_all(&bitv_checksum(bits))?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, path)?;
        #[cfg(unix)]
        std::fs::File::open(path.parent().context("no parent")?)?.sync_all()?;
        Ok(())
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res.with_context(|| format!("error writing {path:?}"))
}

#[async_trait::async_trait]
impl BitVFactory for FileBitVFactory {
    async fn load(&self, id: TorrentIdOrHash) -> anyhow::Result<Option<Box<dyn BitV>>> {
        let path = self.path(id)?;
        let buf = match tokio::fs::read(&path).await {
            Ok(buf) => buf,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => {
                warn!(?path, "error reading bitfield, will do full check: {e:#}");
                return Ok(None);
            }
        };
        let Some(bits) = verified_bitv(&buf) else {
            warn!(
                ?path,
                len = buf.len(),
                "corrupt bitfield, will do full check"
            );
            return Ok(None);
        };
        // An all-zero bitfield carries no information (e.g. a kill before the first flush), but
        // trusting it would discard verified, fsynced data on disk. A full check recovers it.
        if bits.iter().all(|b| *b == 0) {
            debug!(?path, "empty bitfield, will do full check");
            return Ok(None);
        }
        let bv = BitVec::from_vec(bits.to_vec()).into_boxed_bitslice();
        Ok(Some(self.open(path, bv)))
    }

    async fn clear(&self, id: TorrentIdOrHash) -> anyhow::Result<()> {
        let path = self.path(id)?;
        match tokio::fs::remove_file(&path).await {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                Err(e).with_context(|| format!("error removing {path:?}"))
            }
            _ => Ok(()),
        }
    }

    async fn store_initial_check(
        &self,
        id: TorrentIdOrHash,
        b: BF,
    ) -> anyhow::Result<Box<dyn BitV>> {
        let path = self.path(id)?;
        self.spawner
            .block_in_place_with_semaphore(|| write_bitv_atomic(&path, b.as_raw_slice()))
            .await?;
        Ok(self.open(path, b))
    }
}

#[cfg(test)]
mod tests {
    use librqbit_core::hash_id::Id20;

    use super::*;

    fn id() -> TorrentIdOrHash {
        TorrentIdOrHash::Hash(Id20::new([7; 20]))
    }

    fn bf(bytes: &[u8]) -> BF {
        BitVec::from_vec(bytes.to_vec()).into_boxed_bitslice()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn test_file_bitv_round_trip_and_flush() {
        let dir = tempfile::TempDir::with_prefix("file_bitv").unwrap();
        let f = FileBitVFactory::new(dir.path().join("fastresume")).unwrap();
        assert!(f.load(id()).await.unwrap().is_none(), "missing file");

        let mut bv = f
            .store_initial_check(id(), bf(&[0b1000_0000, 0]))
            .await
            .unwrap();
        let path = f.path(id()).unwrap();
        assert_eq!(
            path.file_name().unwrap(),
            "0707070707070707070707070707070707070707.bitv"
        );
        // Raw reads only: every loaded bitv flushes again when dropped.
        let on_disk = || {
            std::fs::read(&path)
                .ok()
                .and_then(|b| verified_bitv(&b).map(<[u8]>::to_vec))
        };
        assert_eq!(on_disk().unwrap(), [0b1000_0000, 0]);

        bv.as_slice_mut().set(15, true);
        bv.flush(true).unwrap();
        drop(bv);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        // Until the flusher is done: new content, and no temp file left behind.
        while on_disk().as_deref() != Some(&[0b1000_0000, 1])
            || std::fs::read_dir(path.parent().unwrap()).unwrap().count() != 1
        {
            assert!(std::time::Instant::now() < deadline, "flush never landed");
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(
            f.load(id()).await.unwrap().unwrap().as_bytes(),
            [0b1000_0000, 1]
        );

        f.clear(id()).await.unwrap();
        f.clear(id()).await.unwrap();
        assert!(f.load(id()).await.unwrap().is_none());
        assert!(f.load(TorrentIdOrHash::Id(1)).await.is_err());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn test_file_bitv_rejects_short_and_corrupt() {
        let dir = tempfile::TempDir::with_prefix("file_bitv").unwrap();
        let f = FileBitVFactory::new(dir.path().to_owned()).unwrap();
        drop(f.store_initial_check(id(), bf(&[0xff; 4])).await.unwrap());
        let path = f.path(id()).unwrap();
        let good = std::fs::read(&path).unwrap();
        assert_eq!(good.len(), 4 + 20);

        let mut flipped = good.clone();
        flipped[0] ^= 1;
        // A torn or legacy write: bitfield bytes only, or cut anywhere.
        for bad in [&b""[..], &good[..4], &good[..good.len() - 1], &flipped[..]] {
            std::fs::write(&path, bad).unwrap();
            assert!(f.load(id()).await.unwrap().is_none(), "trusted {bad:?}");
        }
    }
}
