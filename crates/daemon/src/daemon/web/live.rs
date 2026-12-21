//! `GET /api/admin/live`: every stream playing now, for the admin page's Playing now section.

use serde::Serialize;
use serde_json::Value;
use torrential_core::Error;

use super::super::ctx::Ctx;
use super::value;

#[derive(Serialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(super) enum LiveState {
    Playing,
    Buffering,
    Paused,
}

/// `title` is the catalog ID its art is under, or null for a link play. `detail` is "S2E5 · Name",
/// or the year of a film.
#[derive(Serialize, Clone, PartialEq, Debug)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(super) struct PlayedTitle {
    title: Option<String>,
    name: String,
    detail: Option<String>,
}

/// One stream playing now.
#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(super) struct LiveStream {
    id: String,
    /// Null in incognito, and so are `what` and `screen`.
    person: Option<String>,
    what: Option<PlayedTitle>,
    state: LiveState,
    /// When it entered `state`.
    since: i64,
    position: f64,
    /// Null until the player knows.
    duration: Option<f64>,
    screen: Option<String>,
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(super) struct LiveStreams {
    streams: Vec<LiveStream>,
}

/// `GET /api/admin/live`.
pub(super) fn live(ctx: &Ctx) -> Result<Value, Error> {
    let _ = ctx;
    value(LiveStreams { streams: Vec::new() })
}
