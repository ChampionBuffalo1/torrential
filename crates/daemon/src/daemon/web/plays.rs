//! `GET /api/admin/plays`: the play log, newest first, for the admin page's What was played.

use serde::Serialize;
use serde_json::Value;
use torrential_core::Error;

use super::super::ctx::Ctx;
use super::super::http::Request;
use super::super::titles::play_log::FailedWhy;
use super::live::PlayedTitle;
use super::value;

/// How a play ended.
#[derive(Serialize)]
#[serde(tag = "how", rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(super) enum PlayEnd {
    Finished,
    Stopped,
    Failed { why: FailedWhy },
}

/// One play from the log.
#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(super) struct PlayRow {
    id: String,
    person: String,
    what: PlayedTitle,
    screen: Option<String>,
    started_at: i64,
    watched: f64,
    position: f64,
    duration: Option<f64>,
    /// How many times it stopped to buffer after it started.
    stalls: u32,
    end: PlayEnd,
}

/// One local day with its plays.
#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(super) struct PlayDay {
    start: i64,
    plays: u32,
}

/// Totals over the range, on the first page only.
#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(super) struct PlayTotals {
    plays: u32,
    people: u32,
    #[cfg_attr(test, ts(inline))]
    days: Vec<PlayDay>,
}

/// One page of the play log.
#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(super) struct PlayPage {
    plays: Vec<PlayRow>,
    /// Pass back as `cursor` for the next page. Null at the end. Opaque.
    next: Option<String>,
    #[cfg_attr(test, ts(inline))]
    totals: Option<PlayTotals>,
}

/// `GET /api/admin/plays`.
pub(super) fn plays(ctx: &Ctx, request: &Request) -> Result<Value, Error> {
    let _ = (ctx, request);
    value(PlayPage { plays: Vec::new(), next: None, totals: None })
}
