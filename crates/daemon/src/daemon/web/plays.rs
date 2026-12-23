//! `GET /api/admin/plays` and `POST /api/admin/plays/delete`: the play log, newest first, for the
//! admin page's What was played.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use torrential_core::{Error, ErrorCode};

use super::super::accounts::UserId;
use super::super::ctx::Ctx;
use super::super::http::Request;
use super::super::titles::play_log::{Asked, Cursor, End, FailedWhy, Page, Play, What};
use super::live::PlayedTitle;
use super::{number, value};

/// Plays a page holds unless `limit` says.
const PAGE: usize = 25;
/// The most plays `limit` can ask for.
const MOST: usize = 100;
const DAY: i64 = 86_400;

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

/// The body of `POST /api/admin/plays/delete`.
#[derive(Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(super) struct DeletePlay {
    /// The `id` of a `PlayRow`.
    id: String,
}

/// `GET /api/admin/plays`.
pub(super) async fn plays(ctx: &Ctx, request: &Request) -> Result<Value, Error> {
    let now = torrential_core::time::now();
    let asked = asked(request, now)?;
    let page = ctx.titles.play_log.page(&asked).await?;
    let people: HashMap<UserId, String> =
        ctx.accounts.users(now)?.into_iter().map(|(user, _)| (user.id, user.name)).collect();
    value(page_reply(page, &people))
}

/// `POST /api/admin/plays/delete`: deletes one entry of the play log.
pub(super) async fn delete(ctx: &Ctx, request: DeletePlay) -> Result<Value, Error> {
    let id = request.id.parse().map_err(|_| Error::new(ErrorCode::Usage, "the id is not one of a play"))?;
    ctx.titles.play_log.delete(id).await?;
    Ok(serde_json::json!({}))
}

fn asked(request: &Request, now: i64) -> Result<Asked, Error> {
    let offset = number::<i64>(request, "offset")?.unwrap_or(0);
    if offset.abs() > 18 * 60 {
        return Err(Error::new(ErrorCode::Usage, format!("offset={offset} is not minutes from UTC")));
    }
    let shift = offset * 60;
    let from = from_range(request.param("range").as_deref(), now, shift)?;
    let q = request.param("q").map(|text| text.trim().to_string()).filter(|text| !text.is_empty());
    let limit = number::<usize>(request, "limit")?.unwrap_or(PAGE).clamp(1, MOST);
    let before = request.param("cursor").map(|text| decode_cursor(&text)).transpose()?;
    Ok(Asked { from, offset: shift, q, limit, before })
}

fn from_range(range: Option<&str>, now: i64, shift: i64) -> Result<i64, Error> {
    let today = (now + shift).div_euclid(DAY);
    let local_days = |days: i64| (today - (days - 1)) * DAY - shift;
    match range {
        Some("24h") => Ok(now - DAY),
        None | Some("7d") => Ok(local_days(7)),
        Some("30d") => Ok(local_days(30)),
        Some("90d") => Ok(local_days(90)),
        Some(other) => Err(Error::new(ErrorCode::Usage, format!("range={other} is not 24h, 7d, 30d or 90d"))),
    }
}

fn encode_cursor(cursor: Cursor) -> String {
    format!("{}.{}", cursor.started_at, cursor.id)
}

fn decode_cursor(text: &str) -> Result<Cursor, Error> {
    let bad = || {
        Error::new(ErrorCode::Usage, "the cursor is not one this engine gave").with_hint("start over without a cursor")
    };
    if text.len() > 64 {
        return Err(bad());
    }
    let (at, id) = text.split_once('.').ok_or_else(bad)?;
    let started_at = at.parse::<i64>().map_err(|_| bad())?;
    let id = id.parse::<i64>().map_err(|_| bad())?;
    if started_at < 0 || id <= 0 {
        return Err(bad());
    }
    Ok(Cursor { started_at, id })
}

fn page_reply(page: Page, people: &HashMap<UserId, String>) -> PlayPage {
    PlayPage {
        plays: page.plays.into_iter().map(|play| row(play, people)).collect(),
        next: page.next.map(encode_cursor),
        totals: page.totals.map(|totals| PlayTotals {
            plays: totals.plays,
            people: totals.people,
            days: totals.days.into_iter().map(|day| PlayDay { start: day.start, plays: day.plays }).collect(),
        }),
    }
}

fn row(play: Play, people: &HashMap<UserId, String>) -> PlayRow {
    let person = people.get(&play.user).cloned().unwrap_or_default();
    let what = match &play.what {
        What::Title(video) => PlayedTitle {
            title: Some(video.title.to_string()),
            name: play.name.clone().unwrap_or_else(|| video.to_string()),
            detail: play.detail.clone(),
        },
        What::Link(id) => PlayedTitle {
            title: None,
            name: play.name.clone().unwrap_or_else(|| id.to_hex()),
            detail: play.detail.clone(),
        },
        What::Incognito => PlayedTitle { title: None, name: "Private session".into(), detail: None },
    };
    let end = match play.ended {
        End::Finished => PlayEnd::Finished,
        End::Stopped | End::Open => PlayEnd::Stopped,
        End::Failed(why) => PlayEnd::Failed { why },
    };
    PlayRow {
        id: play.id.to_string(),
        person,
        what,
        screen: play.screen,
        started_at: play.started_at,
        watched: play.watched,
        position: play.position,
        duration: play.duration,
        stalls: play.stalls,
        end,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cursor_survives_a_round_trip_and_a_bad_one_is_refused() {
        let cursor = Cursor { started_at: 1_700_000_000, id: 42 };
        assert_eq!(decode_cursor(&encode_cursor(cursor)).unwrap(), cursor);
        for text in ["", "not-a-cursor", "1.2.3", "-1.2", "1.0", "x.2", "1.x"] {
            assert_eq!(decode_cursor(text).unwrap_err().code, ErrorCode::Usage, "{text}");
        }
    }

    #[test]
    fn the_range_starts_at_local_midnights_except_the_last_24_hours() {
        let now = 1_796_760_000;
        let new_york = -300 * 60;
        assert_eq!(from_range(Some("24h"), now, new_york).unwrap(), now - DAY);
        let start_7d = from_range(Some("7d"), now, new_york).unwrap();
        assert_eq!((now - start_7d) / 3600, 6 * 24 + 15);
        assert_eq!(from_range(Some("bad"), now, new_york).unwrap_err().code, ErrorCode::Usage);
        assert_eq!(from_range(None, now, 0).unwrap(), from_range(Some("7d"), now, 0).unwrap());
    }
}
