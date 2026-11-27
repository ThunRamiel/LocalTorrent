//! Coordinates piece download state by wrapping ChunkTracker with inflight piece tracking.
//!
//! This module provides the [`PieceTracker`] type which encapsulates the relationship between
//! queued pieces (in ChunkTracker) and in-flight pieces (being downloaded by a peer).
//!
//! The key invariant maintained is: a piece is in exactly one state at any time:
//! - HAVE (completed)
//! - QUEUED (available to download)
//! - IN_FLIGHT (currently being downloaded)
//! - NOT_NEEDED (not selected for download)

use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

use buffers::ByteBuf;
use librqbit_core::lengths::ValidPieceIndex;
use peer_binary_protocol::Piece;

use tracing::warn;

use crate::{
    chunk_tracker::{ChunkMarkingResult, ChunkTracker},
    file_info::FileInfo,
    scheduler::{
        DefaultScheduler, InflightView, PieceScheduler, SchedulerContext, SchedulerDecision,
    },
    type_aliases::{FileInfos, FilePriorities, PeerHandle},
};

/// Tracks a piece currently being downloaded.
#[derive(Debug, Clone)]
pub struct InflightPiece {
    pub peer: PeerHandle,
    pub started: Instant,
}

/// Result of attempting to acquire a piece.
#[derive(Debug)]
pub enum AcquireResult {
    /// A new piece was reserved from the queue.
    Reserved(ValidPieceIndex),
    /// A piece was stolen from a slower peer.
    Stolen {
        piece: ValidPieceIndex,
        from_peer: PeerHandle,
    },
    /// No pieces are available for this peer.
    NoneAvailable,
}

/// Parameters for acquiring a piece.
pub struct AcquireRequest<'a, I, P, S>
where
    I: Iterator<Item = ValidPieceIndex>,
    P: Fn(ValidPieceIndex) -> bool,
    S: Fn(ValidPieceIndex) -> bool,
{
    /// The peer requesting a piece.
    pub peer: PeerHandle,
    /// The peer's average piece download time (for steal calculations).
    pub peer_avg_time: Option<Duration>,
    /// Priority pieces to check first (e.g., for streaming).
    pub priority_pieces: I,
    /// File download priority ordering.
    pub file_priorities: &'a FilePriorities,
    /// File metadata for iterating pieces.
    pub file_infos: &'a FileInfos,
    /// Returns true if the peer has the given piece.
    pub peer_has_piece: P,
    /// Returns true if the piece can be stolen (e.g., not locked for writing).
    pub can_steal: S,
}

/// Coordinates piece download state.
///
/// Wraps a [`ChunkTracker`] with tracking of which pieces are currently being downloaded
/// (in-flight) and by which peer. This ensures that:
///
/// - A piece is only assigned to one peer at a time (unless stolen)
/// - Pieces are properly requeued when a peer dies
/// - State transitions maintain invariants
pub struct PieceTracker {
    chunks: ChunkTracker,
    inflight: HashMap<ValidPieceIndex, InflightPiece>,
    /// Number of scheduler decisions rejected by validation (fell back to Default).
    scheduler_rejected: u64,
}

impl PieceTracker {
    // === CONSTRUCTION ===

    /// Create a new PieceTracker wrapping the given ChunkTracker.
    pub fn new(chunks: ChunkTracker) -> Self {
        Self {
            chunks,
            inflight: HashMap::new(),
            scheduler_rejected: 0,
        }
    }

    /// Number of scheduler decisions rejected by validation so far.
    #[allow(dead_code)]
    pub fn scheduler_rejected(&self) -> u64 {
        self.scheduler_rejected
    }

    /// Read-only access to the underlying ChunkTracker.
    pub fn chunks(&self) -> &ChunkTracker {
        &self.chunks
    }

    /// Consume the PieceTracker, requeuing any in-flight pieces.
    ///
    /// This is used when pausing a torrent - any pieces that were being downloaded
    /// need to be put back in the queue so they can be re-downloaded on resume.
    pub fn into_chunks(mut self) -> ChunkTracker {
        // Requeue all in-flight pieces so they'll be re-downloaded on resume
        for piece in self.inflight.into_keys() {
            self.chunks.mark_piece_broken_if_not_have(piece);
        }
        self.chunks
    }

    // === PIECE ACQUISITION ===

    /// Attempt to acquire a piece for the requesting peer.
    ///
    /// The acquisition strategy is:
    /// 1. Try to steal a piece from a peer that's 10x slower
    /// 2. Try to reserve a piece from the queue (priority pieces first)
    /// 3. Try to steal a piece from a peer that's 3x slower
    ///
    /// If `Stolen` is returned, the caller MUST call `peers.on_steal()` to notify
    /// the old peer and update counters.
    #[allow(dead_code)]
    pub fn acquire_piece<I, P, S>(&mut self, req: AcquireRequest<I, P, S>) -> AcquireResult
    where
        I: Iterator<Item = ValidPieceIndex>,
        P: Fn(ValidPieceIndex) -> bool,
        S: Fn(ValidPieceIndex) -> bool,
    {
        self.acquire_piece_with(req, &DefaultScheduler)
    }

    /// Like [`Self::acquire_piece`], but lets `scheduler` propose the piece.
    ///
    /// Order: streaming priority pieces (scheduler not consulted) → scheduler
    /// decision, validated here → upstream algorithm on `Default` or invalid decision.
    pub fn acquire_piece_with<I, P, S>(
        &mut self,
        mut req: AcquireRequest<I, P, S>,
        scheduler: &dyn PieceScheduler,
    ) -> AcquireResult
    where
        I: Iterator<Item = ValidPieceIndex>,
        P: Fn(ValidPieceIndex) -> bool,
        S: Fn(ValidPieceIndex) -> bool,
    {
        // Streaming precedence. Same pick as upstream: the first eligible priority piece.
        let priority = req.priority_pieces.by_ref().find(|&piece| {
            !self.chunks.is_piece_have(piece)
                && !self.inflight.contains_key(&piece)
                && (req.peer_has_piece)(piece)
        });
        if priority.is_some() {
            return self.default_acquire(&req, priority, &[]);
        }

        // Note: iter_queued_pieces only returns pieces in queue_pieces (not in-flight)
        let queued: Vec<_> = self
            .chunks
            .iter_queued_pieces(req.file_priorities, req.file_infos)
            .collect();

        let decision = scheduler.select(&SchedulerContext {
            peer: req.peer,
            peer_avg_piece_time: req.peer_avg_time,
            peer_has_piece: &req.peer_has_piece,
            queued: &queued,
            inflight: InflightView(&self.inflight),
        });

        match decision {
            SchedulerDecision::Default => {}
            SchedulerDecision::Nothing => return AcquireResult::NoneAvailable,
            SchedulerDecision::Reserve(piece) => {
                // Queued pieces are, by the tracker invariant, neither HAVE nor IN_FLIGHT.
                if queued.contains(&piece) && (req.peer_has_piece)(piece) {
                    return self.reserve_piece(piece, req.peer);
                }
                self.reject_decision(req.peer, decision);
            }
            SchedulerDecision::Steal(piece) => {
                let owner = self.inflight.get(&piece).map(|i| i.peer);
                match owner {
                    Some(from_peer)
                        if from_peer != req.peer
                            && (req.peer_has_piece)(piece)
                            && (req.can_steal)(piece) =>
                    {
                        return self.steal_piece(piece, req.peer, from_peer);
                    }
                    _ => self.reject_decision(req.peer, decision),
                }
            }
        }

        self.default_acquire(&req, None, &queued)
    }

    fn reject_decision(&mut self, peer: PeerHandle, decision: SchedulerDecision) {
        self.scheduler_rejected += 1;
        warn!(
            ?peer,
            ?decision,
            "scheduler decision rejected, using default"
        );
    }

    /// The upstream v9.1.0 algorithm, unchanged except that inputs are pre-computed:
    /// `priority` is the first eligible streaming piece, `queued` is the queue snapshot.
    fn default_acquire<I, P, S>(
        &mut self,
        req: &AcquireRequest<I, P, S>,
        priority: Option<ValidPieceIndex>,
        queued: &[ValidPieceIndex],
    ) -> AcquireResult
    where
        I: Iterator<Item = ValidPieceIndex>,
        P: Fn(ValidPieceIndex) -> bool,
        S: Fn(ValidPieceIndex) -> bool,
    {
        // 1. Try steal with 10x threshold (very slow peer)
        if let Some(result) = self.try_steal(req, 10.0) {
            return result;
        }

        // 2. Try reserve from priority_pieces then queued pieces.
        // Stealing only changes owners of in-flight pieces, so `priority` stays eligible.
        if let Some(piece) = priority {
            return self.reserve_piece(piece, req.peer);
        }

        for &piece in queued {
            if (req.peer_has_piece)(piece) {
                return self.reserve_piece(piece, req.peer);
            }
        }

        // 3. Try steal with 3x threshold (moderately slow peer)
        if let Some(result) = self.try_steal(req, 3.0) {
            return result;
        }

        AcquireResult::NoneAvailable
    }

    /// Reserve a piece: remove from queue, add to inflight.
    fn reserve_piece(&mut self, piece: ValidPieceIndex, peer: PeerHandle) -> AcquireResult {
        self.chunks.reserve_needed_piece(piece);
        self.inflight.insert(
            piece,
            InflightPiece {
                peer,
                started: Instant::now(),
            },
        );
        AcquireResult::Reserved(piece)
    }

    /// Try to steal a piece from a slower peer.
    fn try_steal<I, P, S>(
        &mut self,
        req: &AcquireRequest<I, P, S>,
        threshold: f64,
    ) -> Option<AcquireResult>
    where
        I: Iterator<Item = ValidPieceIndex>,
        P: Fn(ValidPieceIndex) -> bool,
        S: Fn(ValidPieceIndex) -> bool,
    {
        let my_avg = req.peer_avg_time?;
        let min_elapsed = Duration::from_secs_f64(my_avg.as_secs_f64() * threshold);

        // Find the slowest piece from another peer that exceeds threshold
        // and that the stealing peer actually has (can download)
        let (piece, old_peer, _) = self
            .inflight
            .iter()
            .filter(|(_, info)| info.peer != req.peer)
            .filter(|(p, _)| (req.peer_has_piece)(**p))
            .map(|(p, info)| (*p, info.peer, info.started.elapsed()))
            .filter(|(_, _, elapsed)| *elapsed >= min_elapsed)
            .max_by_key(|(_, _, elapsed)| *elapsed)?;

        // Check can_steal (e.g., per_piece_lock)
        if !(req.can_steal)(piece) {
            return None;
        }

        Some(self.steal_piece(piece, req.peer, old_peer))
    }

    /// Change the owner of an in-flight piece. Caller has validated the steal.
    fn steal_piece(
        &mut self,
        piece: ValidPieceIndex,
        peer: PeerHandle,
        from_peer: PeerHandle,
    ) -> AcquireResult {
        // Update ownership (piece stays in inflight, just changes owner)
        if let Some(info) = self.inflight.get_mut(&piece) {
            info.peer = peer;
            info.started = Instant::now();
        }
        AcquireResult::Stolen { piece, from_peer }
    }

    // === PIECE COMPLETION ===

    /// Remove piece from inflight tracking (e.g., after all chunks received).
    ///
    /// Returns download duration if piece was in-flight.
    /// Note: Does NOT mark the piece as downloaded - caller should do hash check
    /// and then call `mark_piece_hash_ok` or `mark_piece_hash_failed`.
    pub fn take_inflight(&mut self, piece: ValidPieceIndex) -> Option<Duration> {
        let inflight = self.inflight.remove(&piece)?;
        Some(inflight.started.elapsed())
    }

    /// Mark piece as downloaded after successful hash verification.
    pub fn mark_piece_hash_ok(&mut self, piece: ValidPieceIndex) {
        self.chunks.mark_piece_downloaded(piece);
    }

    /// Mark piece as failed after hash verification failure - requeues the piece.
    pub fn mark_piece_hash_failed(&mut self, piece: ValidPieceIndex) {
        self.chunks.mark_piece_broken_if_not_have(piece);
    }

    /// Release all pieces owned by a peer (on peer death).
    ///
    /// Moves all pieces owned by the peer from IN_FLIGHT back to QUEUED.
    /// Returns the number of pieces released.
    pub fn release_pieces_owned_by(&mut self, peer: PeerHandle) -> usize {
        // Collect pieces to release (can't modify while iterating)
        let pieces_to_release: Vec<_> = self
            .inflight
            .iter()
            .filter(|(_, info)| info.peer == peer)
            .map(|(p, _)| *p)
            .collect();

        let count = pieces_to_release.len();
        for piece in pieces_to_release {
            self.inflight.remove(&piece);
            self.chunks.mark_piece_broken_if_not_have(piece);
        }
        count
    }

    /// LocalTorrent E9: give one piece back to the queue if `peer` owns it (BEP 6 reject).
    pub fn release_piece_if_owned_by(&mut self, piece: ValidPieceIndex, peer: PeerHandle) -> bool {
        if self.inflight.get(&piece).is_some_and(|i| i.peer == peer) {
            self.inflight.remove(&piece);
            self.chunks.mark_piece_broken_if_not_have(piece);
            true
        } else {
            false
        }
    }

    // === QUERIES ===

    /// Get the inflight info for a piece, if it's currently being downloaded.
    pub fn get_inflight(&self, piece: ValidPieceIndex) -> Option<&InflightPiece> {
        self.inflight.get(&piece)
    }

    /// Check if a piece is currently in-flight.
    #[allow(dead_code)]
    pub fn is_inflight(&self, piece: ValidPieceIndex) -> bool {
        self.inflight.contains_key(&piece)
    }

    /// Get the number of pieces currently in-flight.
    #[allow(dead_code)]
    pub fn inflight_count(&self) -> usize {
        self.inflight.len()
    }

    // === PASS-THROUGH METHODS ===

    /// Mark a chunk as downloaded. Returns the result indicating if the piece is complete.
    pub fn mark_chunk_downloaded(
        &mut self,
        piece: &Piece<ByteBuf<'_>>,
    ) -> Option<ChunkMarkingResult> {
        self.chunks.mark_chunk_downloaded(piece)
    }

    /// Update which files are selected for download.
    pub fn update_only_files(
        &mut self,
        file_infos: &FileInfos,
        new_only_files: &HashSet<usize>,
    ) -> anyhow::Result<crate::chunk_tracker::HaveNeededSelected> {
        self.chunks.update_only_files(file_infos, new_only_files)
    }

    /// Update per-file have bytes when a piece completes. Returns remaining bytes for the file.
    pub fn update_file_have_on_piece_completed(
        &mut self,
        piece_id: ValidPieceIndex,
        file_id: usize,
        file_info: &FileInfo,
    ) -> u64 {
        self.chunks
            .update_file_have_on_piece_completed(piece_id, file_id, file_info)
    }

    /// Flush the have pieces bitfield to disk.
    pub fn flush_have_pieces(&mut self, flush_async: bool) -> anyhow::Result<()> {
        self.chunks.get_have_pieces_mut().flush(flush_async)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{bitv::BitV as BitVTrait, type_aliases::BF};
    use librqbit_core::lengths::Lengths;
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};

    fn peer(id: u8) -> PeerHandle {
        SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, id)), 6881)
    }

    /// Create a simple ChunkTracker for testing.
    /// Creates a torrent with the specified number of pieces, all selected.
    fn make_test_chunk_tracker(num_pieces: u32) -> ChunkTracker {
        // Create a simple single-file torrent
        let piece_length = 16384u32; // 16KB pieces
        let total_length = piece_length as u64 * num_pieces as u64;

        let lengths = Lengths::new(total_length, piece_length).unwrap();

        let bf_len = lengths.piece_bitfield_bytes();

        // No pieces downloaded yet (empty have)
        let have = BF::from_boxed_slice(vec![0u8; bf_len].into_boxed_slice());

        // All pieces selected
        let mut selected = BF::from_boxed_slice(vec![0u8; bf_len].into_boxed_slice());
        for i in 0..num_pieces as usize {
            selected.set(i, true);
        }

        // Single file spanning all pieces
        let file_infos = vec![crate::file_info::FileInfo {
            relative_filename: "test.dat".into(),
            offset_in_torrent: 0,
            len: total_length,
            piece_range: 0..num_pieces,
            attrs: Default::default(),
        }];

        ChunkTracker::new(have.into_dyn(), selected, lengths, &file_infos).unwrap()
    }

    fn make_test_file_infos(num_pieces: u32) -> FileInfos {
        let piece_length = 16384u64;
        vec![crate::file_info::FileInfo {
            relative_filename: "test.dat".into(),
            offset_in_torrent: 0,
            len: piece_length * num_pieces as u64,
            piece_range: 0..num_pieces,
            attrs: Default::default(),
        }]
    }

    fn make_default_file_priorities(file_infos: &FileInfos) -> FilePriorities {
        (0..file_infos.len()).collect()
    }

    #[test]
    fn test_new_piece_tracker() {
        let chunks = make_test_chunk_tracker(10);
        let tracker = PieceTracker::new(chunks);
        assert_eq!(tracker.inflight_count(), 0);
    }

    #[test]
    fn test_reserve_piece_from_queue() {
        let chunks = make_test_chunk_tracker(5);
        let mut tracker = PieceTracker::new(chunks);

        let file_infos = make_test_file_infos(5);
        let file_priorities = make_default_file_priorities(&file_infos);

        let result = tracker.acquire_piece(AcquireRequest {
            peer: peer(1),
            peer_avg_time: None,
            priority_pieces: std::iter::empty(),
            file_priorities: &file_priorities,
            file_infos: &file_infos,
            peer_has_piece: |_| true, // Peer has all pieces
            can_steal: |_| true,
        });

        // Should reserve piece 0 (first in queue)
        match result {
            AcquireResult::Reserved(piece) => {
                assert_eq!(piece.get(), 0);
                assert!(tracker.is_inflight(piece));
                assert_eq!(tracker.inflight_count(), 1);
            }
            _ => panic!("Expected Reserved, got {:?}", result),
        }
    }

    #[test]
    fn test_reserve_filters_by_peer_has_piece() {
        let chunks = make_test_chunk_tracker(5);
        let mut tracker = PieceTracker::new(chunks);

        let file_infos = make_test_file_infos(5);
        let file_priorities = make_default_file_priorities(&file_infos);

        // Peer only has piece 2 and later
        // Note: iter_queued_pieces iterates in order: first, last, middle
        // So for 0..5: 0, 4, 1, 2, 3
        // With filter >= 2, we get 4 first (skips 0, takes 4)
        let result = tracker.acquire_piece(AcquireRequest {
            peer: peer(1),
            peer_avg_time: None,
            priority_pieces: std::iter::empty(),
            file_priorities: &file_priorities,
            file_infos: &file_infos,
            peer_has_piece: |p| p.get() >= 2,
            can_steal: |_| true,
        });

        match result {
            AcquireResult::Reserved(piece) => {
                // Got piece 4 (first one peer has in iteration order)
                assert!(piece.get() >= 2, "Should have gotten a piece >= 2");
            }
            _ => panic!("Expected Reserved, got {:?}", result),
        }
    }

    #[test]
    fn test_complete_piece() {
        let chunks = make_test_chunk_tracker(5);
        let mut tracker = PieceTracker::new(chunks);

        let file_infos = make_test_file_infos(5);
        let file_priorities = make_default_file_priorities(&file_infos);

        // Reserve a piece first
        let result = tracker.acquire_piece(AcquireRequest {
            peer: peer(1),
            peer_avg_time: None,
            priority_pieces: std::iter::empty(),
            file_priorities: &file_priorities,
            file_infos: &file_infos,
            peer_has_piece: |_| true,
            can_steal: |_| true,
        });

        let piece = match result {
            AcquireResult::Reserved(p) => p,
            _ => panic!("Expected Reserved"),
        };

        // Complete the piece (take_inflight + hash check + mark_piece_hash_ok)
        let duration = tracker.take_inflight(piece);
        assert!(duration.is_some());
        assert!(!tracker.is_inflight(piece));
        // Simulate successful hash check
        tracker.mark_piece_hash_ok(piece);
        assert!(tracker.chunks().is_piece_have(piece));
    }

    #[test]
    fn test_fail_piece_requeues() {
        let chunks = make_test_chunk_tracker(5);
        let mut tracker = PieceTracker::new(chunks);

        let file_infos = make_test_file_infos(5);
        let file_priorities = make_default_file_priorities(&file_infos);

        // Reserve piece 0
        let result = tracker.acquire_piece(AcquireRequest {
            peer: peer(1),
            peer_avg_time: None,
            priority_pieces: std::iter::empty(),
            file_priorities: &file_priorities,
            file_infos: &file_infos,
            peer_has_piece: |_| true,
            can_steal: |_| true,
        });

        let piece = match result {
            AcquireResult::Reserved(p) => p,
            _ => panic!("Expected Reserved"),
        };

        assert!(tracker.is_inflight(piece));

        // Fail the piece (take_inflight + hash check fails + mark_piece_hash_failed)
        let duration = tracker.take_inflight(piece);
        assert!(duration.is_some());
        // Simulate failed hash check
        tracker.mark_piece_hash_failed(piece);

        // Should no longer be in-flight
        assert!(!tracker.is_inflight(piece));
        // Should not be in have
        assert!(!tracker.chunks().is_piece_have(piece));
        // Should be back in queue - verify by trying to reserve it again
        let result2 = tracker.acquire_piece(AcquireRequest {
            peer: peer(2),
            peer_avg_time: None,
            priority_pieces: std::iter::empty(),
            file_priorities: &file_priorities,
            file_infos: &file_infos,
            peer_has_piece: |p| p == piece, // Only has the failed piece
            can_steal: |_| true,
        });

        match result2 {
            AcquireResult::Reserved(p) => assert_eq!(p, piece),
            _ => panic!("Expected piece to be re-reservable after fail"),
        }
    }

    #[test]
    fn test_release_pieces_owned_by_peer() {
        let chunks = make_test_chunk_tracker(5);
        let mut tracker = PieceTracker::new(chunks);

        let file_infos = make_test_file_infos(5);
        let file_priorities = make_default_file_priorities(&file_infos);

        let peer_a = peer(1);
        let peer_b = peer(2);

        // Peer A reserves first two pieces (order: 0, 4, 1, 2, 3)
        // So peer A gets pieces 0 and 4
        let piece_a1 = match tracker.acquire_piece(AcquireRequest {
            peer: peer_a,
            peer_avg_time: None,
            priority_pieces: std::iter::empty(),
            file_priorities: &file_priorities,
            file_infos: &file_infos,
            peer_has_piece: |_| true,
            can_steal: |_| true,
        }) {
            AcquireResult::Reserved(p) => p,
            _ => panic!("Expected Reserved"),
        };
        let piece_a2 = match tracker.acquire_piece(AcquireRequest {
            peer: peer_a,
            peer_avg_time: None,
            priority_pieces: std::iter::empty(),
            file_priorities: &file_priorities,
            file_infos: &file_infos,
            peer_has_piece: |_| true,
            can_steal: |_| true,
        }) {
            AcquireResult::Reserved(p) => p,
            _ => panic!("Expected Reserved"),
        };

        // Peer B reserves next piece
        let piece_b = match tracker.acquire_piece(AcquireRequest {
            peer: peer_b,
            peer_avg_time: None,
            priority_pieces: std::iter::empty(),
            file_priorities: &file_priorities,
            file_infos: &file_infos,
            peer_has_piece: |_| true,
            can_steal: |_| true,
        }) {
            AcquireResult::Reserved(p) => p,
            _ => panic!("Expected Reserved"),
        };

        assert_eq!(tracker.inflight_count(), 3);
        assert!(tracker.is_inflight(piece_a1));
        assert!(tracker.is_inflight(piece_a2));
        assert!(tracker.is_inflight(piece_b));

        // Peer A dies
        let released = tracker.release_pieces_owned_by(peer_a);
        assert_eq!(released, 2);
        assert_eq!(tracker.inflight_count(), 1); // Only peer B's piece remains

        // Verify peer B's piece is still in-flight
        assert!(tracker.is_inflight(piece_b));
        // Verify peer A's pieces are no longer in-flight
        assert!(!tracker.is_inflight(piece_a1));
        assert!(!tracker.is_inflight(piece_a2));
    }

    #[test]
    fn test_into_chunks_requeues_inflight() {
        let chunks = make_test_chunk_tracker(5);
        let mut tracker = PieceTracker::new(chunks);

        let file_infos = make_test_file_infos(5);
        let file_priorities = make_default_file_priorities(&file_infos);

        // Reserve pieces 0 and 1
        tracker.acquire_piece(AcquireRequest {
            peer: peer(1),
            peer_avg_time: None,
            priority_pieces: std::iter::empty(),
            file_priorities: &file_priorities,
            file_infos: &file_infos,
            peer_has_piece: |_| true,
            can_steal: |_| true,
        });
        tracker.acquire_piece(AcquireRequest {
            peer: peer(1),
            peer_avg_time: None,
            priority_pieces: std::iter::empty(),
            file_priorities: &file_priorities,
            file_infos: &file_infos,
            peer_has_piece: |_| true,
            can_steal: |_| true,
        });

        assert_eq!(tracker.inflight_count(), 2);

        // Convert back to chunks (simulates pause)
        let chunks = tracker.into_chunks();

        // Create a new tracker and verify pieces are back in queue
        let mut new_tracker = PieceTracker::new(chunks);
        let result = new_tracker.acquire_piece(AcquireRequest {
            peer: peer(2),
            peer_avg_time: None,
            priority_pieces: std::iter::empty(),
            file_priorities: &file_priorities,
            file_infos: &file_infos,
            peer_has_piece: |_| true,
            can_steal: |_| true,
        });

        // Should get piece 0 again (was requeued)
        match result {
            AcquireResult::Reserved(p) => assert_eq!(p.get(), 0),
            _ => panic!("Expected to reserve piece 0 after into_chunks"),
        }
    }

    #[test]
    fn test_priority_pieces_checked_first() {
        let chunks = make_test_chunk_tracker(5);
        let mut tracker = PieceTracker::new(chunks);

        let file_infos = make_test_file_infos(5);
        let file_priorities = make_default_file_priorities(&file_infos);

        // Priority pieces: piece 3, then piece 2
        let piece3 = tracker
            .chunks()
            .get_lengths()
            .validate_piece_index(3)
            .unwrap();
        let piece2 = tracker
            .chunks()
            .get_lengths()
            .validate_piece_index(2)
            .unwrap();
        let priority = vec![piece3, piece2];

        let result = tracker.acquire_piece(AcquireRequest {
            peer: peer(1),
            peer_avg_time: None,
            priority_pieces: priority.into_iter(),
            file_priorities: &file_priorities,
            file_infos: &file_infos,
            peer_has_piece: |_| true,
            can_steal: |_| true,
        });

        // Should get piece 3 (first priority piece)
        match result {
            AcquireResult::Reserved(p) => assert_eq!(p.get(), 3),
            _ => panic!("Expected Reserved(3), got {:?}", result),
        }
    }

    #[test]
    fn test_none_available_when_no_pieces() {
        let chunks = make_test_chunk_tracker(5);
        let mut tracker = PieceTracker::new(chunks);

        let file_infos = make_test_file_infos(5);
        let file_priorities = make_default_file_priorities(&file_infos);

        // Peer has no pieces
        let result = tracker.acquire_piece(AcquireRequest {
            peer: peer(1),
            peer_avg_time: None,
            priority_pieces: std::iter::empty(),
            file_priorities: &file_priorities,
            file_infos: &file_infos,
            peer_has_piece: |_| false, // Peer has nothing
            can_steal: |_| true,
        });

        match result {
            AcquireResult::NoneAvailable => {}
            _ => panic!("Expected NoneAvailable, got {:?}", result),
        }
    }

    #[test]
    fn test_take_inflight_nonexistent_piece_returns_none() {
        let chunks = make_test_chunk_tracker(5);
        let mut tracker = PieceTracker::new(chunks);
        let piece = tracker
            .chunks()
            .get_lengths()
            .validate_piece_index(0)
            .unwrap();

        // Try to take a piece that's not in-flight
        let result = tracker.take_inflight(piece);
        assert!(result.is_none());
    }

    #[test]
    fn test_steal_only_pieces_peer_has() {
        // This test verifies the fix for a bug where try_steal didn't check
        // if the stealing peer actually has the piece in their bitfield.
        // Without this check, a peer could "steal" a piece they can't download,
        // leaving it stuck in inflight forever.

        let chunks = make_test_chunk_tracker(5);
        let mut tracker = PieceTracker::new(chunks);

        let file_infos = make_test_file_infos(5);
        let file_priorities = make_default_file_priorities(&file_infos);

        let peer_a = peer(1);
        let peer_b = peer(2);

        // Peer A reserves pieces 0 and 4 (first two in iteration order)
        let piece_0 = match tracker.acquire_piece(AcquireRequest {
            peer: peer_a,
            peer_avg_time: None,
            priority_pieces: std::iter::empty(),
            file_priorities: &file_priorities,
            file_infos: &file_infos,
            peer_has_piece: |_| true,
            can_steal: |_| true,
        }) {
            AcquireResult::Reserved(p) => {
                assert_eq!(p.get(), 0);
                p
            }
            _ => panic!("Expected Reserved"),
        };

        let piece_4 = match tracker.acquire_piece(AcquireRequest {
            peer: peer_a,
            peer_avg_time: None,
            priority_pieces: std::iter::empty(),
            file_priorities: &file_priorities,
            file_infos: &file_infos,
            peer_has_piece: |_| true,
            can_steal: |_| true,
        }) {
            AcquireResult::Reserved(p) => {
                assert_eq!(p.get(), 4);
                p
            }
            _ => panic!("Expected Reserved"),
        };

        // Sleep briefly so pieces become stealable
        std::thread::sleep(Duration::from_millis(5));

        // Peer B tries to acquire with:
        // - Very short avg_time (1ms) so 3x threshold = 3ms < 5ms elapsed
        // - peer_has_piece returns true ONLY for piece 4, NOT piece 0
        let result = tracker.acquire_piece(AcquireRequest {
            peer: peer_b,
            peer_avg_time: Some(Duration::from_millis(1)),
            priority_pieces: std::iter::empty(),
            file_priorities: &file_priorities,
            file_infos: &file_infos,
            peer_has_piece: |p| p.get() == 4, // Peer B only has piece 4
            can_steal: |_| true,
        });

        // Should steal piece 4 (which peer B has), NOT piece 0 (which peer B doesn't have)
        match result {
            AcquireResult::Stolen { piece, from_peer } => {
                assert_eq!(piece, piece_4, "Should steal piece 4 (the one peer B has)");
                assert_eq!(from_peer, peer_a);
                // Verify piece 0 is still owned by peer A (wasn't stolen)
                assert_eq!(tracker.get_inflight(piece_0).unwrap().peer, peer_a);
            }
            _ => panic!("Expected Stolen, got {:?}", result),
        }
    }

    // ===================== Scheduler spike tests =====================
    #[allow(clippy::cast_possible_truncation)]
    mod spike {
        use super::*;

        use crate::scheduler::{PieceScheduler, SchedulerContext, SchedulerDecision};
        use std::sync::{
            Mutex,
            atomic::{AtomicUsize, Ordering},
        };

        const N: u32 = 40;

        /// Verbatim copy of upstream v9.1.0 `PieceTracker::acquire_piece` (self → t).
        /// Reference for the differential test.
        fn upstream_acquire_piece<I, P, S>(
            t: &mut PieceTracker,
            mut req: AcquireRequest<I, P, S>,
        ) -> AcquireResult
        where
            I: Iterator<Item = ValidPieceIndex>,
            P: Fn(ValidPieceIndex) -> bool,
            S: Fn(ValidPieceIndex) -> bool,
        {
            if let Some(result) = t.try_steal(&req, 10.0) {
                return result;
            }
            for piece in &mut req.priority_pieces {
                if !t.chunks.is_piece_have(piece)
                    && !t.inflight.contains_key(&piece)
                    && (req.peer_has_piece)(piece)
                {
                    return t.reserve_piece(piece, req.peer);
                }
            }
            let queued: Vec<_> = t
                .chunks
                .iter_queued_pieces(req.file_priorities, req.file_infos)
                .collect();
            for piece in queued {
                if (req.peer_has_piece)(piece) {
                    return t.reserve_piece(piece, req.peer);
                }
            }
            if let Some(result) = t.try_steal(&req, 3.0) {
                return result;
            }
            AcquireResult::NoneAvailable
        }

        /// Comparable form of AcquireResult (it does not implement PartialEq).
        fn res(r: &AcquireResult) -> (u8, u32, Option<PeerHandle>) {
            match r {
                AcquireResult::Reserved(p) => (1, p.get(), None),
                AcquireResult::Stolen { piece, from_peer } => (2, piece.get(), Some(*from_peer)),
                AcquireResult::NoneAvailable => (0, 0, None),
            }
        }

        /// (have bits, sorted inflight (piece, owner), queued in upstream order)
        type State = (Vec<bool>, Vec<(u32, PeerHandle)>, Vec<u32>);

        fn state(t: &PieceTracker, fp: &FilePriorities, fi: &FileInfos) -> State {
            let lengths = *t.chunks.get_lengths();
            let have = (0..lengths.total_pieces())
                .map(|i| {
                    t.chunks
                        .is_piece_have(lengths.validate_piece_index(i).unwrap())
                })
                .collect();
            let mut inflight: Vec<_> = t.inflight.iter().map(|(p, i)| (p.get(), i.peer)).collect();
            inflight.sort();
            let queued = t
                .chunks
                .iter_queued_pieces(fp, fi)
                .map(|p| p.get())
                .collect();
            (have, inflight, queued)
        }

        /// Every piece is in exactly one of HAVE / IN_FLIGHT / QUEUED (all pieces selected).
        fn assert_invariant(t: &PieceTracker, fp: &FilePriorities, fi: &FileInfos) {
            let (have, inflight, queued) = state(t, fp, fi);
            for i in 0..have.len() as u32 {
                let n = have[i as usize] as u8
                    + inflight.iter().any(|(p, _)| *p == i) as u8
                    + queued.contains(&i) as u8;
                assert_eq!(n, 1, "piece {i} is in {n} states");
            }
        }

        fn pi(t: &PieceTracker, i: u32) -> ValidPieceIndex {
            t.chunks.get_lengths().validate_piece_index(i).unwrap()
        }

        struct Rng(u64);
        impl Rng {
            fn next(&mut self) -> u64 {
                // xorshift64
                self.0 ^= self.0 << 13;
                self.0 ^= self.0 >> 7;
                self.0 ^= self.0 << 17;
                self.0
            }
            fn below(&mut self, n: u64) -> u64 {
                self.next() % n
            }
            fn chance(&mut self, pct: u64) -> bool {
                self.below(100) < pct
            }
        }

        /// Scheduler driven by a closure; counts calls.
        struct FnScheduler<F> {
            f: F,
            calls: AtomicUsize,
        }
        impl<F: Fn(&SchedulerContext<'_>) -> SchedulerDecision + Send + Sync + 'static> FnScheduler<F> {
            fn new(f: F) -> Self {
                Self {
                    f,
                    calls: AtomicUsize::new(0),
                }
            }
            fn calls(&self) -> usize {
                self.calls.load(Ordering::SeqCst)
            }
        }
        impl<F: Fn(&SchedulerContext<'_>) -> SchedulerDecision + Send + Sync + 'static>
            PieceScheduler for FnScheduler<F>
        {
            fn select(&self, ctx: &SchedulerContext<'_>) -> SchedulerDecision {
                self.calls.fetch_add(1, Ordering::SeqCst);
                (self.f)(ctx)
            }
        }

        fn setup() -> (PieceTracker, FileInfos, FilePriorities) {
            let fi = make_test_file_infos(N);
            let fp = make_default_file_priorities(&fi);
            (PieceTracker::new(make_test_chunk_tracker(N)), fi, fp)
        }

        macro_rules! req {
            ($peer:expr, $fp:expr, $fi:expr, $has:expr) => {
                req!($peer, $fp, $fi, $has, None, std::iter::empty(), |_| true)
            };
            ($peer:expr, $fp:expr, $fi:expr, $has:expr, $avg:expr, $prio:expr, $steal:expr) => {
                AcquireRequest {
                    peer: $peer,
                    peer_avg_time: $avg,
                    priority_pieces: $prio,
                    file_priorities: $fp,
                    file_infos: $fi,
                    peer_has_piece: $has,
                    can_steal: $steal,
                }
            };
        }

        /// Test 1: DefaultScheduler path == upstream v9.1.0, on random operation sequences.
        #[test]
        fn test_spike_default_scheduler_matches_upstream_differential() {
            for seed in [1u64, 7, 42, 1337, 0xdead_beef] {
                let mut rng = Rng(seed);
                let (mut a, fi, fp) = setup();
                let (mut b, _, _) = setup();
                for step in 0..3000 {
                    match rng.below(10) {
                        0..=5 => {
                            let who = peer(1 + rng.below(4) as u8);
                            let has: Vec<bool> = (0..N).map(|_| rng.chance(70)).collect();
                            let prio: Vec<ValidPieceIndex> = if rng.chance(30) {
                                (0..rng.below(4))
                                    .map(|_| pi(&a, rng.below(N as u64) as u32))
                                    .collect()
                            } else {
                                vec![]
                            };
                            let h = |p: ValidPieceIndex| has[p.get_usize()];
                            let ra = a.acquire_piece(req!(
                                who,
                                &fp,
                                &fi,
                                h,
                                None,
                                prio.clone().into_iter(),
                                |_| true
                            ));
                            let rb = upstream_acquire_piece(
                                &mut b,
                                req!(who, &fp, &fi, h, None, prio.into_iter(), |_| true),
                            );
                            assert_eq!(res(&ra), res(&rb), "seed={seed} step={step}");
                        }
                        6..=8 => {
                            let mut keys: Vec<_> = a.inflight.keys().copied().collect();
                            keys.sort_by_key(|p| p.get());
                            if keys.is_empty() {
                                continue;
                            }
                            let p = keys[rng.below(keys.len() as u64) as usize];
                            a.take_inflight(p);
                            b.take_inflight(p);
                            if rng.chance(80) {
                                a.mark_piece_hash_ok(p);
                                b.mark_piece_hash_ok(p);
                            } else {
                                a.mark_piece_hash_failed(p);
                                b.mark_piece_hash_failed(p);
                            }
                        }
                        _ => {
                            let who = peer(1 + rng.below(4) as u8);
                            assert_eq!(
                                a.release_pieces_owned_by(who),
                                b.release_pieces_owned_by(who)
                            );
                        }
                    }
                    assert_eq!(
                        state(&a, &fp, &fi),
                        state(&b, &fp, &fi),
                        "seed={seed} step={step}"
                    );
                }
                assert_eq!(a.scheduler_rejected(), 0);
            }
        }

        /// Test 1b: steal ordering is preserved, including "steal 10x before streaming piece".
        #[test]
        fn test_spike_default_scheduler_matches_upstream_steal_order() {
            let (mut a, fi, fp) = setup();
            let (mut b, _, _) = setup();
            let (pa, pb) = (peer(1), peer(2));
            let all = |_: ValidPieceIndex| true;
            let r1 = a.acquire_piece(req!(pa, &fp, &fi, all));
            let r2 = upstream_acquire_piece(&mut b, req!(pa, &fp, &fi, all));
            assert_eq!(res(&r1), res(&r2));
            let owned = r1_piece(&r1);
            std::thread::sleep(Duration::from_millis(5));
            // Streaming piece 7 is eligible, but a 10x-slower piece exists: upstream steals first.
            let has = |p: ValidPieceIndex| p == owned || p.get() == 7;
            let prio_a = vec![pi(&a, 7)];
            let prio_b = vec![pi(&b, 7)];
            let avg = Some(Duration::from_micros(100));
            let ra = a.acquire_piece(req!(pb, &fp, &fi, has, avg, prio_a.into_iter(), |_| true));
            let rb = upstream_acquire_piece(
                &mut b,
                req!(pb, &fp, &fi, has, avg, prio_b.into_iter(), |_| true),
            );
            assert_eq!(res(&ra), res(&rb));
            assert_eq!(res(&ra), (2, owned.get(), Some(pa)));
            assert_eq!(state(&a, &fp, &fi), state(&b, &fp, &fi));
        }

        fn r1_piece(r: &AcquireResult) -> ValidPieceIndex {
            match r {
                AcquireResult::Reserved(p) => *p,
                other => panic!("expected Reserved, got {other:?}"),
            }
        }

        /// Test 2: a valid Reserve reserves exactly that piece.
        #[test]
        fn test_spike_reserve_valid() {
            let (mut t, fi, fp) = setup();
            let target = pi(&t, 17);
            let s = FnScheduler::new(move |_| SchedulerDecision::Reserve(target));
            let r = t.acquire_piece_with(req!(peer(1), &fp, &fi, |_| true), &s);
            assert_eq!(res(&r), (1, 17, None));
            assert_eq!(t.get_inflight(target).unwrap().peer, peer(1));
            assert!(!state(&t, &fp, &fi).2.contains(&17));
            assert_eq!(t.scheduler_rejected(), 0);
            assert_invariant(&t, &fp, &fi);
        }

        /// Test 3: invalid Reserve (in flight / HAVE / peer lacks it) → rejected, fallback.
        #[test]
        fn test_spike_reserve_invalid_falls_back() {
            let (mut t, fi, fp) = setup();
            let (mut d, _, _) = setup(); // twin driven by DefaultScheduler
            let inflight = r1_piece(&t.acquire_piece(req!(peer(2), &fp, &fi, |_| true)));
            d.acquire_piece(req!(peer(2), &fp, &fi, |_| true));
            let have = r1_piece(&t.acquire_piece(req!(peer(2), &fp, &fi, |_| true)));
            d.acquire_piece(req!(peer(2), &fp, &fi, |_| true));
            for x in [&mut t, &mut d] {
                x.take_inflight(have);
                x.mark_piece_hash_ok(have);
            }
            let lacking = pi(&t, 20);
            let has = move |p: ValidPieceIndex| p != lacking;

            for (i, bad) in [inflight, have, lacking].into_iter().enumerate() {
                let s = FnScheduler::new(move |_| SchedulerDecision::Reserve(bad));
                let r = t.acquire_piece_with(req!(peer(1), &fp, &fi, has), &s);
                let expected = d.acquire_piece(req!(peer(1), &fp, &fi, has));
                assert_eq!(res(&r), res(&expected), "bad decision #{i}");
                assert_eq!(t.scheduler_rejected(), i as u64 + 1);
                assert_eq!(state(&t, &fp, &fi), state(&d, &fp, &fi));
                assert_invariant(&t, &fp, &fi);
            }
        }

        /// Test 4: a valid Steal changes the owner, without any time threshold.
        #[test]
        fn test_spike_steal_valid() {
            let (mut t, fi, fp) = setup();
            let victim = r1_piece(&t.acquire_piece(req!(peer(1), &fp, &fi, |_| true)));
            let s = FnScheduler::new(move |_| SchedulerDecision::Steal(victim));
            let r = t.acquire_piece_with(req!(peer(2), &fp, &fi, |_| true), &s);
            assert_eq!(res(&r), (2, victim.get(), Some(peer(1))));
            assert_eq!(t.get_inflight(victim).unwrap().peer, peer(2));
            assert_eq!(t.inflight_count(), 1);
            assert_eq!(t.scheduler_rejected(), 0);
            assert_invariant(&t, &fp, &fi);
        }

        /// Test 5: invalid Steal (own piece / not in flight / peer lacks it / locked) → rejected.
        #[test]
        fn test_spike_steal_invalid_rejected() {
            // Each case: fresh tracker `t` (scheduler) and twin `d` (DefaultScheduler).
            // A rejected steal must leave `t` exactly where the Default fallback leaves `d`.
            for case in 0..4 {
                let (mut t, fi, fp) = setup();
                let (mut d, _, _) = setup();
                let mut mine = None;
                let mut theirs = None;
                for x in [&mut t, &mut d] {
                    mine = Some(r1_piece(
                        &x.acquire_piece(req!(peer(2), &fp, &fi, |_| true)),
                    ));
                    theirs = Some(r1_piece(
                        &x.acquire_piece(req!(peer(1), &fp, &fi, |_| true)),
                    ));
                }
                let (mine, theirs) = (mine.unwrap(), theirs.unwrap());
                let (target, peer_has, can_steal) = match case {
                    0 => (mine, true, true),       // own piece
                    1 => (pi(&t, 30), true, true), // not in flight (queued)
                    2 => (theirs, false, true),    // peer lacks it
                    _ => (theirs, true, false),    // locked for writing
                };
                let has = move |x: ValidPieceIndex| x == target && peer_has;
                let s = FnScheduler::new(move |_| SchedulerDecision::Steal(target));
                let r = t.acquire_piece_with(
                    req!(
                        peer(2),
                        &fp,
                        &fi,
                        has,
                        None,
                        std::iter::empty(),
                        move |_| can_steal
                    ),
                    &s,
                );
                let e = d.acquire_piece(req!(
                    peer(2),
                    &fp,
                    &fi,
                    has,
                    None,
                    std::iter::empty(),
                    move |_| can_steal
                ));
                assert_eq!(res(&r), res(&e), "case #{case}");
                assert!(!matches!(r, AcquireResult::Stolen { .. }), "case #{case}");
                assert_eq!(t.scheduler_rejected(), 1, "case #{case}");
                assert_eq!(state(&t, &fp, &fi), state(&d, &fp, &fi), "case #{case}");
                assert_eq!(
                    t.get_inflight(theirs).unwrap().peer,
                    peer(1),
                    "case #{case}"
                );
                assert_invariant(&t, &fp, &fi);
            }
        }

        /// Test 6: the state invariant holds after a long series of random decisions.
        #[test]
        fn test_spike_invariant_random_decisions() {
            for seed in [3u64, 99, 2024] {
                let rng = Mutex::new(Rng(seed));
                let (mut t, fi, fp) = setup();
                let lengths = *t.chunks.get_lengths();
                let s = FnScheduler::new(move |ctx: &SchedulerContext<'_>| {
                    let mut rng = rng.lock().unwrap();
                    let any = lengths
                        .validate_piece_index(rng.below(N as u64) as u32)
                        .unwrap();
                    match rng.below(6) {
                        0 => SchedulerDecision::Default,
                        1 => SchedulerDecision::Nothing,
                        2 if !ctx.queued.is_empty() => SchedulerDecision::Reserve(
                            ctx.queued[rng.below(ctx.queued.len() as u64) as usize],
                        ),
                        3 => match ctx.inflight.iter().next() {
                            Some((p, _, _)) => SchedulerDecision::Steal(p),
                            None => SchedulerDecision::Steal(any),
                        },
                        4 => SchedulerDecision::Reserve(any), // often invalid
                        _ => SchedulerDecision::Steal(any),   // often invalid
                    }
                });
                let mut step_rng = Rng(seed ^ 0x5555);
                for _ in 0..3000 {
                    if step_rng.chance(65) {
                        let who = peer(1 + step_rng.below(5) as u8);
                        let has: Vec<bool> = (0..N).map(|_| step_rng.chance(80)).collect();
                        t.acquire_piece_with(req!(who, &fp, &fi, |p| has[p.get_usize()]), &s);
                    } else if step_rng.chance(80) {
                        let mut keys: Vec<_> = t.inflight.keys().copied().collect();
                        keys.sort_by_key(|p| p.get());
                        if let Some(&p) =
                            keys.get(step_rng.below(keys.len().max(1) as u64) as usize)
                        {
                            t.take_inflight(p);
                            if step_rng.chance(85) {
                                t.mark_piece_hash_ok(p);
                            } else {
                                t.mark_piece_hash_failed(p);
                            }
                        }
                    } else {
                        t.release_pieces_owned_by(peer(1 + step_rng.below(5) as u8));
                    }
                    assert_invariant(&t, &fp, &fi);
                }
                assert!(
                    t.scheduler_rejected() > 0,
                    "random decisions should hit validation"
                );
            }
        }

        /// Test 7: the scheduler sees the full queue, in upstream order, and cannot change it.
        #[test]
        fn test_spike_queued_snapshot_is_full_and_unchanged() {
            let (mut t, fi, fp) = setup();
            r1_piece(&t.acquire_piece(req!(peer(3), &fp, &fi, |_| true)));
            let before = state(&t, &fp, &fi).2;
            let seen = std::sync::Arc::new(Mutex::new(Vec::new()));
            let seen2 = seen.clone();
            let s = FnScheduler::new(move |ctx: &SchedulerContext<'_>| {
                *seen2.lock().unwrap() = ctx.queued.iter().map(|p| p.get()).collect();
                SchedulerDecision::Nothing
            });
            t.acquire_piece_with(req!(peer(1), &fp, &fi, |_| true), &s);
            assert_eq!(*seen.lock().unwrap(), before);
            assert_eq!(state(&t, &fp, &fi).2, before);
        }

        /// Test 8: after an invalid decision the fallback works on the full, unchanged queue.
        #[test]
        fn test_spike_fallback_gets_full_queue() {
            let (mut t, fi, fp) = setup();
            let (mut d, _, _) = setup();
            // Peer only has the last queued piece: a fallback with a truncated queue would miss it.
            let last = *state(&t, &fp, &fi).2.last().unwrap();
            let has = move |p: ValidPieceIndex| p.get() == last;
            let first = pi(&t, 0);
            let s = FnScheduler::new(move |_| SchedulerDecision::Reserve(first));
            let r = t.acquire_piece_with(req!(peer(1), &fp, &fi, has), &s);
            let expected = d.acquire_piece(req!(peer(1), &fp, &fi, has));
            assert_eq!(res(&r), (1, last, None));
            assert_eq!(res(&r), res(&expected));
            assert_eq!(t.scheduler_rejected(), 1);
        }

        /// Test 9 (plan test 12): Nothing → NoneAvailable, no state change, one call per attempt.
        #[test]
        fn test_spike_nothing_changes_nothing() {
            let (mut t, fi, fp) = setup();
            let held = r1_piece(&t.acquire_piece(req!(peer(2), &fp, &fi, |_| true)));
            t.take_inflight(held);
            t.mark_piece_hash_ok(held);
            r1_piece(&t.acquire_piece(req!(peer(2), &fp, &fi, |_| true)));
            let before = state(&t, &fp, &fi);
            let s = FnScheduler::new(|_| SchedulerDecision::Nothing);
            for attempt in 1..=25 {
                let avg = Some(Duration::from_nanos(1)); // would allow stealing under Default
                let r = t.acquire_piece_with(
                    req!(peer(1), &fp, &fi, |_| true, avg, std::iter::empty(), |_| {
                        true
                    }),
                    &s,
                );
                assert_eq!(res(&r), (0, 0, None));
                assert_eq!(s.calls(), attempt);
            }
            assert_eq!(state(&t, &fp, &fi), before);
            assert_eq!(t.scheduler_rejected(), 0);
        }

        /// Streaming precedence: the scheduler is not consulted while a streaming piece is eligible.
        #[test]
        fn test_spike_streaming_piece_bypasses_scheduler() {
            let (mut t, fi, fp) = setup();
            let s = FnScheduler::new(|_| SchedulerDecision::Nothing);
            let prio = vec![pi(&t, 33)];
            let r = t.acquire_piece_with(
                req!(peer(1), &fp, &fi, |_| true, None, prio.into_iter(), |_| {
                    true
                }),
                &s,
            );
            assert_eq!(res(&r), (1, 33, None));
            assert_eq!(s.calls(), 0);
            // Streaming piece now in flight → no eligible streaming piece → scheduler consulted.
            let prio = vec![pi(&t, 33)];
            let r = t.acquire_piece_with(
                req!(peer(1), &fp, &fi, |_| true, None, prio.into_iter(), |_| {
                    true
                }),
                &s,
            );
            assert_eq!(res(&r), (0, 0, None));
            assert_eq!(s.calls(), 1);
        }

        /// Hash-fail path (unchanged by the spike) requeues the piece; invariant holds.
        #[test]
        fn test_spike_hash_failed_requeues() {
            let (mut t, fi, fp) = setup();
            let target = pi(&t, 11);
            let s = FnScheduler::new(move |_| SchedulerDecision::Reserve(target));
            t.acquire_piece_with(req!(peer(1), &fp, &fi, |_| true), &s);
            t.take_inflight(target);
            t.mark_piece_hash_failed(target);
            assert!(state(&t, &fp, &fi).2.contains(&11));
            assert!(!t.chunks.is_piece_have(target));
            assert_invariant(&t, &fp, &fi);
        }

        /// Per-call overhead of the scheduler hook. Measures a non-mutating worst case:
        /// the peer has none of the queued pieces, so the whole queue is scanned and the
        /// result is NoneAvailable. Run:
        /// cargo test --release -p librqbit --lib bench_spike -- --ignored --nocapture
        #[test]
        #[ignore = "benchmark"]
        fn bench_spike_acquire_overhead() {
            struct ReadsAllInflight;
            impl PieceScheduler for ReadsAllInflight {
                fn select(&self, ctx: &SchedulerContext<'_>) -> SchedulerDecision {
                    let s: u64 = ctx
                        .inflight
                        .iter()
                        .map(|(p, _, d)| p.get() as u64 + d.as_nanos() as u64)
                        .sum();
                    std::hint::black_box(s);
                    SchedulerDecision::Default
                }
            }
            const PIECES: u32 = 8192;
            const ITERS: u32 = 2000;
            let fi = make_test_file_infos(PIECES);
            let fp = make_default_file_priorities(&fi);
            println!("BENCH pieces={PIECES} iters={ITERS} (ns per acquire, median of 5 batches)");
            for inflight in [0u32, 256, 2048] {
                for steal in [false, true] {
                    let mut t = PieceTracker::new(make_test_chunk_tracker(PIECES));
                    // `inflight` pieces reserved by 256 different peers.
                    for i in 0..inflight {
                        let who = SocketAddr::new(
                            IpAddr::V4(Ipv4Addr::new(10, 0, (i % 256) as u8, 1)),
                            1,
                        );
                        t.acquire_piece(req!(who, &fp, &fi, |_| true));
                    }
                    assert_eq!(t.inflight_count(), inflight as usize);
                    // steal=true: try_steal scans in-flight pieces (no piece qualifies: peer has none).
                    let avg = steal.then_some(Duration::from_secs(3600));
                    let none = |_: ValidPieceIndex| false;
                    let mut run = |variant: u8| -> u128 {
                        let mut batches: Vec<u128> = (0..5)
                            .map(|_| {
                                let start = Instant::now();
                                for _ in 0..ITERS {
                                    let r = match variant {
                                        0 => upstream_acquire_piece(
                                            &mut t,
                                            req!(
                                                peer(1),
                                                &fp,
                                                &fi,
                                                none,
                                                avg,
                                                std::iter::empty(),
                                                |_| true
                                            ),
                                        ),
                                        1 => t.acquire_piece(req!(
                                            peer(1),
                                            &fp,
                                            &fi,
                                            none,
                                            avg,
                                            std::iter::empty(),
                                            |_| true
                                        )),
                                        _ => t.acquire_piece_with(
                                            req!(
                                                peer(1),
                                                &fp,
                                                &fi,
                                                none,
                                                avg,
                                                std::iter::empty(),
                                                |_| true
                                            ),
                                            &ReadsAllInflight,
                                        ),
                                    };
                                    std::hint::black_box(&r);
                                }
                                start.elapsed().as_nanos() / ITERS as u128
                            })
                            .collect();
                        batches.sort();
                        batches[2]
                    };
                    let (up, def, all) = (run(0), run(1), run(2));
                    println!(
                        "BENCH inflight={inflight:>4} steal_scan={steal:<5} upstream={up:>7} default={def:>7} ({:+.1}%) reads_all_inflight={all:>7} ({:+.1}%)",
                        (def as f64 / up as f64 - 1.0) * 100.0,
                        (all as f64 / up as f64 - 1.0) * 100.0
                    );
                }
            }
        }
    }
}
