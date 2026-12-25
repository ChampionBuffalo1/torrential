//! How long a title play waits for the quality its season should play in.

use std::time::Duration;

use tokio::time::Instant;

use super::Timing;
use super::choice::Season;

/// The deadlines of one play, from when the person asked for it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Clock {
    /// A second source starts beside one that is still slow.
    pub second: Instant,
    /// Whatever is ready plays, in any quality.
    pub quality: Instant,
    pub end: Instant,
}

impl Clock {
    /// After a fallback the wait is shorter, so it does not repeat with every episode. A person
    /// whose video stalled has `waited` already.
    pub fn new(asked: Instant, season: &Season, waited: bool, timing: &Timing) -> Self {
        let brief = waited || season.fell_back();
        let quality = match season.quality() {
            None => Duration::ZERO,
            Some(_) if waited => Duration::ZERO,
            Some(_) if season.picked && !brief => timing.quality,
            Some(_) => timing.second,
        };
        let end = asked + timing.budget;
        Self {
            second: (asked + if brief { timing.second / 2 } else { timing.second }).min(end),
            quality: (asked + quality).min(end),
            end,
        }
    }

    /// A prefetch, which no one waits for, looks for the quality longer and tries one at a time.
    pub fn unhurried(asked: Instant, quality: Duration, budget: Duration) -> Self {
        Self { second: asked + budget, quality: asked + quality, end: asked + budget }
    }
}

#[cfg(test)]
mod tests {
    use super::super::choice::Source;
    use super::*;
    use torrential_core::{ReleaseId, TorrentId};

    #[test]
    fn a_play_waits_thirty_seconds_for_a_picked_quality_and_half_as_long_after_a_fallback() {
        let source = |name: &str| {
            let job = TorrentId::from_bytes([1; 20]);
            Some(Source { release: ReleaseId::Torrent(job), job, name: name.into() })
        };
        let picked = Season { chosen: source("Harbor.Lights.S01.1080p"), picked: true, ..Season::default() };
        let fell_back = Season { last: source("Harbor.Lights.S01.720p"), ..picked.clone() };
        let started = Season { picked: false, ..picked.clone() };
        let asked = Instant::now();
        let waits = |season: &Season, waited: bool| {
            let clock = Clock::new(asked, season, waited, &Timing::default());
            [clock.second, clock.quality, clock.end].map(|at| (at - asked).as_millis())
        };
        assert_eq!(waits(&picked, false), [15_000, 30_000, 60_000]);
        assert_eq!(waits(&fell_back, false), [7_500, 15_000, 60_000]);
        assert_eq!(waits(&started, false), [15_000, 15_000, 60_000]);
        assert_eq!(waits(&Season::default(), false), [15_000, 0, 60_000]);
        assert_eq!(waits(&picked, true), [7_500, 0, 60_000], "the video on screen stalled");
    }

    #[test]
    fn waits_longer_than_the_budget_stop_at_the_end() {
        let job = TorrentId::from_bytes([1; 20]);
        let chosen = Some(Source { release: ReleaseId::Torrent(job), job, name: "Harbor.Lights.S01.1080p".into() });
        let picked = Season { chosen, picked: true, ..Season::default() };
        let asked = Instant::now();
        let timing = Timing {
            budget: Duration::from_secs(10),
            second: Duration::from_secs(20),
            quality: Duration::from_secs(30),
            ..Timing::default()
        };
        let clock = Clock::new(asked, &picked, false, &timing);
        assert_eq!(clock.end, asked + Duration::from_secs(10));
        assert_eq!(clock.second, clock.end);
        assert_eq!(clock.quality, clock.end);
    }
}
