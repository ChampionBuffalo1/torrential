//! `GET /api/segments`: where a film's or an episode's recap, intro and credits are, for the player
//! to skip them. Apart from `title/play`, so a slow IntroDB never delays the start.

use serde::Serialize;
use serde_json::Value;
use torrential_core::catalog::VideoRef;
use torrential_core::{Error, ErrorCode};
use torrential_search::segments::Span;

use super::super::ctx::Ctx;
use super::super::http::Request;
use super::required;

pub async fn find(ctx: &Ctx, request: &Request) -> Result<Value, Error> {
    let video: VideoRef = required(request, "video")?.parse()?;
    let found = ctx.web.segments.find(&video).await.ok_or_else(|| {
        Error::new(ErrorCode::FetchFailed, "IntroDB did not answer").with_hint("the player asks again in a moment")
    })?;
    super::value(Segments { recap: found.recap.map(of), intro: found.intro.map(of), credits: found.credits.map(of) })
}

fn of(span: Span) -> Segment {
    Segment { start: span.start, end: span.end }
}

/// What `GET /api/segments` answers. Times are for one cut of the video, which a file may not be.
#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "Segments"))]
pub(super) struct Segments {
    recap: Option<Segment>,
    intro: Option<Segment>,
    credits: Option<Segment>,
}

/// Seconds from the start.
#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "Segment"))]
pub(super) struct Segment {
    start: f64,
    end: f64,
}
