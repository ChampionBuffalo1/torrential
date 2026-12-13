//! What a request for a segment gets. This is the one place that decides when ffmpeg starts, so
//! a seek starts exactly one run and a scrub across the seek bar can't start a storm of them.

use std::time::Duration;

/// A segment at most this many past the one a run collects now is waited for: the run gets there
/// sooner than a new one would start.
pub const NEAR: u32 = 3;
/// Runs of one rendition start at most this often. A request that would start another sooner
/// waits, and the newest one by then starts it.
pub const BETWEEN_STARTS: Duration = Duration::from_secs(1);
/// Runs that may fail to make a segment before its request gets an error instead of another run.
pub const ATTEMPTS: u32 = 2;

/// The request, as the rendition sees it.
#[derive(Clone, Copy, Debug)]
pub struct Asking {
    pub n: u32,
    /// The segment is made and held.
    pub ready: bool,
    /// No later request of this rendition came after it. An older one never starts a run.
    pub newest: bool,
    /// Runs that ended or moved past the segment without a segment fit to serve.
    pub failures: u32,
}

/// The rendition's ffmpeg, if one runs.
#[derive(Clone, Copy, Debug)]
pub struct Running {
    /// The segment it was started for.
    pub first: u32,
    /// The segment it collects now, or `first` before it wrote any.
    pub next: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Serve,
    /// Ask again shortly: the segment is coming, or another request decides.
    Wait,
    /// Stop the run, if any, and start one at the segment.
    Start,
    /// The segment can't be made.
    Fail,
}

/// What a request gets. `run` is the rendition's live ffmpeg, `since_start` how long ago the
/// rendition last started one.
pub fn decide(asking: Asking, run: Option<Running>, since_start: Option<Duration>) -> Step {
    if asking.ready {
        return Step::Serve;
    }
    if asking.failures >= ATTEMPTS {
        return Step::Fail;
    }
    if let Some(run) = run
        && run.first <= asking.n
        && run.next <= asking.n
        && asking.n <= run.next + NEAR
    {
        return Step::Wait;
    }
    if !asking.newest || since_start.is_some_and(|since| since < BETWEEN_STARTS) {
        return Step::Wait;
    }
    Step::Start
}

/// What a request for the init segment gets. Any run writes it first, so it waits for a live run
/// and otherwise starts one where the player is.
pub fn decide_init(ready: bool, running: bool, failures: u32, since_start: Option<Duration>) -> Step {
    if ready {
        Step::Serve
    } else if running {
        Step::Wait
    } else if failures >= ATTEMPTS {
        Step::Fail
    } else if since_start.is_some_and(|since| since < BETWEEN_STARTS) {
        Step::Wait
    } else {
        Step::Start
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asking(n: u32) -> Asking {
        Asking { n, ready: false, newest: true, failures: 0 }
    }

    const LONG_AGO: Option<Duration> = Some(Duration::from_secs(60));

    #[test]
    fn a_segment_made_is_served_whatever_else_holds() {
        let ready = Asking { ready: true, newest: false, failures: ATTEMPTS, ..asking(9) };
        assert_eq!(decide(ready, None, Some(Duration::ZERO)), Step::Serve);
    }

    #[test]
    fn the_first_request_starts_a_run_and_a_segment_the_run_nears_is_waited_for() {
        assert_eq!(decide(asking(0), None, None), Step::Start);
        let run = Running { first: 750, next: 752 };
        assert_eq!(decide(asking(752), Some(run), LONG_AGO), Step::Wait, "being collected");
        assert_eq!(decide(asking(755), Some(run), LONG_AGO), Step::Wait, "three past it");
        assert_eq!(decide(asking(756), Some(run), LONG_AGO), Step::Start, "too far ahead to wait for");
    }

    #[test]
    fn a_seek_back_behind_the_run_starts_another() {
        let run = Running { first: 750, next: 760 };
        assert_eq!(decide(asking(751), Some(run), LONG_AGO), Step::Start, "passed and no longer held");
        assert_eq!(decide(asking(10), Some(run), LONG_AGO), Step::Start, "before the run began");
    }

    #[test]
    fn only_the_newest_request_starts_a_run_and_at_most_one_a_second() {
        let older = Asking { newest: false, ..asking(400) };
        assert_eq!(decide(older, Some(Running { first: 0, next: 5 }), LONG_AGO), Step::Wait);
        let just = Some(BETWEEN_STARTS - Duration::from_millis(1));
        assert_eq!(decide(asking(400), Some(Running { first: 300, next: 301 }), just), Step::Wait);
        assert_eq!(decide(asking(400), Some(Running { first: 300, next: 301 }), Some(BETWEEN_STARTS)), Step::Start);
    }

    #[test]
    fn a_segment_two_runs_failed_to_make_is_an_error_not_a_third_run() {
        let failed = Asking { failures: ATTEMPTS, ..asking(12) };
        assert_eq!(decide(failed, None, LONG_AGO), Step::Fail);
        let once = Asking { failures: ATTEMPTS - 1, ..asking(12) };
        assert_eq!(decide(once, None, LONG_AGO), Step::Start, "one more try");
    }

    #[test]
    fn the_init_waits_for_a_live_run_and_otherwise_starts_one() {
        assert_eq!(decide_init(true, false, ATTEMPTS, None), Step::Serve);
        assert_eq!(decide_init(false, true, 0, LONG_AGO), Step::Wait);
        assert_eq!(decide_init(false, false, 0, None), Step::Start);
        assert_eq!(decide_init(false, false, 0, Some(Duration::ZERO)), Step::Wait, "one start a second");
        assert_eq!(decide_init(false, false, ATTEMPTS, LONG_AGO), Step::Fail);
    }
}
