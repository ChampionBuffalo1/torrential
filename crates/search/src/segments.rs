//! Where an episode's or a film's recap, intro and credits are, from IntroDB, so a player can skip
//! them. A request carries the IMDb ID and the episode: nothing about the person or the file.

use std::time::Duration;

use serde::Deserialize;
use tokio::time::Instant;
use torrential_core::Error;
use torrential_core::catalog::VideoRef;
use url::Url;

use crate::http::{BROWSER, Http, endpoint};

pub const INTRODB: &str = "https://api.introdb.app/";
/// The player asks once the video plays, and a skip is no use once the intro has passed.
const WITHIN: Duration = Duration::from_secs(3);
const LARGEST_REPLY: usize = 64 << 10;
/// IntroDB answers 1 for a single submission, so this drops little.
const CONFIDENCE_FLOOR: f32 = 0.5;
const SHORTEST: f64 = 3.0;

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Segments {
    pub recap: Option<Span>,
    pub intro: Option<Span>,
    pub credits: Option<Span>,
}

impl Segments {
    pub fn is_empty(&self) -> bool {
        self.recap.is_none() && self.intro.is_none() && self.credits.is_none()
    }
}

/// Seconds from the start of the cut IntroDB's submitters watched.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Span {
    pub start: f64,
    pub end: f64,
    pub confidence: f32,
    pub submissions: u32,
}

pub struct IntroDb {
    http: Http,
    base: Url,
}

#[derive(Deserialize)]
struct Reply {
    recap: Option<Submitted>,
    intro: Option<Submitted>,
    outro: Option<Submitted>,
}

#[derive(Deserialize)]
struct Submitted {
    start_sec: f64,
    end_sec: f64,
    confidence: f32,
    submission_count: u32,
}

impl Submitted {
    fn trusted(self) -> Option<Span> {
        let long_enough = self.end_sec - self.start_sec >= SHORTEST;
        (self.start_sec >= 0.0 && long_enough && self.confidence >= CONFIDENCE_FLOOR).then_some(Span {
            start: self.start_sec,
            end: self.end_sec,
            confidence: self.confidence,
            submissions: self.submission_count,
        })
    }
}

impl IntroDb {
    /// Fails with `usage` when `base` is not a URL.
    pub fn new(base: &str) -> Result<IntroDb, Error> {
        let http = Http::named(BROWSER).map_err(|e| Error::internal(format!("cannot build the HTTP client: {e}")))?;
        Ok(IntroDb { http, base: endpoint(base, "introdb")? })
    }

    /// `None` when IntroDB did not answer in time or sent something unreadable.
    pub async fn segments(&self, video: &VideoRef) -> Option<Segments> {
        let mut url = self.base.join("segments").ok()?;
        {
            let mut query = url.query_pairs_mut();
            query.append_pair("imdb_id", video.title.as_str());
            match video.episode {
                Some(episode) => {
                    query.append_pair("season", &episode.season.to_string());
                    query.append_pair("episode", &episode.episode.to_string());
                }
                None => {
                    query.append_pair("is_movie", "true");
                }
            }
        }
        let body = self.http.get(&url, LARGEST_REPLY, Instant::now() + WITHIN).await.ok()?;
        let reply: Reply = serde_json::from_slice(&body).ok()?;
        Some(Segments {
            recap: reply.recap.and_then(Submitted::trusted),
            intro: reply.intro.and_then(Submitted::trusted),
            credits: reply.outro.and_then(Submitted::trusted),
        })
    }
}
