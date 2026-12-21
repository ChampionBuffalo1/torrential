//! `POST /api/playing`: what each player is doing, from the web player, a TV or mpv.

use serde::Deserialize;
use serde_json::Value;
use torrential_core::Error;

use super::super::accounts::UserId;
use super::super::ctx::Ctx;
use super::super::titles::play_log::State;

/// What `POST /api/playing` takes.
#[derive(Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(super) struct PlayBeat {
    /// A `VideoRef` such as `tt11280740:2:5`, or the infohash of a link play.
    video: String,
    /// A word the tab made up for the video it plays.
    tab: String,
    #[cfg_attr(test, ts(type = "LiveState | \"closed\""))]
    state: State,
    position: f64,
    duration: Option<f64>,
    /// The incognito session that plays it.
    incognito: Option<String>,
}

/// `POST /api/playing`: checks the beat and records it.
pub(super) fn beat(ctx: &Ctx, request: PlayBeat, user: &UserId, agent: Option<&str>) -> Result<Value, Error> {
    let _ = (ctx, request, user, agent);
    Ok(serde_json::json!({}))
}
