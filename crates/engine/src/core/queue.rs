//! Queue slots and seeding goals (contracts.md §4 Queued/Completed, §13). Pure decisions; the
//! engine applies them by pausing and resuming librqbit torrents.

use crate::api::{Queue, Seeding, TorrentOptions};

/// A torrent that wants to run (not user-paused, not completed, no error, not checking).
pub(super) struct Candidate {
    pub finished: bool,
}

/// For candidates sorted by queue position: `true` = may run, `false` = Queued. Downloads and
/// seeds have separate slots; 0 means unlimited.
pub(super) fn plan(cands: &[Candidate], q: &Queue) -> Vec<bool> {
    let (mut downloads, mut seeds) = (0u32, 0u32);
    cands
        .iter()
        .map(|c| {
            let (limit, used) = match c.finished {
                true => (q.max_active_seeds, &mut seeds),
                false => (q.max_active_downloads, &mut downloads),
            };
            let run = limit == 0 || *used < limit;
            *used += u32::from(run);
            run
        })
        .collect()
}

/// Lifetime ratio. When nothing was downloaded (the data was already there), the torrent size
/// is the denominator, as in common clients.
pub(super) fn ratio(uploaded: u64, downloaded: u64, total_bytes: u64) -> f64 {
    let denom = if downloaded > 0 {
        downloaded
    } else {
        total_bytes
    };
    match denom {
        0 => 0.0,
        d => uploaded as f64 / d as f64,
    }
}

/// Whether a seeding torrent reached its ratio or time goal (per-torrent value, else global).
pub(super) fn goal_reached(
    o: &TorrentOptions,
    global: &Seeding,
    ratio: f64,
    seeding_secs: u64,
) -> bool {
    let ratio_goal = o.seed_ratio.or(global.ratio);
    let minutes_goal = o.seed_minutes.or(global.minutes);
    ratio_goal.is_some_and(|g| ratio >= g)
        || minutes_goal.is_some_and(|m| seeding_secs >= u64::from(m) * 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(finished: bool) -> Candidate {
        Candidate { finished }
    }

    #[test]
    fn separate_slots_fifo() {
        let q = Queue {
            max_active_downloads: 1,
            max_active_seeds: 2,
        };
        let cands = [c(false), c(true), c(false), c(true), c(true)];
        assert_eq!(plan(&cands, &q), [true, true, false, true, false]);
        let unlimited = Queue {
            max_active_downloads: 0,
            max_active_seeds: 0,
        };
        assert!(plan(&cands, &unlimited).iter().all(|r| *r));
    }

    #[test]
    fn ratio_and_goals() {
        assert_eq!(ratio(10, 0, 0), 0.0);
        assert_eq!(ratio(50, 0, 100), 0.5);
        assert_eq!(ratio(300, 100, 1000), 3.0);
        let none = TorrentOptions::default();
        let g = Seeding {
            ratio: Some(1.0),
            minutes: Some(10),
        };
        assert!(!goal_reached(&none, &Seeding::default(), 99.0, u64::MAX));
        assert!(goal_reached(&none, &g, 1.0, 0));
        assert!(goal_reached(&none, &g, 0.0, 600));
        assert!(!goal_reached(&none, &g, 0.99, 599));
        // Per-torrent values override the global ones.
        let own = TorrentOptions {
            seed_ratio: Some(5.0),
            seed_minutes: Some(60),
        };
        assert!(!goal_reached(&own, &g, 1.0, 600));
        assert!(goal_reached(&own, &g, 5.0, 0));
    }
}
