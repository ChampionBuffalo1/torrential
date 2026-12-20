//! Where a film's or an episode's recap, intro and credits are, for the web player to skip them.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::time::Instant;
use torrential_core::catalog::VideoRef;
use torrential_core::metrics::{self, SegmentsCacheEvent};
use torrential_search::segments::{IntroDb, Segments, Span};

use crate::log::log;

use super::BoxFuture;
use super::media::Kept;

/// Videos whose segments are kept. Each is a few numbers.
const KEPT: usize = 512;
/// IntroDB changes as people submit, so an answer is asked for again after this long.
const FOUND_FOR: Duration = Duration::from_secs(24 * 60 * 60);
const NOTHING_FOR: Duration = Duration::from_secs(60 * 60);

pub trait SegmentPort: Send + Sync {
    /// `None` when no source answered, so asking again can do better.
    fn find<'a>(&'a self, video: &'a VideoRef) -> BoxFuture<'a, Option<Segments>>;
}

impl SegmentPort for IntroDb {
    fn find<'a>(&'a self, video: &'a VideoRef) -> BoxFuture<'a, Option<Segments>> {
        Box::pin(async move {
            IntroDb::segments(self, video)
                .await
                .inspect_err(|why| log(&format!("IntroDB had no answer for {video}: {why}")))
                .ok()
        })
    }
}

/// `segments: none`: nothing is asked for, and no video has segments.
pub struct Off;

impl SegmentPort for Off {
    fn find<'a>(&'a self, _: &'a VideoRef) -> BoxFuture<'a, Option<Segments>> {
        Box::pin(async { Some(Segments::default()) })
    }
}

/// Answers without the network: every video has a recap, a cold open, an intro, and credits that
/// end where the fake subtitles do.
#[derive(Clone, Default)]
pub struct Fake(Arc<Mutex<Vec<VideoRef>>>);

impl Fake {
    /// The videos asked about, in order.
    #[cfg(test)]
    pub fn asked(&self) -> Vec<VideoRef> {
        self.0.lock().unwrap().clone()
    }
}

impl SegmentPort for Fake {
    fn find<'a>(&'a self, video: &'a VideoRef) -> BoxFuture<'a, Option<Segments>> {
        self.0.lock().unwrap().push(video.clone());
        let span = |start, end| Some(Span { start, end, confidence: 1.0, submissions: 1 });
        Box::pin(async move {
            Some(Segments { recap: span(0.0, 30.0), intro: span(60.0, 120.0), credits: span(540.0, 600.0) })
        })
    }
}

/// A port's answers, kept a day, or an hour when it had nothing. No answer is not kept, and is `None`.
pub struct Cached(Arc<Store>);

struct Store {
    port: Arc<dyn SegmentPort>,
    kept: Mutex<Kept<VideoRef, (Instant, Segments)>>,
}

impl Cached {
    pub fn new(port: Arc<dyn SegmentPort>) -> Self {
        Self(Arc::new(Store { port, kept: Mutex::new(Kept::new(KEPT)) }))
    }

    pub async fn find(&self, video: &VideoRef) -> Option<Segments> {
        self.0.find(video).await
    }

    /// Asks for `video`'s segments in the background, so the player finds them kept when it asks.
    pub fn warm(&self, video: VideoRef) {
        let cache = self.0.clone();
        tokio::spawn(async move { cache.find(&video).await });
    }
}

impl Store {
    async fn find(&self, video: &VideoRef) -> Option<Segments> {
        let kept = self.kept.lock().expect("no holder panics").get(video);
        if let Some((until, segments)) = kept {
            if Instant::now() < until {
                metrics::segments_cache_event(SegmentsCacheEvent::Hit);
                return Some(segments);
            }
            metrics::segments_cache_event(SegmentsCacheEvent::Expired);
        } else {
            metrics::segments_cache_event(SegmentsCacheEvent::Miss);
        }
        let segments = self.port.find(video).await?;
        let keep = if segments.is_empty() { NOTHING_FOR } else { FOUND_FOR };
        self.kept.lock().expect("no holder panics").put(video.clone(), (Instant::now() + keep, segments));
        Some(segments)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    struct Counted(AtomicUsize, Option<Segments>);

    impl SegmentPort for Counted {
        fn find<'a>(&'a self, _: &'a VideoRef) -> BoxFuture<'a, Option<Segments>> {
            self.0.fetch_add(1, Ordering::Relaxed);
            Box::pin(async move { self.1 })
        }
    }

    fn episode() -> VideoRef {
        "tt0903747:1:1".parse().unwrap()
    }

    #[tokio::test(start_paused = true)]
    async fn segments_found_are_kept_a_day() {
        let found = Fake::default().find(&episode()).await;
        let port = Arc::new(Counted(AtomicUsize::new(0), found));
        let cached = Cached::new(port.clone());
        assert_eq!(cached.find(&episode()).await, found);
        tokio::time::advance(FOUND_FOR - Duration::from_secs(1)).await;
        assert_eq!(cached.find(&episode()).await, found);
        assert_eq!(port.0.load(Ordering::Relaxed), 1);
        tokio::time::advance(Duration::from_secs(1)).await;
        cached.find(&episode()).await;
        assert_eq!(port.0.load(Ordering::Relaxed), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn nothing_found_is_kept_an_hour_and_no_answer_not_at_all() {
        let empty = Arc::new(Counted(AtomicUsize::new(0), Some(Segments::default())));
        let cached = Cached::new(empty.clone());
        cached.find(&episode()).await;
        tokio::time::advance(NOTHING_FOR - Duration::from_secs(1)).await;
        cached.find(&episode()).await;
        tokio::time::advance(Duration::from_secs(1)).await;
        cached.find(&episode()).await;
        assert_eq!(empty.0.load(Ordering::Relaxed), 2);

        let down = Arc::new(Counted(AtomicUsize::new(0), None));
        let cached = Cached::new(down.clone());
        assert_eq!(cached.find(&episode()).await, None);
        assert_eq!(cached.find(&episode()).await, None);
        assert_eq!(down.0.load(Ordering::Relaxed), 2);
    }
}
