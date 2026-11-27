//! LocalTorrent E9: standard BitTorrent choking (BEP 3, mainline/libtorrent style).
//!
//! Upstream librqbit unchokes every peer on connect. With a choker a torrent uploads to
//! a fixed number of interested peers at a time:
//! - every [`RECHOKE_INTERVAL`] the regular slots go to the interested peers we downloaded
//!   the most from in the last round (tit-for-tat); when seeding, to the peers we uploaded
//!   the most to (libtorrent's `fastest_upload`);
//! - one optimistic slot rotates every [`OPTIMISTIC_INTERVAL`] to the interested peer that
//!   waited the longest without a slot;
//! - between rounds a free slot (a holder left or lost interest, or a new peer became
//!   interested while there was room) is filled at once.
//!
//! This file is the decision logic only, with an explicit clock, so it is tested without
//! a network. `torrent_state::live` feeds it peer counters and sends Choke/Unchoke.
//! Written from the BEP 3 text and the published mainline algorithm; no code copied.

use std::{
    collections::{HashMap, HashSet},
    net::SocketAddr,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};

pub const RECHOKE_INTERVAL: Duration = Duration::from_secs(10);
pub const OPTIMISTIC_INTERVAL: Duration = Duration::from_secs(30);

/// Choker settings (per session, applied per torrent).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChokerOptions {
    /// Regular (tit-for-tat) upload slots per torrent. One optimistic slot comes on top.
    /// Mainline BitTorrent uses 4.
    pub upload_slots: usize,
}

impl Default for ChokerOptions {
    fn default() -> Self {
        Self { upload_slots: 4 }
    }
}

/// The E9 peer-wire switches of `SessionOptions`, carried to every torrent.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct PeerWireOptions {
    pub choker: Option<ChokerOptions>,
    pub fast_extension: bool,
    pub respect_peer_choke: bool,
    /// LocalTorrent MSE/PE policy (`SessionOptions::encryption`).
    pub encryption: crate::Encryption,
}

/// What the choker needs to know about one live peer.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ChokerPeer {
    pub addr: SocketAddr,
    pub interested: bool,
    pub unchoked: bool,
    /// Lifetime counters; the choker turns them into per-round deltas.
    pub fetched_bytes: u64,
    pub uploaded_bytes: u64,
}

#[derive(Debug)]
pub(crate) struct Choker {
    opts: ChokerOptions,
    optimistic: Option<SocketAddr>,
    last_optimistic_rotation: Option<Instant>,
    /// Counters at the previous round, for the per-round rates.
    prev: HashMap<SocketAddr, (u64, u64)>,
    /// Since when each peer waits for a slot: its last unchoke, or when the choker first
    /// saw it. The smallest value waited the longest.
    waiting_since: HashMap<SocketAddr, Instant>,
}

impl Choker {
    pub fn new(opts: ChokerOptions) -> Self {
        Self {
            opts,
            optimistic: None,
            last_optimistic_rotation: None,
            prev: HashMap::new(),
            waiting_since: HashMap::new(),
        }
    }

    fn total_slots(&self) -> usize {
        self.opts.upload_slots.max(1) + 1
    }

    /// Order for "who waited the longest". The address breaks ties so the outcome is
    /// deterministic.
    fn waited_longest_key(&self, addr: &SocketAddr) -> (Option<Instant>, SocketAddr) {
        (self.waiting_since.get(addr).copied(), *addr)
    }

    fn note_peers(&mut self, peers: &[ChokerPeer], now: Instant) {
        for p in peers {
            self.waiting_since.entry(p.addr).or_insert(now);
        }
    }

    /// A full rechoke round. Returns the peers that should be unchoked after it; every
    /// other peer should be choked.
    pub fn rechoke(
        &mut self,
        peers: &[ChokerPeer],
        seeding: bool,
        now: Instant,
    ) -> HashSet<SocketAddr> {
        // Per-round deltas. A peer seen for the first time starts at zero.
        let mut rates: HashMap<SocketAddr, (u64, u64)> = HashMap::with_capacity(peers.len());
        for p in peers {
            let (pf, pu) = self
                .prev
                .get(&p.addr)
                .copied()
                .unwrap_or((p.fetched_bytes, p.uploaded_bytes));
            rates.insert(
                p.addr,
                (
                    p.fetched_bytes.saturating_sub(pf),
                    p.uploaded_bytes.saturating_sub(pu),
                ),
            );
        }
        self.prev = peers
            .iter()
            .map(|p| (p.addr, (p.fetched_bytes, p.uploaded_bytes)))
            .collect();
        let present: HashSet<SocketAddr> = peers.iter().map(|p| p.addr).collect();
        self.waiting_since.retain(|a, _| present.contains(a));
        self.note_peers(peers, now);

        let mut candidates: Vec<SocketAddr> = peers
            .iter()
            .filter(|p| p.interested)
            .map(|p| p.addr)
            .collect();
        candidates.sort_by(|a, b| {
            let (da, ua) = rates[a];
            let (db, ub) = rates[b];
            let by_rate = if seeding {
                ub.cmp(&ua)
            } else {
                db.cmp(&da).then(ub.cmp(&ua))
            };
            by_rate.then_with(|| self.waited_longest_key(a).cmp(&self.waited_longest_key(b)))
        });

        let regular_slots = self.opts.upload_slots.max(1);
        let regular: HashSet<SocketAddr> = candidates.iter().take(regular_slots).copied().collect();

        let rotate = match (self.optimistic, self.last_optimistic_rotation) {
            (Some(o), Some(t)) => {
                now.duration_since(t) >= OPTIMISTIC_INTERVAL
                    || regular.contains(&o)
                    || !candidates.contains(&o)
            }
            _ => true,
        };
        if rotate {
            self.optimistic = candidates
                .iter()
                .filter(|a| !regular.contains(a))
                .min_by_key(|a| self.waited_longest_key(a))
                .copied();
            self.last_optimistic_rotation = Some(now);
        }

        let mut unchoke = regular;
        unchoke.extend(self.optimistic);
        for a in &unchoke {
            self.waiting_since.insert(*a, now);
        }
        unchoke
    }

    /// Between rounds: if a slot is free, the interested choked peer that waited the
    /// longest gets it. Returns that peer, if any. Call again until it returns None.
    pub fn fill_free_slot(&mut self, peers: &[ChokerPeer], now: Instant) -> Option<SocketAddr> {
        self.note_peers(peers, now);
        let used = peers.iter().filter(|p| p.unchoked && p.interested).count();
        if used >= self.total_slots() {
            return None;
        }
        let pick = peers
            .iter()
            .filter(|p| p.interested && !p.unchoked)
            .map(|p| p.addr)
            .min_by_key(|a| self.waited_longest_key(a))?;
        self.waiting_since.insert(pick, now);
        Some(pick)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addr(i: u8) -> SocketAddr {
        SocketAddr::from(([10, 0, 0, i], 6881))
    }

    fn peer(i: u8, interested: bool, fetched: u64, uploaded: u64) -> ChokerPeer {
        ChokerPeer {
            addr: addr(i),
            interested,
            unchoked: false,
            fetched_bytes: fetched,
            uploaded_bytes: uploaded,
        }
    }

    fn set(ids: &[u8]) -> HashSet<SocketAddr> {
        ids.iter().map(|i| addr(*i)).collect()
    }

    #[test]
    fn test_few_interested_peers_all_unchoked_uninterested_never() {
        let mut c = Choker::new(ChokerOptions { upload_slots: 4 });
        let t0 = Instant::now();
        let peers = [
            peer(1, true, 0, 0),
            peer(2, true, 0, 0),
            peer(3, false, 0, 0),
        ];
        assert_eq!(c.rechoke(&peers, false, t0), set(&[1, 2]));
    }

    #[test]
    fn test_tit_for_tat_picks_best_uploaders_to_us() {
        let mut c = Choker::new(ChokerOptions { upload_slots: 2 });
        let t0 = Instant::now();
        let mut peers: Vec<ChokerPeer> = (1..=6).map(|i| peer(i, true, 0, 0)).collect();
        c.rechoke(&peers, false, t0);
        // Next round peer 5 sent us the most, then peer 3; everybody else nothing.
        peers[4].fetched_bytes = 900;
        peers[2].fetched_bytes = 500;
        peers[0].fetched_bytes = 10;
        let u = c.rechoke(&peers, false, t0 + RECHOKE_INTERVAL);
        assert!(u.contains(&addr(5)) && u.contains(&addr(3)), "{u:?}");
        let mut regular = u.clone();
        regular.remove(&c.optimistic.unwrap());
        assert_eq!(
            regular,
            set(&[5, 3]),
            "third best (1) is not regular: {u:?}"
        );
        assert_eq!(u.len(), 3, "2 regular + 1 optimistic");
    }

    #[test]
    fn test_rates_are_per_round_not_lifetime() {
        let mut c = Choker::new(ChokerOptions { upload_slots: 1 });
        let t0 = Instant::now();
        let mut peers = vec![
            peer(1, true, 0, 0),
            peer(2, true, 0, 0),
            peer(3, true, 0, 0),
        ];
        c.rechoke(&peers, false, t0);
        peers[0].fetched_bytes = 10_000; // big burst in round 1
        let u = c.rechoke(&peers, false, t0 + RECHOKE_INTERVAL);
        assert!(u.contains(&addr(1)));
        peers[1].fetched_bytes = 100; // round 2: only peer 2 sends
        let u = c.rechoke(&peers, false, t0 + RECHOKE_INTERVAL * 2);
        // Peer 2 takes the regular slot: peer 1's lifetime lead does not count.
        assert!(u.contains(&addr(2)), "{u:?}");
    }

    #[test]
    fn test_seeding_ranks_by_upload_rate() {
        let mut c = Choker::new(ChokerOptions { upload_slots: 1 });
        let t0 = Instant::now();
        let mut peers = vec![
            peer(1, true, 0, 0),
            peer(2, true, 0, 0),
            peer(3, true, 0, 0),
        ];
        c.rechoke(&peers, true, t0);
        peers[2].uploaded_bytes = 1000;
        peers[0].fetched_bytes = 5000; // irrelevant while seeding
        let u = c.rechoke(&peers, true, t0 + RECHOKE_INTERVAL);
        assert!(u.contains(&addr(3)), "{u:?}");
    }

    #[test]
    fn test_optimistic_unchoke_rotates_every_30s_to_longest_waiting() {
        let mut c = Choker::new(ChokerOptions { upload_slots: 1 });
        let t0 = Instant::now();
        // Peer 1 is the clear regular winner every round; 2, 3, 4 send nothing.
        let mut peers: Vec<ChokerPeer> = (1..=4).map(|i| peer(i, true, 0, 0)).collect();
        let mut optimistics = Vec::new();
        let mut t = t0;
        for round in 0..10u64 {
            peers[0].fetched_bytes += 1000;
            let u = c.rechoke(&peers, false, t);
            assert!(round == 0 || u.contains(&addr(1)), "round {round}: {u:?}");
            assert_eq!(u.len(), 2, "round {round}: one regular + one optimistic");
            optimistics.push(c.optimistic.unwrap());
            t += RECHOKE_INTERVAL;
        }
        // Rounds 0..=2 keep the same optimistic peer (rotation every 3 rounds = 30 s).
        assert_eq!(optimistics[1], optimistics[0]);
        assert_eq!(optimistics[2], optimistics[0]);
        assert_ne!(optimistics[3], optimistics[2], "rotated at 30 s");
        assert_eq!(optimistics[4], optimistics[3]);
        assert_ne!(optimistics[6], optimistics[5], "rotated at 60 s");
        // Every non-regular peer got the optimistic slot within 3 rotations.
        let seen: HashSet<_> = optimistics[3..].iter().copied().collect();
        assert!(seen.is_superset(&set(&[2, 3, 4])), "{seen:?}");
    }

    #[test]
    fn test_optimistic_peer_promoted_to_regular_frees_optimistic_slot() {
        let mut c = Choker::new(ChokerOptions { upload_slots: 1 });
        let t0 = Instant::now();
        let mut peers: Vec<ChokerPeer> = (1..=3).map(|i| peer(i, true, 0, 0)).collect();
        peers[0].fetched_bytes = 0;
        c.rechoke(&peers, false, t0);
        let opt = c.optimistic.unwrap();
        // The optimistic peer turns out to be the best uploader to us.
        let idx = peers.iter().position(|p| p.addr == opt).unwrap();
        peers[idx].fetched_bytes = 10_000;
        let u = c.rechoke(&peers, false, t0 + RECHOKE_INTERVAL);
        assert!(u.contains(&opt));
        assert_ne!(
            c.optimistic,
            Some(opt),
            "a new optimistic peer was picked at once"
        );
        assert_eq!(u.len(), 2);
    }

    #[test]
    fn test_fill_free_slot_between_rounds() {
        let mut c = Choker::new(ChokerOptions { upload_slots: 1 });
        let t0 = Instant::now();
        let mut peers = vec![
            peer(1, true, 0, 0),
            peer(2, true, 0, 0),
            peer(3, true, 0, 0),
        ];
        // Nobody unchoked yet: two slots free (1 regular + 1 optimistic).
        let a = c.fill_free_slot(&peers, t0).unwrap();
        peers.iter_mut().find(|p| p.addr == a).unwrap().unchoked = true;
        let b = c.fill_free_slot(&peers, t0).unwrap();
        assert_ne!(a, b);
        peers.iter_mut().find(|p| p.addr == b).unwrap().unchoked = true;
        assert_eq!(c.fill_free_slot(&peers, t0), None, "all slots used");
        // A holder loses interest: its slot is free again.
        peers.iter_mut().find(|p| p.addr == a).unwrap().interested = false;
        let c3 = c.fill_free_slot(&peers, t0).unwrap();
        assert!(c3 != a && c3 != b);
    }
}
