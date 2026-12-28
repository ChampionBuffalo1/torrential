//! `GET /api/subtitles/sync`: where the lines of a subtitle belong, by the speech in the video.

use serde::Serialize;
use serde_json::Value;
use torrential_core::metrics::SubtitleSyncState;
use torrential_core::{Error, ErrorCode};

use super::super::ctx::Ctx;
use super::super::http::Request;
use super::super::media::{self, sync::Subtitle};
use super::{file_of, number, value};

/// `GET /api/subtitles/sync`: what is known of a subtitle at the viewer's place, hearing the
/// sound on disk as needed. `synced` says that the player has a timing that was found for this subtitle.
pub(super) async fn find(ctx: &Ctx, request: &Request) -> Result<Value, Error> {
    let (id, file) = file_of(request)?;
    let at =
        number::<f64>(request, "at")?.ok_or_else(|| Error::new(ErrorCode::Usage, "the request has no at parameter"))?;
    if !at.is_finite() || at < 0.0 {
        return Err(Error::new(ErrorCode::Usage, format!("at={at} is not a place in the video")));
    }
    let audio = number::<u32>(request, "audio")?;
    let synced = request.param("synced").is_some();
    let online = request.param("online");
    let track = number::<u32>(request, "track")?;
    let subtitle = match (online, track) {
        (Some(online), None) => Subtitle::Online(online),
        (None, Some(track)) => Subtitle::Track(track),
        (Some(_), Some(_)) => {
            return Err(Error::new(ErrorCode::Usage, "give either online or track, not both"));
        }
        (None, None) => {
            return Err(Error::new(ErrorCode::Usage, "give online or track, naming the subtitle"));
        }
    };
    let look = media::sync::look(ctx, id, file, audio, subtitle, at, synced).await?;
    let state = match look.state {
        SubtitleSyncState::Synced => State::Synced,
        SubtitleSyncState::Listening => State::Listening,
        SubtitleSyncState::Waiting => State::Waiting,
        SubtitleSyncState::Unsure => State::Unsure,
        SubtitleSyncState::NoMatch => State::NoMatch,
        SubtitleSyncState::Unreadable => State::Unreadable,
    };
    let parts = look
        .parts
        .into_iter()
        .map(|part| Part { from: part.from, to: part.to, shift: part.shift, speed: part.speed })
        .collect();
    value(Sync {
        state,
        parts,
        heard_from: look.heard_from,
        heard_to: look.heard_to,
        more: look.more,
        again: if look.more { 2 } else { 15 },
    })
}

/// What `GET /api/subtitles/sync` answers.
#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "SubtitleSync"))]
pub(super) struct Sync {
    /// What is happening at the viewer's place. `parts` apply in every state.
    state: State,
    /// Stretches around the viewer whose timing is sure, in order.
    parts: Vec<Part>,
    /// The unbroken stretch heard around the viewer, in video seconds. Both are the viewer's place when nothing was
    /// heard there.
    heard_from: f64,
    heard_to: f64,
    /// Asking again at once can tell more.
    more: bool,
    /// Seconds until asking again is worth it.
    again: u32,
}

/// What is happening at the viewer's place.
#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "SubtitleSyncState"))]
#[serde(rename_all = "lowercase")]
pub(super) enum State {
    /// The timing at the viewer's place is sure.
    Synced,
    /// Sound on disk is still to be heard.
    Listening,
    /// More of the video, or the subtitle file, has to arrive.
    Waiting,
    /// All it may listen to was heard, and it is not sure here.
    Unsure,
    /// Ten minutes were heard and no line was ever sure.
    NoMatch,
    /// The video has no sound it can hear.
    Unreadable,
}

/// Between `from` and `to` in the video, a line written at `t` shows at `t * speed + shift`.
#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "SubtitlePart"))]
pub(super) struct Part {
    from: f64,
    to: f64,
    shift: f64,
    speed: f64,
}
