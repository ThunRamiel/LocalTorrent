use std::{
    collections::HashMap,
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context, bail};
use bitvec::vec::BitVec;
use librqbit_core::hash_id::Id20;
use parking_lot::Mutex;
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
///
/// Each info hash has a generation, bumped by `clear` and `store_initial_check`. A bitv
/// writes only while its generation is current, checked under the same lock as the write,
/// so a dropped torrent's final flush can neither resurrect a cleared file nor overwrite a
/// newer torrent's fresh check.
pub struct FileBitVFactory {
    folder: PathBuf,
    spawner: BlockingSpawner,
    generations: Arc<Mutex<HashMap<Id20, u64>>>,
}

impl FileBitVFactory {
    /// Creates `folder` if needed. Must be called inside a Tokio runtime.
    pub fn new(folder: PathBuf) -> anyhow::Result<Self> {
        std::fs::create_dir_all(&folder).with_context(|| format!("error creating {folder:?}"))?;
        Ok(Self {
            folder,
            spawner: BlockingSpawner::new(1),
            generations: Default::default(),
        })
    }

    fn hash(id: TorrentIdOrHash) -> anyhow::Result<Id20> {
        match id {
            TorrentIdOrHash::Hash(h) => Ok(h),
            TorrentIdOrHash::Id(id) => bail!("FileBitVFactory needs an info hash, got id {id}"),
        }
    }

    fn path(&self, h: Id20) -> PathBuf {
        self.folder.join(format!("{}.bitv", h.as_string()))
    }

    fn generation(&self, h: Id20) -> u64 {
        self.generations.lock().get(&h).copied().unwrap_or(0)
    }

    fn open(&self, h: Id20, generation: u64, bv: BF) -> Box<dyn BitV> {
        let path = self.path(h);
        let p = path.clone();
        let generations = self.generations.clone();
        // On error the previous file is still a consistent (older) state; the flusher logs
        // and retries with the next snapshot.
        DiskBackedBitV::with_writer(bv, path, self.spawner.clone(), move |bytes| {
            let g = generations.lock();
            if g.get(&h).copied().unwrap_or(0) != generation {
                debug!(?p, "bitfield cleared or replaced, dropping stale flush");
                return Ok(());
            }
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
        let h = Self::hash(id)?;
        let path = self.path(h);
        // Captured before the read: a clear after it makes this bitv stale.
        let generation = self.generation(h);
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
        Ok(Some(self.open(h, generation, bv)))
    }

    async fn clear(&self, id: TorrentIdOrHash) -> anyhow::Result<()> {
        let h = Self::hash(id)?;
        let path = self.path(h);
        // No semaphore needed: the lock alone orders this against flushes, which hold it.
        self.spawner.block_in_place(|| {
            let mut g = self.generations.lock();
            *g.entry(h).or_default() += 1;
            match std::fs::remove_file(&path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    Err(e).with_context(|| format!("error removing {path:?}"))
                }
                _ => Ok(()),
            }
        })
    }

    async fn store_initial_check(
        &self,
        id: TorrentIdOrHash,
        b: BF,
    ) -> anyhow::Result<Box<dyn BitV>> {
        let h = Self::hash(id)?;
        let path = self.path(h);
        let generation = self
            .spawner
            .block_in_place_with_semaphore(|| {
                let mut g = self.generations.lock();
                let generation = g.entry(h).or_default();
                *generation += 1;
                write_bitv_atomic(&path, b.as_raw_slice()).map(|()| *generation)
            })
            .await?;
        Ok(self.open(h, generation, b))
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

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
        let path = f.path(Id20::new([7; 20]));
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
        let path = f.path(Id20::new([7; 20]));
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

    // Session::delete drops the torrent (its bitv queues a final flush), then clears. The flush
    // must not bring the file back, nor overwrite the fresh check of a re-added torrent.
    #[tokio::test(flavor = "multi_thread")]
    async fn test_file_bitv_stale_flush_is_dropped() {
        let dir = tempfile::TempDir::with_prefix("file_bitv").unwrap();
        let f = FileBitVFactory::new(dir.path().to_owned()).unwrap();
        let path = f.path(Id20::new([7; 20]));
        let on_disk = || {
            std::fs::read(&path)
                .ok()
                .and_then(|b| verified_bitv(&b).map(<[u8]>::to_vec))
        };
        let sem = f.spawner.semaphore();
        // Holding the flusher's only permit keeps a flush pending; tokio's semaphore is FIFO,
        // so re-acquiring after the release returns only once that flush ran.
        let settle = |permit: tokio::sync::OwnedSemaphorePermit| {
            let sem = sem.clone();
            async move {
                drop(permit);
                drop(sem.acquire().await.unwrap());
            }
        };

        let mut old = f.store_initial_check(id(), bf(&[0x80, 0])).await.unwrap();
        let mut also_old = f.load(id()).await.unwrap().unwrap();
        old.as_slice_mut().set(15, true);
        let permit = sem.clone().acquire_owned().await.unwrap();
        drop(old);
        tokio::time::sleep(Duration::from_millis(100)).await; // the flush waits on the permit
        f.clear(id()).await.unwrap();
        settle(permit).await;
        assert_eq!(on_disk(), None, "cleared bitfield resurrected");

        drop(f.store_initial_check(id(), bf(&[0x40, 0])).await.unwrap());
        also_old.as_slice_mut().set(15, true);
        let permit = sem.clone().acquire_owned().await.unwrap();
        drop(also_old);
        tokio::time::sleep(Duration::from_millis(100)).await;
        settle(permit).await;
        assert_eq!(on_disk().unwrap(), [0x40, 0], "fresh check overwritten");
    }
}
