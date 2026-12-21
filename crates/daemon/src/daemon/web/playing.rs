//! `POST /api/playing`: what each player is doing, from the web player, a TV or mpv.

use serde::Deserialize;
use serde_json::Value;
use torrential_core::Error;
use torrential_core::ErrorCode;
use torrential_core::VideoRef;
use torrential_core::id::parse_full_infohash;
use torrential_core::metrics::{self, PlayBeatOutcome};

use super::super::accounts::{UserId, screen as screen_name};
use super::super::ctx::Ctx;
use super::super::titles::play_log::{Heard, State, What};
use super::super::titles::watching::Screen;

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

/// A beat once its fields are checked.
#[derive(Debug)]
struct Checked {
    tab: String,
    heard: Heard,
}

/// Checks a beat's fields at the boundary, and names the reason and error when one is wrong.
fn checked(request: PlayBeat) -> Result<Checked, (PlayBeatOutcome, Error)> {
    let PlayBeat { video, tab, state, position, duration, incognito } = request;
    if !position.is_finite() || position < 0.0 {
        let error = Error::new(ErrorCode::Usage, format!("position {position} is not a time in a video"));
        return Err((PlayBeatOutcome::BadPosition, error));
    }
    if let Some(duration) = duration
        && (!duration.is_finite() || duration < 0.0)
    {
        let error = Error::new(ErrorCode::Usage, format!("duration {duration} is not the length of a video"));
        return Err((PlayBeatOutcome::BadPosition, error));
    }
    if tab.len() > 64 {
        let error = Error::new(ErrorCode::Usage, format!("the tab name is {} bytes, more than 64", tab.len()));
        return Err((PlayBeatOutcome::BadTab, error));
    }
    let what = if let Ok(video) = video.parse::<VideoRef>() {
        What::Title(video)
    } else if let Some(hash) = parse_full_infohash(&video) {
        What::Link(hash.id())
    } else {
        let error = Error::new(
            ErrorCode::InvalidRef,
            format!("{video:?} is neither a film or episode nor a torrent's infohash"),
        )
        .with_hint("use a title ID such as tt0063350, tt0903747:3:5, or an infohash");
        return Err((PlayBeatOutcome::BadVideo, error));
    };
    let what = if incognito.is_some() { What::Incognito } else { what };
    Ok(Checked { tab, heard: Heard { what, state, position, duration } })
}

/// `POST /api/playing`: checks the beat and records it.
pub(super) fn beat(ctx: &Ctx, request: PlayBeat, user: &UserId, agent: Option<&str>) -> Result<Value, Error> {
    let Checked { tab, heard } = match checked(request) {
        Ok(checked) => checked,
        Err((outcome, error)) => {
            metrics::play_beat(outcome);
            return Err(error);
        }
    };
    let name = agent.and_then(screen_name);
    ctx.titles.play_log.hear(user, &Screen::Tab(tab), name.as_deref(), heard);
    metrics::play_beat(PlayBeatOutcome::Ok);
    Ok(serde_json::json!({}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn beat(video: &str, tab: &str, position: f64, duration: Option<f64>) -> PlayBeat {
        PlayBeat { video: video.into(), tab: tab.into(), state: State::Playing, position, duration, incognito: None }
    }

    #[test]
    fn a_beat_refuses_a_bad_position_tab_or_video() {
        assert_eq!(checked(beat("tt0063350", "a1", -1.0, None)).unwrap_err().0, PlayBeatOutcome::BadPosition);
        assert_eq!(checked(beat("tt0063350", "a1", f64::NAN, None)).unwrap_err().0, PlayBeatOutcome::BadPosition);
        assert_eq!(
            checked(beat("tt0063350", "a1", 1.0, Some(f64::INFINITY))).unwrap_err().0,
            PlayBeatOutcome::BadPosition
        );
        assert_eq!(checked(beat("tt0063350", &"a".repeat(65), 0.0, None)).unwrap_err().0, PlayBeatOutcome::BadTab);
        assert_eq!(checked(beat("not-a-video", "a1", 0.0, None)).unwrap_err().0, PlayBeatOutcome::BadVideo);
    }

    #[test]
    fn a_beat_names_a_film_episode_or_link() {
        assert_eq!(
            checked(beat("tt0063350", "a1", 0.0, None)).unwrap().heard.what,
            What::Title("tt0063350".parse().unwrap())
        );
        assert_eq!(
            checked(beat(&"ab".repeat(20), "a1", 0.0, None)).unwrap().heard.what,
            What::Link("ab".repeat(20).parse().unwrap())
        );
        let hidden = PlayBeat { incognito: Some("s1".into()), ..beat("tt0063350", "a1", 0.0, None) };
        assert_eq!(checked(hidden).unwrap().heard.what, What::Incognito);
    }
}
