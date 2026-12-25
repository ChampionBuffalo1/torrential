//! Which sources failed to play which videos. A source is passed over for a video it failed for
//! some hours, and altogether once it was too slow for several while others played.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use torrential_core::metrics::{self, SourceFailure};
use torrential_core::{Error, ReleaseId, Skip, VideoRef};

use super::super::shelf::Shelf;
use crate::log::log;

/// How long a source is passed over for a video it failed, in seconds.
const SKIPPED_FOR: i64 = 6 * 60 * 60;
/// How long a failure counts towards a block, in seconds.
const COUNTED_FOR: i64 = 7 * 24 * 60 * 60;
/// Videos a source is too slow for before no play tries it unasked.
const BLOCKED: usize = 3;

#[derive(Clone, PartialEq, Debug)]
pub struct Failure {
    pub why: Skip,
    /// Another source played the video then, so the network was not at fault.
    pub counts: bool,
    /// Unix seconds.
    pub at: i64,
}

type Failures = HashMap<(ReleaseId, VideoRef), Failure>;

pub struct Health {
    shelf: Arc<Shelf>,
    /// A copy of what the shelf has, since every listing of a title's sources reads it.
    failures: Mutex<Failures>,
}

impl Health {
    pub fn open(shelf: Arc<Shelf>, now: i64) -> Self {
        let failures = shelf.failures(now - COUNTED_FOR).unwrap_or_else(|error| {
            log(&format!("cannot tell which sources failed before: {}", error.message));
            Vec::new()
        });
        Self { shelf, failures: Mutex::new(failures.into_iter().collect()) }
    }

    fn failures(&self) -> MutexGuard<'_, Failures> {
        self.failures.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn failed(&self, release: ReleaseId, video: &VideoRef, why: Skip, now: i64) {
        let mut failures = self.failures();
        failures.retain(|_, failure| now - failure.at < COUNTED_FOR);
        let key = (release, video.clone());
        let counts = failures.get(&key).is_some_and(|failure| failure.counts);
        let failure = Failure { why, counts, at: now };
        noted(self.shelf.set_failure(release, video, &failure));
        failures.insert(key, failure);
        metrics::source_failure(SourceFailure::Failed);
    }

    /// Another source played `video` where `release` was too slow.
    pub fn counts(&self, release: ReleaseId, video: &VideoRef, now: i64) {
        let mut failures = self.failures();
        let Some(failure) = failures.get_mut(&(release, video.clone())) else { return };
        if failure.counts || !slow(&failure.why) {
            return;
        }
        failure.counts = true;
        noted(self.shelf.set_failure(release, video, failure));
        metrics::source_failure(SourceFailure::Counted);
        if counted(&failures, release, now) == BLOCKED {
            metrics::source_failure(SourceFailure::Blocked);
        }
    }

    /// `release` plays `video`, and its peers are not slow if any of it `arrived` just now.
    pub fn plays(&self, release: ReleaseId, video: &VideoRef, arrived: bool) {
        let mut failures = self.failures();
        let before = failures.len();
        failures.retain(|(id, of), failure| {
            let stays = *id != release || (of != video && !(arrived && slow(&failure.why)));
            if !stays {
                noted(self.shelf.forget_failure(*id, of));
            }
            stays
        });
        if failures.len() < before {
            metrics::source_failure(SourceFailure::Cleared);
        }
    }

    /// Why `release` is passed over for `video`.
    pub fn why(&self, release: ReleaseId, video: &VideoRef, now: i64) -> Option<Skip> {
        let failures = self.failures();
        let failure = failures.get(&(release, video.clone()))?;
        (now - failure.at < SKIPPED_FOR).then(|| failure.why.clone())
    }

    /// Whether the peers of `release` were too slow for any video lately, with none sent since.
    pub fn struck(&self, release: ReleaseId, now: i64) -> bool {
        self.failures()
            .iter()
            .any(|((id, _), failure)| *id == release && slow(&failure.why) && now - failure.at < SKIPPED_FOR)
    }

    pub fn blocked(&self, release: ReleaseId, now: i64) -> bool {
        counted(&self.failures(), release, now) >= BLOCKED
    }
}

fn counted(failures: &Failures, release: ReleaseId, now: i64) -> usize {
    let counts = |failure: &Failure| failure.counts && now - failure.at < COUNTED_FOR;
    failures.iter().filter(|((id, _), failure)| *id == release && counts(failure)).count()
}

/// Whether a source failed for its peers, not for what it holds.
pub fn slow(why: &Skip) -> bool {
    matches!(why, Skip::NoFileList { .. } | Skip::NoData { .. } | Skip::Stalled)
}

fn noted(done: Result<(), Error>) {
    if let Err(error) = done {
        log(&format!("cannot keep which sources failed: {}", error.message));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use torrential_core::TorrentId;

    #[test]
    fn a_source_is_passed_over_for_hours_and_blocked_after_three_nights_until_it_sends_again() {
        const DAY: i64 = 24 * 60 * 60;
        let dir = tempfile::tempdir().unwrap();
        let db = crate::daemon::db::connect(&dir.path().join("state.db")).unwrap();
        let shelf = Arc::new(Shelf::open(&db).unwrap());
        let health = Health::open(shelf.clone(), 0);
        let release = ReleaseId::Torrent(TorrentId::from_bytes([1; 20]));
        let video = |n: u32| -> VideoRef { format!("tt9999901:1:{n}").parse().unwrap() };
        let slow = Skip::NoData { waited_s: 20 };

        health.failed(release, &video(9), Skip::NoVideo, 0);
        health.counts(release, &video(9), 0);
        for night in 0..3 {
            let (at, episode) = (i64::from(night) * DAY, video(night));
            assert!(!health.blocked(release, at), "night {night}");
            health.failed(release, &episode, slow.clone(), at);
            health.counts(release, &episode, at);
            assert!(health.struck(release, at + SKIPPED_FOR - 1) && !health.struck(release, at + SKIPPED_FOR));
            assert_eq!(health.why(release, &episode, at + SKIPPED_FOR - 1), Some(slow.clone()));
            assert_eq!(health.why(release, &episode, at + SKIPPED_FOR), None);
        }
        let now = 2 * DAY;
        let health = Health::open(shelf.clone(), now);
        assert!(health.blocked(release, now), "a restart forgets nothing");
        assert!(!health.blocked(release, 7 * DAY), "the first night is a week ago");

        health.plays(release, &video(5), false);
        assert!(health.blocked(release, now), "that one was here already");
        health.plays(release, &video(5), true);
        assert!(!health.blocked(release, now) && !Health::open(shelf, now).blocked(release, now));
        assert_eq!(health.why(release, &video(9), 1), Some(Skip::NoVideo), "it still lacks this one");
    }

    #[test]
    fn a_failure_counts_only_once_another_source_played() {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::daemon::db::connect(&dir.path().join("state.db")).unwrap();
        let health = Health::open(Arc::new(Shelf::open(&db).unwrap()), 0);
        let release = ReleaseId::Torrent(TorrentId::from_bytes([1; 20]));
        for n in 1..=4 {
            health.failed(release, &format!("tt9999901:1:{n}").parse().unwrap(), Skip::Stalled, 0);
        }
        assert!(health.struck(release, 0) && !health.blocked(release, 0), "the network may have been down");
    }
}
