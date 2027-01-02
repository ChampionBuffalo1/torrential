//! `GET /api/subtitles/sync`: where the lines of a subtitle belong, by the speech in the video.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use torrential_core::metrics::{SubtitleSyncCorrection, SubtitleSyncState};
use torrential_core::{Error, ErrorCode};

use super::super::ctx::Ctx;
use super::super::http::Request;
use super::super::media::{self, sync::Subtitle};
use super::{file_of, number, required, value};

/// `GET /api/subtitles/sync`: what is known of a subtitle at the viewer's place, hearing the
/// sound on disk as needed. `synced` says that the player has a timing that was found for this subtitle.
/// The subtitle is named by `online`, `track` or `stream`.
pub(super) async fn find(ctx: &Ctx, request: &Request) -> Result<Value, Error> {
    let (id, file) = file_of(request)?;
    let at = place(request)?;
    let audio = number::<u32>(request, "audio")?;
    let synced = request.param("synced").is_some();
    let online = request.param("online");
    let track = number::<u32>(request, "track")?;
    let stream = number::<u32>(request, "stream")?;
    let subtitle = match (online, track, stream) {
        (Some(online), None, None) => Subtitle::Online(online),
        (None, Some(track), None) => Subtitle::Track(track),
        (None, None, Some(stream)) => Subtitle::Embedded(stream),
        (None, None, None) => {
            return Err(Error::new(ErrorCode::Usage, "give online, track or stream, naming the subtitle"));
        }
        _ => {
            return Err(Error::new(ErrorCode::Usage, "give only one of online, track and stream"));
        }
    };
    let look = media::sync::look(ctx, id, file, audio, subtitle, at, synced).await?;
    let state = match look.state {
        SubtitleSyncState::Synced => State::Synced,
        SubtitleSyncState::Nearby => State::Nearby,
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
        drifts: look.drifts,
    })
}

fn place(request: &Request) -> Result<f64, Error> {
    let at =
        number::<f64>(request, "at")?.ok_or_else(|| Error::new(ErrorCode::Usage, "the request has no at parameter"))?;
    if !at.is_finite() || at < 0.0 {
        return Err(Error::new(ErrorCode::Usage, format!("at={at} is not a place in the video")));
    }
    Ok(at)
}

/// `GET /api/subtitles/sync/better`: the first of the online subtitles `among`, their IDs with commas between them,
/// that fits the speech heard around the viewer with one steady timing.
pub(super) async fn better(ctx: &Ctx, request: &Request) -> Result<Value, Error> {
    let (id, file) = file_of(request)?;
    let at = place(request)?;
    let audio = number::<u32>(request, "audio")?;
    let among: Vec<String> = required(request, "among")?.split(',').map(str::to_owned).collect();
    value(Better { subtitle: media::sync::better(ctx, id, file, audio, &among, at).await? })
}

/// What `GET /api/subtitles/sync/better` answers.
#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "BetterSubtitle"))]
pub(super) struct Better {
    /// Its ID, or null when none of them is known to fit.
    subtitle: Option<String>,
}

/// What `GET /api/subtitles/sync` answers.
#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "SubtitleSync"))]
pub(super) struct Sync {
    /// What is happening at the viewer's place. `parts` apply in every state.
    state: State,
    /// Stretches around the viewer whose timing is sure, in order. When nearby, the closest comes once more at
    /// the end, stretched to the viewer's place.
    parts: Vec<Part>,
    /// The unbroken stretch heard around the viewer, in video seconds. Both are the viewer's place when nothing was
    /// heard there.
    heard_from: f64,
    heard_to: f64,
    /// Asking again at once can tell more.
    more: bool,
    /// Whether the timing keeps changing, so that `parts` hold only inside their own range. Null when too little was
    /// heard to tell.
    drifts: Option<bool>,
}

/// What is happening at the viewer's place.
#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "SubtitleSyncState"))]
#[serde(rename_all = "lowercase")]
pub(super) enum State {
    /// The timing at the viewer's place is sure.
    Synced,
    /// Not sure at the viewer's place. The closest sure timing is given.
    Nearby,
    /// Sound on disk is still to be heard.
    Listening,
    /// More of the video, or the subtitle file, has to arrive.
    Waiting,
    /// All it may listen to was heard, and it is not sure here.
    Unsure,
    /// Ten minutes were heard and no line was ever sure. A subtitle inside the video also has almost no lines there.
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

/// What `POST /api/subtitles/sync/corrected` takes.
#[derive(Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "SubtitleSyncCorrected"))]
pub(super) struct Corrected {
    how: Correction,
}

/// How a viewer changed a timing they were given.
#[derive(Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "SubtitleSyncCorrection"))]
#[serde(rename_all = "lowercase")]
pub(super) enum Correction {
    Undo,
    Reset,
    Shift,
}

/// `POST /api/subtitles/sync/corrected`: a viewer changed a timing Auto sync found.
pub(super) fn corrected(request: Corrected) -> Result<Value, Error> {
    let how = match request.how {
        Correction::Undo => SubtitleSyncCorrection::Undo,
        Correction::Reset => SubtitleSyncCorrection::Reset,
        Correction::Shift => SubtitleSyncCorrection::Shift,
    };
    torrential_core::metrics::subtitle_sync_corrected(how);
    Ok(serde_json::json!({}))
}
