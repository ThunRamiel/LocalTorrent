//! Pluggable piece selection.
//!
//! A [`PieceScheduler`] only *proposes* which piece a peer should download next.
//! The piece tracker validates every proposal and performs all state transitions
//! itself, so a scheduler can never break the piece state invariants
//! (HAVE / QUEUED / IN_FLIGHT / NOT_NEEDED). Invalid proposals are logged, counted
//! and replaced by the upstream algorithm ([`SchedulerDecision::Default`]).
//!
//! Streaming priority pieces always take precedence: the scheduler is not consulted
//! while a streaming piece is available for the peer.

use std::{
    collections::HashMap,
    net::SocketAddr,
    time::{Duration, Instant},
};

pub use librqbit_core::lengths::ValidPieceIndex;

use crate::piece_tracker::InflightPiece;

/// Chooses the next piece for a peer.
///
/// `select` is called while the torrent state write lock is held, once per piece
/// acquisition attempt of a peer. It must be synchronous and cheap: no `.await`,
/// no I/O, no long computations. Compute peer scores elsewhere and only read them here.
pub trait PieceScheduler: Send + Sync + 'static {
    fn select(&self, ctx: &SchedulerContext<'_>) -> SchedulerDecision;
}

/// Read-only view of the state relevant for one acquisition attempt.
pub struct SchedulerContext<'a> {
    /// The peer asking for work.
    pub peer: SocketAddr,
    /// The peer's average time to download a piece, if known.
    pub peer_avg_piece_time: Option<Duration>,
    /// Returns true if the peer has the piece.
    pub peer_has_piece: &'a dyn Fn(ValidPieceIndex) -> bool,
    /// QUEUED pieces in upstream order (file priority order). Immutable snapshot.
    pub queued: &'a [ValidPieceIndex],
    /// IN_FLIGHT pieces. Borrowed view, no copy.
    pub inflight: InflightView<'a>,
}

/// Borrowed, immutable view of the in-flight pieces.
#[derive(Clone, Copy)]
pub struct InflightView<'a>(pub(crate) &'a HashMap<ValidPieceIndex, InflightPiece>);

impl<'a> InflightView<'a> {
    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Owner and time since the piece was reserved (or last stolen).
    pub fn get(&self, piece: ValidPieceIndex) -> Option<(SocketAddr, Duration)> {
        self.0.get(&piece).map(|i| (i.peer, i.started.elapsed()))
    }

    /// (piece, owner, time since reserved). Iteration order is unspecified.
    pub fn iter(&self) -> impl Iterator<Item = (ValidPieceIndex, SocketAddr, Duration)> + 'a {
        let now = Instant::now();
        self.0
            .iter()
            .map(move |(p, i)| (*p, i.peer, now.saturating_duration_since(i.started)))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchedulerDecision {
    /// Reserve this QUEUED piece. Valid only if it is queued and the peer has it.
    Reserve(ValidPieceIndex),
    /// Take over this IN_FLIGHT piece from another peer. Valid only if another peer
    /// owns it, this peer has it, and the piece is not locked for writing.
    Steal(ValidPieceIndex),
    /// Use the upstream algorithm: steal (10x slower) → queue → steal (3x slower).
    Default,
    /// Don't download anything from this peer in this attempt. Changes no state.
    ///
    /// The peer's requester retries after at most ~5s (or earlier when pieces are
    /// released). Note: if the remote peer sends nothing for longer than the peer
    /// read/write timeout (10s by default), the connection is closed by the reader,
    /// exactly as when no piece is available upstream.
    Nothing,
}

/// The upstream behavior.
#[derive(Debug, Default, Clone, Copy)]
pub struct DefaultScheduler;

impl PieceScheduler for DefaultScheduler {
    fn select(&self, _ctx: &SchedulerContext<'_>) -> SchedulerDecision {
        SchedulerDecision::Default
    }
}
