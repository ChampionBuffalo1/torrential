//! `GET /api/admin/live`: every stream playing now, for the admin page's Playing now section.

use std::collections::{HashMap, HashSet};

use serde::Serialize;
use serde_json::Value;
use torrential_core::{Error, TitleDetails, TorrentId, VideoRef};

use super::super::accounts::UserId;
use super::super::ctx::Ctx;
use super::super::owner::Command;
use super::super::titles::play_log::{State, Stream, What};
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
    pub(super) title: Option<String>,
    pub(super) name: String,
    pub(super) detail: Option<String>,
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
pub(super) async fn live(ctx: &Ctx) -> Result<Value, Error> {
    let now = torrential_core::time::now();
    let people: HashMap<UserId, String> =
        ctx.accounts.users(now)?.into_iter().map(|(user, _)| (user.id, user.name)).collect();
    let streams = ctx.titles.play_log.live();
    let titles: HashSet<_> = streams
        .iter()
        .filter_map(|stream| match &stream.what {
            Some(What::Title(video)) if !hidden(stream) => Some(video.title.clone()),
            _ => None,
        })
        .collect();
    let mut details = HashMap::new();
    for title in titles {
        if let Some(found) = ctx.titles.catalog.kept(&title).await {
            details.insert(title, found);
        }
    }
    let links: HashSet<TorrentId> = streams
        .iter()
        .filter_map(|stream| match &stream.what {
            Some(What::Link(id)) if !hidden(stream) => Some(*id),
            _ => None,
        })
        .collect();
    let jobs = if links.is_empty() {
        Vec::new()
    } else {
        ctx.owner.ask(|reply| Command::Status { refs: Vec::new(), reply }).await?
    };
    let job_names: HashMap<TorrentId, String> =
        jobs.into_iter().filter_map(|job| job.name.map(|name| (job.id, name))).collect();
    let mut rows: Vec<LiveStream> =
        streams.into_iter().filter_map(|stream| row(stream, &people, &details, &job_names)).collect();
    rows.sort_by(|a, b| priority(a.state).cmp(&priority(b.state)).then_with(|| b.since.cmp(&a.since)));
    value(LiveStreams { streams: rows })
}

fn hidden(stream: &Stream) -> bool {
    stream.user.is_none() || matches!(&stream.what, None | Some(What::Incognito))
}

fn row(
    stream: Stream,
    people: &HashMap<UserId, String>,
    details: &HashMap<torrential_core::TitleId, TitleDetails>,
    job_names: &HashMap<TorrentId, String>,
) -> Option<LiveStream> {
    let state = match stream.state {
        State::Playing => LiveState::Playing,
        State::Buffering => LiveState::Buffering,
        State::Paused => LiveState::Paused,
        State::Closed => return None,
    };
    let (person, what, screen) = if hidden(&stream) {
        (None, None, None)
    } else {
        let person = stream.user.as_ref().and_then(|user| people.get(user).cloned());
        let what = match &stream.what {
            Some(What::Title(video)) => Some(played_title(video, details.get(&video.title))),
            Some(What::Link(id)) => Some(PlayedTitle {
                title: None,
                name: job_names.get(id).cloned().unwrap_or_else(|| id.to_hex()),
                detail: None,
            }),
            _ => None,
        };
        (person, what, stream.screen)
    };
    Some(LiveStream {
        id: stream.id,
        person,
        what,
        state,
        since: stream.since,
        position: stream.position,
        duration: stream.duration,
        screen,
    })
}

fn priority(state: LiveState) -> u8 {
    match state {
        LiveState::Buffering => 0,
        LiveState::Playing => 1,
        LiveState::Paused => 2,
    }
}

fn played_title(video: &VideoRef, details: Option<&TitleDetails>) -> PlayedTitle {
    let episode_label =
        |episode: &torrential_core::catalog::Episode| format!("S{}E{}", episode.season, episode.episode);
    let (name, detail) = match details {
        Some(details) => {
            let detail = match video.episode {
                Some(episode) => {
                    let named = details
                        .seasons
                        .iter()
                        .flat_map(|season| &season.episodes)
                        .find(|info| info.episode == episode)
                        .and_then(|info| info.name.as_deref());
                    Some(match named {
                        Some(named) => format!("{} · {named}", episode_label(&episode)),
                        None => episode_label(&episode),
                    })
                }
                None => details.card.year.map(|year| year.to_string()),
            };
            (details.card.name.clone(), detail)
        }
        None => (video.title.to_string(), video.episode.as_ref().map(episode_label)),
    };
    PlayedTitle { title: Some(video.title.to_string()), name, detail }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_video_without_kept_details_still_names_itself() {
        let video: VideoRef = "tt0063350".parse().unwrap();
        assert_eq!(
            played_title(&video, None),
            PlayedTitle { title: Some("tt0063350".into()), name: "tt0063350".into(), detail: None }
        );
        let episode: VideoRef = "tt0903747:3:5".parse().unwrap();
        assert_eq!(
            played_title(&episode, None),
            PlayedTitle { title: Some("tt0903747".into()), name: "tt0903747".into(), detail: Some("S3E5".into()) }
        );
    }
}
