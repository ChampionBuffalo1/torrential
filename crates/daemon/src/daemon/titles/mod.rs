//! Films and series: finding one, playing it from the first source that works, and where a
//! person stopped.

pub mod attempt;
pub mod catalog_port;
pub mod choice;
mod clock;
pub mod contents;
pub mod follow;
pub mod health;
pub mod play_log;
pub mod prefetch;
pub mod watch_time;
pub mod watching;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use torrential_core::catalog::Episode;
use torrential_core::protocol::{Continue, Home, TitlePage, TitleSources};
use torrential_core::title::{Wanted, season_episodes, title_name};
use torrential_core::watching::{next, play_target};
use torrential_core::{
    Category, EpisodeInfo, Error, ErrorCode, HexPrefix, Job, Kind, Language, Next, Player, Plays, Preferences, Profile,
    Quality, Release, ReleaseId, SearchQuery, Spoken, TitleDetails, TitleId, TorrentId, VideoRef,
};
use torrential_search::rank::{here_tier, over_limit_tier, picked_tier, unfit_tier};

use super::accounts::UserId;
use super::ctx::Ctx;
use super::downloads::search;
use super::owner::Command;
use super::shelf::Shelf;
use crate::log::log;
use catalog_port::CatalogPort;
use choice::{Order, Season, distance};
use health::Health;

/// Ranked releases a play looks at. The rest rarely play better than these.
pub const MOST_CONSIDERED: usize = 12;
/// A play waits this long at most for the languages its title was made in, and goes on without
/// them.
const LANGUAGES_WITHIN: Duration = Duration::from_secs(3);
/// A play from a download here, which waits for no search, waits only this long.
const LANGUAGES_AT_ONCE: Duration = Duration::from_secs(1);
/// How long a title's page looks them up in the background, so the play it leads to has them.
const LANGUAGES_AHEAD: Duration = Duration::from_secs(10);
/// Titles listed under Continue on the home screens.
const CONTINUE_MOST: usize = 20;

/// What the engine knows about films and series, beside its downloads.
pub struct Titles {
    pub catalog: Arc<dyn CatalogPort>,
    pub shelf: Arc<Shelf>,
    pub watching: Arc<watching::Watching>,
    pub watch_time: Arc<watch_time::WatchTime>,
    pub play_log: Arc<play_log::PlayLog>,
    pub timing: Timing,
    pub prefetch: Arc<prefetch::Prefetch>,
    /// Which sources failed to play what.
    pub health: Health,
    /// How each release whose file list came differs from its listing for a video, or `None` when
    /// it does not.
    contents: Mutex<HashMap<(ReleaseId, VideoRef), Option<String>>>,
}

/// Who a title's sources are lined up for.
#[derive(Clone, Copy)]
pub struct Viewing<'a> {
    pub player: Player,
    /// Whether ffmpeg is there to convert what `player` does not decode.
    pub ffmpeg: bool,
    pub user: Option<&'a UserId>,
    /// The downloads that have all of the video.
    pub whole: &'a HashSet<ReleaseId>,
    /// The person has waited long enough, so the quality no longer counts.
    pub late: bool,
    pub preferences: Preferences,
}

/// Every deadline of a title play, how many sources it tries, and the home lists' deadline.
/// Tests shrink them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Timing {
    /// For a source's file list.
    pub file_list: Duration,
    /// For the first bytes of the video, from the start of its download.
    pub first_bytes: Duration,
    /// For the first bytes of a source that sends nothing while there are others to try.
    pub silent: Duration,
    /// How long a play waits for a source before a second one starts beside it.
    pub second: Duration,
    /// How long a play waits for the quality someone picked before it takes another.
    pub quality: Duration,
    /// How long a download here is tested before the search for others starts.
    pub search_beside: Duration,
    /// For the whole play.
    pub budget: Duration,
    /// Sources a play tries, best first, before it gives up. At most [`MOST_CONSIDERED`].
    pub tries: usize,
    /// For the catalog lookups of the home lists, all together. Past it, the copies kept on this
    /// machine answer.
    pub home: Duration,
    /// The percent of an episode played after which the next one starts downloading, or `None`.
    pub prefetch_at: Option<u8>,
    /// How long the start or the end of the next episode may be stuck before its prefetch looks for
    /// another source.
    pub prefetch_stuck: Duration,
    /// How long before an episode ends the player shows Up next.
    pub up_next_before: Duration,
    /// How long a video may freeze in all before the web player looks for another source.
    pub freeze: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            file_list: Duration::from_secs(20),
            first_bytes: Duration::from_secs(30),
            silent: Duration::from_secs(20),
            second: Duration::from_secs(15),
            quality: Duration::from_secs(30),
            search_beside: Duration::from_secs(3),
            budget: Duration::from_secs(60),
            tries: 6,
            home: Duration::from_secs(3),
            prefetch_at: None,
            prefetch_stuck: Duration::from_secs(2 * 60),
            up_next_before: Duration::from_secs(60),
            freeze: Duration::from_secs(60),
        }
    }
}

impl Titles {
    pub fn new(
        catalog: Arc<dyn CatalogPort>,
        shelf: Arc<Shelf>,
        watch_time: Arc<watch_time::WatchTime>,
        play_log: Arc<play_log::PlayLog>,
        timing: Timing,
        ctx: std::sync::Weak<Ctx>,
    ) -> Self {
        Self {
            prefetch: Arc::new(prefetch::Prefetch::new(ctx, timing.prefetch_at, timing.up_next_before)),
            catalog,
            watching: Arc::new(watching::Watching::new(shelf.clone())),
            health: Health::open(shelf.clone(), torrential_core::time::now()),
            shelf,
            watch_time,
            play_log,
            timing,
            contents: Mutex::default(),
        }
    }

    /// What the season of `video` plays from, with nothing for a film.
    pub fn season(&self, video: &VideoRef) -> Season {
        let Some(episode) = video.episode else { return Season::default() };
        self.shelf.season(&video.title, episode.season).unwrap_or_else(|error| {
            log(&format!("cannot tell what {video} plays from: {}", error.message));
            Season::default()
        })
    }

    /// Notes how `release`'s files, now known, differ from its listing.
    pub fn listed(&self, release: &Release, metainfo: &super::metainfo::Metainfo, video: &VideoRef) {
        let mismatch = contents::mismatch(&release.name, release.size, metainfo, video.episode);
        let mut contents = self.contents.lock().unwrap_or_else(PoisonError::into_inner);
        contents.insert((release.id, video.clone()), mismatch);
    }

    /// The release `user` is partway through `video` in, as the sources list it.
    pub fn own(&self, user: Option<&UserId>, video: &VideoRef, jobs: &[Job]) -> Option<ReleaseId> {
        let watched = self.watched(user, &video.title).unwrap_or_default();
        let place = watched.iter().find(|watched| watched.video == *video && !watched.finished())?;
        place.release.map(|release| listed_as(release, jobs))
    }

    /// `video`'s sources in the order a play tries them and a list of sources shows them: the
    /// downloads in `jobs` that hold it and the top of `ranked`, by [`Order`]. A download takes the
    /// place of the release of `ranked` it was found as. One the player cannot use goes after the
    /// top of `ranked`. Releases ranked below the top rarely play better, so neither shows them,
    /// except those that lead for what the season plays from.
    pub fn line(
        &self,
        jobs: &[Job],
        video: &VideoRef,
        ranked: Vec<Release>,
        Viewing { player, ffmpeg, user, whole, late, preferences }: Viewing,
    ) -> Vec<Release> {
        let now = torrential_core::time::now();
        let season = self.season(video).on(player, user, preferences);
        let quality = season.quality().filter(|_| !late);
        let own = self.own(user, video, jobs);
        let reuses = |release: &Release| player.reuses(Quality::parse(&release.name), ffmpeg);
        let here: HashSet<ReleaseId> = jobs.iter().map(|job| ReleaseId::Torrent(job.id)).collect();
        let mut listed = HashSet::new();
        let mut releases = Vec::new();
        for job in jobs {
            let Some((release, found)) = holding(job, video, &ranked) else { continue };
            listed.extend(found.into_iter().chain([release.id]));
            releases.push((0, release));
        }
        releases.extend(ranked.into_iter().enumerate().filter(|(_, release)| !listed.contains(&release.id)));

        let contents = self.contents.lock().unwrap_or_else(PoisonError::into_inner);
        let mut line: Vec<(Order, Release)> = releases
            .into_iter()
            .map(|(rank, release)| {
                let id = release.id;
                let mismatch = contents.get(&(id, video.clone())).cloned().flatten();
                let failed = self.health.why(id, video, now);
                let whole = whole.contains(&id);
                let here = here.contains(&id);
                let reused = here && reuses(&release);
                let decodes = player.plays(Quality::parse(&release.name));
                let kin = match season.kin(&release) {
                    // The season has a source this player does not decode only when this person picked it.
                    kin if decodes || kin == 0 => kin,
                    _ => 3,
                };
                let away = |of_season: bool| {
                    quality.filter(|_| of_season).map_or(0, |quality| distance(quality, &release.name))
                };
                let partial_over_limit = here
                    && !whole
                    && !season.picked
                    && own != Some(id)
                    && preferences.over_limit(Quality::parse(&release.name).resolution);
                let order = Order {
                    last_resort: match &failed {
                        Some(why) if !health::slow(why) => 2,
                        _ if whole => 0,
                        Some(_) => 1,
                        None => u8::from(self.health.blocked(id, now)),
                    },
                    differs: mismatch.is_some() && own != Some(id) && kin > 1,
                    not_own: own != Some(id),
                    tier: {
                        let tier = match (reused, here) {
                            _ if season.picked && kin == 0 => 0,
                            // It has yet to come here, and then costs a conversion.
                            (true, _) if !decodes && !whole => unfit_tier(release.tier),
                            (true, _) => here_tier(release.tier),
                            (false, true) => u16::MAX,
                            (false, false) if season.picked => picked_tier(release.tier),
                            (false, false) => release.tier,
                        };
                        if partial_over_limit { over_limit_tier(tier) } else { tier }
                    },
                    picked: away(season.picked),
                    not_whole: !whole,
                    started: away(!season.picked),
                    struck: !whole && self.health.struck(id, now),
                    kin,
                    not_here: !reused,
                    converted: !decodes,
                    rank,
                };
                (order, Release { failed, mismatch, ..release })
            })
            .collect();
        line.sort_by(|(a, _), (b, _)| a.cmp(b));
        line.into_iter()
            .enumerate()
            .filter(|(place, (order, _))| {
                let leads = quality.is_some() && *place < MOST_CONSIDERED;
                order.rank < MOST_CONSIDERED || order.kin < 2 || leads
            })
            .map(|(_, (_, release))| release)
            .collect()
    }

    /// What `user` watched of `title`. With no one, nothing.
    pub fn watched(&self, user: Option<&UserId>, title: &TitleId) -> Result<Vec<torrential_core::Watched>, Error> {
        user.map_or(Ok(Vec::new()), |user| self.shelf.watched(user, title))
    }

    /// The film or episode `video` names, from the catalog's details alone. A series without an
    /// episode is `user`'s next episode to watch, or its first when they have caught up.
    pub async fn resolve(&self, video: &VideoRef, now: i64, user: Option<&UserId>) -> Result<Resolved, Error> {
        let details = self.catalog.title(&video.title).await?;
        let video = match (details.card.kind, video.episode) {
            (Kind::Series, None) => next_episode(&details, &self.watched(user, &video.title)?, now)?,
            _ => video.clone(),
        };
        let episode = playable(&details, video.episode, now)?.cloned();
        Ok(Resolved { video, details, episode })
    }

    /// The search for `title`'s releases, ranked for playing now in `player` with `preferences`.
    /// It asks the catalog which titles share the name, which takes the catalog's search. So a
    /// play asks for this only when it is about to search, and a title whose download is here
    /// plays without it.
    pub async fn query(
        &self,
        title: &Resolved,
        preferences: Preferences,
        player: Player,
    ) -> Result<SearchQuery, Error> {
        let (namesakes, anime, languages) = tokio::join!(
            self.catalog.namesakes(&title.details.card),
            self.catalog.anime(&title.details),
            self.catalog.languages(&title.details, LANGUAGES_WITHIN)
        );
        let wanted = Wanted::of(&title.details, &namesakes?, title.video.episode)?;
        let wanted = Wanted { anime: anime.is_some(), aliases: anime.unwrap_or_default(), languages, ..wanted };
        let text = wanted.queries().into_iter().next().unwrap_or_else(|| wanted.name.clone());
        Ok(SearchQuery {
            category: Some(Category::Video),
            profile: Profile { preferences, player, ..Profile::default() },
            wanted: Some(wanted),
            ..SearchQuery::new(text)
        })
    }

    /// The details of each of `ids` that the catalog or this machine has. Every lookup shares one
    /// deadline, so an unreachable catalog cannot hold a list up. Past it, or when the catalog
    /// fails, the copy kept on this machine answers.
    async fn look_up(&self, ids: Vec<TitleId>) -> HashMap<TitleId, TitleDetails> {
        let deadline = tokio::time::Instant::now() + self.timing.home;
        let mut found = HashMap::new();
        for id in ids {
            if found.contains_key(&id) {
                continue;
            }
            let details = match tokio::time::timeout_at(deadline, self.catalog.title(&id)).await {
                Ok(Ok(details)) => Some(details),
                _ => self.catalog.kept(&id).await,
            };
            found.extend(details.map(|details| (id, details)));
        }
        found
    }

    /// Each of `videos` named as [`title_name`] names it, looked up as the home lists look titles
    /// up, or by its IMDb ID when neither the catalog nor this machine has it.
    pub async fn names(&self, videos: Vec<VideoRef>) -> HashMap<VideoRef, String> {
        let found = self.look_up(videos.iter().map(|video| video.title.clone()).collect()).await;
        videos
            .into_iter()
            .map(|video| {
                let name = match (found.get(&video.title), video.episode) {
                    (Some(details), episode) => title_name(&details.card, episode),
                    (None, Some(episode)) => format!("{} {episode}", video.title),
                    (None, None) => video.title.to_string(),
                };
                (video, name)
            })
            .collect()
    }

    /// The languages `title`'s audio should be in, best first: the one the person chose, then those
    /// it was made in. A search for it has them by now, and a play without one waits a second at
    /// most.
    pub async fn hears(&self, title: &Resolved, preferences: Preferences) -> Vec<Language> {
        let original = self.catalog.languages(&title.details, LANGUAGES_AT_ONCE).await;
        let chosen = preferences.language;
        chosen.into_iter().chain(original.into_iter().filter(|language| chosen != Some(*language))).collect()
    }
}

/// The ID the sources of a title have for `release` now. A search may know a release by a link or
/// another hash of its torrent, and once it downloads it is listed as that download.
fn listed_as(release: ReleaseId, jobs: &[Job]) -> ReleaseId {
    let found = |job: &&Job| job.title.as_ref().and_then(|link| link.release) == Some(release);
    jobs.iter().find(found).map_or(release, |job| ReleaseId::Torrent(job.id))
}

/// A film or an episode a person asked for, as the catalog describes it.
pub struct Resolved {
    pub video: VideoRef,
    pub details: TitleDetails,
    pub episode: Option<EpisodeInfo>,
}

impl Resolved {
    /// The film's name and year, or the series' name and the episode, as a person reads it.
    pub fn name(&self) -> String {
        torrential_core::title::title_name(&self.details.card, self.video.episode)
    }
}

/// A download on this machine that a title play made for `video`'s title and that holds it, as a
/// release to try, and the ID of the release of `ranked` it was found as. It has that release's
/// name, sources, and age, but its own ID and size.
fn holding(job: &Job, video: &VideoRef, ranked: &[Release]) -> Option<(Release, Option<ReleaseId>)> {
    let link = job.title.as_ref().filter(|link| link.title == video.title && link.span.covers(video.episode))?;
    let id = ReleaseId::Torrent(job.id);
    if let Some(found) = ranked.iter().find(|release| release.id == id || link.release == Some(release.id)) {
        let release = Release { id, size: job.progress.size, span: Some(link.span), failed: None, ..found.clone() };
        return Some((release, Some(found.id)));
    }
    let name = job.name.clone().unwrap_or_else(|| job.id.to_hex());
    let release = Release {
        id,
        spoken: Some(Spoken::named_in(&name, &[])),
        name,
        size: job.progress.size,
        seeders: None,
        leechers: None,
        published: None,
        category: Some(Category::Video),
        flags: BTreeSet::new(),
        sources: Vec::new(),
        magnet: None,
        torrent_url: None,
        info_url: None,
        span: Some(link.span),
        swarm: None,
        failed: None,
        seeds: Vec::new(),
        live: None,
        mismatch: None,
        demoted: None,
        tier: 0,
    };
    Some((release, None))
}

/// The episode a series plays next, or its first aired one when the person has caught up.
fn next_episode(details: &TitleDetails, watched: &[torrential_core::Watched], now: i64) -> Result<VideoRef, Error> {
    play_target(details, watched, now)
        .map(|target| target.video)
        .ok_or_else(|| Error::new(ErrorCode::NotFound, format!("no episode of {} has aired yet", details.card.name)))
}

/// The film, or the aired episode, that `episode` names of the title `details` describes: `None`
/// for the film. Refuses an episode of a film, a series without an episode, an episode the series
/// does not have, and one that has not aired. A title play, its sources and a saved place all ask
/// here.
pub fn playable(details: &TitleDetails, episode: Option<Episode>, now: i64) -> Result<Option<&EpisodeInfo>, Error> {
    season_episodes(details, episode)?;
    let Some(e) = episode else { return Ok(None) };
    let info = details.seasons.iter().flat_map(|season| &season.episodes).find(|info| info.episode == e);
    let info = info.ok_or_else(|| Error::internal("season_episodes found the episode"))?;
    if info.aired_by(now) {
        return Ok(Some(info));
    }
    let named = format!("{} {e}", details.card.name);
    Err(match info.aired {
        Some(aired) => {
            let day = &torrential_core::units::timestamp(aired)[..10];
            Error::new(ErrorCode::Usage, format!("{named} has not aired: it airs on {day}"))
        }
        None => Error::new(ErrorCode::Usage, format!("{named} has not aired, and has no air date yet")),
    })
}

/// One title as the catalog describes it, with where `user` stopped, what plays next, and the
/// downloads made by playing it. The socket's `title` and `GET /api/title` both answer with it.
pub(super) async fn title_page(ctx: &Ctx, id: TitleId, user: Option<&UserId>) -> Result<TitlePage, Error> {
    let now = torrential_core::time::now();
    let details = ctx.titles.catalog.title(&id).await?;
    let watched = ctx.titles.watched(user, &id)?;
    tokio::spawn({
        let (catalog, details) = (ctx.titles.catalog.clone(), details.clone());
        async move { catalog.languages(&details, LANGUAGES_AHEAD).await }
    });
    let jobs = ctx.owner.ask(|reply| Command::Status { refs: Vec::new(), reply }).await?;
    Ok(TitlePage {
        next: next(&details, &watched, now),
        play_target: play_target(&details, &watched, now),
        saved: user.map_or(Ok(false), |user| ctx.titles.shelf.is_saved(user, &id))?,
        downloads: jobs.into_iter().filter(|job| job.title.as_ref().is_some_and(|link| link.title == id)).collect(),
        watched,
        details,
    })
}

/// For each title `user` watched lately, its video to go on with, and the titles they saved. A
/// finished film, a series they have caught up with, and a title [`Titles::look_up`] cannot find
/// are left out.
pub(super) async fn home(ctx: &Ctx, user: Option<&UserId>) -> Result<Home, Error> {
    let Some(user) = user else { return Ok(Home { going_on: Vec::new(), saved: Vec::new() }) };
    let now = torrential_core::time::now();
    let recent = ctx.titles.shelf.recent(user, CONTINUE_MOST)?;
    let mut found = ctx.titles.look_up(recent.iter().map(|recent| recent.video.title.clone()).collect()).await;
    let mut going_on = Vec::new();
    for recent in recent {
        let Some(details) = found.remove(&recent.video.title) else { continue };
        let watched = ctx.titles.shelf.watched(user, &recent.video.title)?;
        let Some(Next { video, resume_at }) = next(&details, &watched, now) else { continue };
        let episode = video
            .episode
            .and_then(|e| details.seasons.iter().flat_map(|s| &s.episodes).find(|info| info.episode == e).cloned());
        let duration = watched.iter().find(|w| w.video == video).and_then(|w| w.duration);
        going_on.push(Continue { title: details.card, video, episode, resume_at, duration });
    }
    Ok(Home { going_on, saved: ctx.titles.shelf.saved(user)? })
}

/// The releases of the film or episode `video` names, in the order a play tries them, then those
/// ranked last for what their catalog says.
pub(super) async fn sources(ctx: &Ctx, video: VideoRef, user: Option<&UserId>) -> Result<TitleSources, Error> {
    let title = ctx.titles.resolve(&video, torrential_core::time::now(), user).await?;
    let preferences = ctx.titles.season(&title.video).prefers((ctx.preferences)());
    let mut result = search(ctx, ctx.titles.query(&title, preferences, Player::External).await?).await?;
    let jobs = ctx.owner.ask(|reply| Command::Status { refs: Vec::new(), reply }).await?;
    let ffmpeg = ctx.media.ffmpeg.converts();
    for release in &result.releases {
        if let ReleaseId::Torrent(id) = release.id
            && let Ok(Some(metainfo)) = ctx.owner.ask(|reply| Command::Cached { id, reply }).await
        {
            ctx.titles.listed(release, &metainfo, &title.video);
        }
    }
    let demoted: Vec<Release> = result.releases.iter().filter(|r| r.demoted.is_some()).cloned().collect();
    let whole = attempt::whole(ctx, Plays::BROWSER, &title, &jobs).await;
    let viewing = Viewing { player: Player::External, ffmpeg, user, whole: &whole, late: false, preferences };
    result.releases = ctx.titles.line(&jobs, &title.video, result.releases, viewing);
    // Listed after the line even when ranked below its top, so the list says why each went last.
    for release in demoted {
        if !result.releases.iter().any(|listed| listed.id == release.id) {
            result.releases.push(release);
        }
    }
    let here: BTreeSet<TorrentId> = jobs.iter().map(|job| job.id).collect();
    attempt::fetch_early(
        ctx,
        &here,
        &result.releases[..result.releases.len().min(attempt::RACED.min(ctx.titles.timing.tries))],
    );
    Ok(TitleSources { video: title.video, title: title.details.card, episode: title.episode, result })
}

/// The release among `video`'s sources whose ID starts with `prefix`, or that is the download
/// here of a release whose ID does, as listed before the download started.
pub(super) async fn pinned(ctx: &Ctx, video: &VideoRef, prefix: &str, user: Option<&UserId>) -> Result<Release, Error> {
    let parsed: HexPrefix = prefix.parse()?;
    let sources = sources(ctx, video.clone(), user).await?;
    let name = title_name(&sources.title, sources.video.episode);
    let jobs = ctx.owner.ask(|reply| Command::Status { refs: Vec::new(), reply }).await?;
    let found_as = |release: &Release| {
        jobs.iter().any(|job| {
            ReleaseId::Torrent(job.id) == release.id
                && job.title.as_ref().and_then(|link| link.release).is_some_and(|found| parsed.matches(&found))
        })
    };
    let matching: Vec<&Release> =
        sources.result.releases.iter().filter(|r| parsed.matches(&r.id) || found_as(r)).collect();
    match matching.as_slice() {
        [one] => Ok((*one).clone()),
        [] => Err(Error::new(ErrorCode::NotFound, format!("no source of {name} has an ID that starts with {prefix}"))
            .with_hint(format!("run torrential sources {video} to list them"))
            .with_next(format!("torrential sources {video}"))),
        many => Err(Error::new(
            ErrorCode::AmbiguousRef,
            format!("{prefix} starts the IDs of {} sources of {name}", many.len()),
        )
        .with_hint("give more of the ID")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use torrential_core::title::Span;
    use torrential_core::{InfoHash, JobStatus, Progress, Selection, Skip, TitleLink, Watched};

    fn video(text: &str) -> VideoRef {
        text.parse().unwrap()
    }

    async fn resolve(titles: &Titles, text: &str) -> Result<String, (ErrorCode, String)> {
        let ada = UserId::from("ada");
        titles.resolve(&video(text), 1_762_990_000, Some(&ada)).await.map(|r| r.name()).map_err(|e| (e.code, e.message))
    }

    fn titles(dir: &tempfile::TempDir) -> Titles {
        let path = dir.path().join("state.db");
        let db = crate::daemon::db::connect(&path).unwrap();
        db.open()
            .unwrap()
            .execute(
                "INSERT INTO users (id, name, password, role, added_at, password_at) VALUES ('ada', 'ada', '', 'admin', 1, 1)",
                [],
            )
            .unwrap();
        let shelf = Shelf::open(&db).unwrap();
        let watch_time = watch_time::WatchTime::open(&db, Default::default()).unwrap();
        let play_log = play_log::PlayLog::open(&db, Default::default()).unwrap();
        Titles::new(
            Arc::new(catalog_port::Fake::default()),
            Arc::new(shelf),
            Arc::new(watch_time),
            Arc::new(play_log),
            Timing::default(),
            std::sync::Weak::new(),
        )
    }

    fn release(n: u8) -> Release {
        Release {
            id: ReleaseId::Torrent(TorrentId::from_bytes([n; 20])),
            name: format!("release {n}"),
            size: None,
            seeders: None,
            leechers: None,
            published: None,
            category: None,
            flags: BTreeSet::new(),
            sources: Vec::new(),
            magnet: None,
            torrent_url: None,
            info_url: None,
            span: None,
            swarm: None,
            spoken: None,
            failed: None,
            seeds: Vec::new(),
            live: None,
            mismatch: None,
            demoted: None,
            tier: 0,
        }
    }

    fn here_with(whole: &HashSet<ReleaseId>) -> Viewing<'_> {
        Viewing {
            player: Player::External,
            ffmpeg: false,
            user: None,
            whole,
            late: false,
            preferences: Preferences::default(),
        }
    }

    fn job(n: u8, title: Option<TitleLink>) -> Job {
        Job {
            id: TorrentId::from_bytes([n; 20]),
            info_hash: InfoHash::V1([n; 20]),
            name: Some(format!("release {n}")),
            dir: "/downloads".into(),
            path: None,
            status: JobStatus::Queued,
            progress: Progress::default(),
            selection: Selection::All,
            added_at: 0,
            title,
            place: torrential_core::Place::Folder,
            waiting_for: None,
            unlisted: false,
            seeding: None,
        }
    }

    #[test]
    fn sources_go_downloads_here_first_then_the_top_twelve_and_those_that_failed_lately_last_with_why() {
        let dir = tempfile::tempdir().unwrap();
        let titles = titles(&dir);
        let film = TitleLink { title: "tt0063350".parse().unwrap(), span: Span::Film, release: None };
        let night = video("tt0063350");
        let failed = |n: u8, video: &VideoRef, why: Skip| {
            titles.health.failed(release(n).id, video, why, torrential_core::time::now());
        };
        failed(2, &night, Skip::NoVideo);
        failed(40, &night, Skip::NoData { waited_s: 30 });
        failed(1, &video("tt0032138"), Skip::NoVideo);
        failed(3, &night, Skip::NoVideo);
        titles.health.plays(release(3).id, &night, true);
        let jobs = [job(3, None), job(40, Some(film))];
        let line = |jobs: &[Job], video: &str, ranked: &[u8]| -> Vec<(u8, Option<Skip>)> {
            let ranked = ranked.iter().map(|n| release(*n)).collect();
            let line = titles.line(jobs, &video.parse().unwrap(), ranked, here_with(&HashSet::new())).into_iter();
            line.map(|r| (r.name.trim_start_matches("release ").parse().unwrap(), r.failed)).collect()
        };
        let fine = |n: u8| (n, None);
        assert_eq!(line(&[], "tt0063350", &[1, 2, 3]), [fine(1), fine(3), (2, Some(Skip::NoVideo))]);
        assert_eq!(
            line(&jobs, "tt0063350", &[1, 2, 3, 4]),
            [fine(3), fine(1), fine(4), (40, Some(Skip::NoData { waited_s: 30 })), (2, Some(Skip::NoVideo))],
            "a download here leads, and one that failed lately goes last even when it holds the film"
        );
        assert_eq!(line(&jobs, "tt0100258", &[1]), [fine(1)], "a download made for another title holds nothing");
        let many: Vec<u8> = (1..=20).collect();
        let top: Vec<(u8, Option<Skip>)> =
            [1].into_iter().chain(3..=12).map(fine).chain([(2, Some(Skip::NoVideo))]).collect();
        assert_eq!(line(&[], "tt0063350", &many), top);
    }

    #[test]
    fn a_season_tries_its_quality_first_and_a_pack_here_leads_only_for_an_episode_it_has_all_of() {
        let dir = tempfile::tempdir().unwrap();
        let titles = titles(&dir);
        let (series, ada) = ("tt9999901".parse().unwrap(), UserId::from("ada"));
        let (episode, before) = (video("tt9999901:1:2"), video("tt9999901:1:1"));
        let season = |n: u8, name: &str, picked: bool| {
            let job = TorrentId::from_bytes([n; 20]);
            let source = choice::Source { release: ReleaseId::Torrent(job), job, name: name.into() };
            titles.shelf.season_played(&series, 1, &source, picked, None, 1).unwrap();
        };
        let named = |n: u8, quality: &str, tier: u16| Release {
            name: format!("Harbor.Lights.S01E02.{quality}.WEB.x264-{n}"),
            swarm: Some(torrential_core::Swarm::Strong),
            tier,
            ..release(n)
        };
        let link = TitleLink { title: "tt9999901".parse().unwrap(), span: Span::Season(1), release: None };
        let pack = Job { name: Some("Harbor.Lights.S01.720p.WEB.x264-1".into()), ..job(1, Some(link)) };
        let ranked = || vec![named(5, "720p", 0), named(6, "1080p", 0), named(8, "1080p", 0), named(7, "1080p", 4)];
        let whole = HashSet::from([release(1).id]);
        let none = HashSet::new();
        let line = |viewing: Viewing| -> Vec<u8> {
            let line = titles.line(std::slice::from_ref(&pack), &episode, ranked(), viewing);
            line.into_iter().map(|r| r.name.rsplit('-').next().unwrap().parse().unwrap()).collect()
        };

        assert_eq!(line(here_with(&none)), [1, 5, 6, 8, 7], "nothing was watched yet");
        season(90, "Harbor.Lights.S01E01.1080p.WEB.x264-ONE", false);
        assert_eq!(line(here_with(&none)), [6, 8, 1, 5, 7], "7 is in another language");
        assert_eq!(line(here_with(&whole)), [1, 6, 8, 5, 7], "no one picked, and it is all here");
        season(91, "Harbor.Lights.S01E01.1080p.WEB.x264-8", true);
        assert_eq!(line(here_with(&whole)), [8, 6, 1, 5, 7], "someone picked 1080p from this group");
        assert_eq!(line(Viewing { late: true, ..here_with(&none) }), [8, 1, 5, 6, 7], "too late to wait for it");
        titles.health.failed(release(8).id, &before, Skip::Stalled, torrential_core::time::now());
        assert_eq!(line(here_with(&none)), [6, 8, 1, 5, 7], "8 stalled one episode ago");
        titles.health.failed(release(6).id, &episode, Skip::Stalled, torrential_core::time::now());
        assert_eq!(line(here_with(&none)), [8, 1, 5, 7, 6], "6 failed this one");
        let place = Watched {
            video: episode.clone(),
            position: 600.0,
            duration: Some(2640.0),
            release: Some(release(5).id),
            at: 2,
        };
        titles.shelf.watch(&ada, &place).unwrap();
        assert_eq!(line(Viewing { user: Some(&ada), ..here_with(&none) })[0], 5, "partway through it");
        titles.shelf.watch(&ada, &Watched { position: 2630.0, ..place }).unwrap();
        assert_eq!(line(Viewing { user: Some(&ada), ..here_with(&none) })[0], 8, "it is finished");
    }

    #[test]
    fn a_pick_a_screen_cannot_decode_leaves_it_the_copy_here_that_it_does() {
        let dir = tempfile::tempdir().unwrap();
        let titles = titles(&dir);
        let link = |span| TitleLink { title: "tt9999901".parse().unwrap(), span, release: None };
        let pack = |n: u8, name: &str| Job { name: Some(name.into()), ..job(n, Some(link(Span::Season(1)))) };
        let (hevc, h264) = ("Harbor.Lights.S01.2160p.WEB.x265-1", "Harbor.Lights.S01.1080p.WEB.x264-2");
        let jobs = [pack(1, hevc), pack(2, h264)];
        let picked = TorrentId::from_bytes([1; 20]);
        let source = choice::Source { release: ReleaseId::Torrent(picked), job: picked, name: hevc.into() };
        titles.shelf.season_played(&"tt9999901".parse().unwrap(), 1, &source, true, None, 1).unwrap();
        let browser = |playback| Player::Browser { playback, measured: None, decoders: None };
        let first = |playback, whole: &[u8]| -> String {
            let whole = whole.iter().map(|n| release(*n).id).collect();
            let viewing = Viewing { player: browser(playback), ffmpeg: true, ..here_with(&whole) };
            titles.line(&jobs, &video("tt9999901:1:2"), Vec::new(), viewing)[0].name.clone()
        };
        use torrential_core::Playback;
        assert_eq!(first(Playback::HevcHdr, &[2]), hevc);
        for whole in [&[1, 2][..], &[2], &[]] {
            assert_eq!(first(Playback::H264, whole), h264, "{whole:?} are here whole");
        }
    }

    #[test]
    fn a_download_here_takes_the_row_of_the_release_it_was_found_as() {
        let dir = tempfile::tempdir().unwrap();
        let titles = titles(&dir);
        let listed = |id: ReleaseId, name: &str, source: &str| Release {
            id,
            name: name.into(),
            size: Some(1_416_157_892),
            seeders: Some(12),
            leechers: None,
            published: Some(1_294_411_507),
            category: Some(Category::Video),
            flags: [torrential_core::Flag::PublicDomain].into(),
            sources: vec![source.into()],
            magnet: None,
            torrent_url: None,
            info_url: None,
            span: Some(Span::Film),
            swarm: None,
            spoken: None,
            failed: None,
            seeds: Vec::new(),
            live: None,
            mismatch: None,
            demoted: None,
            tier: 0,
        };
        let by_link = ReleaseId::Locator(torrential_core::LocatorId::from_bytes([5; 20]));
        let by_hash = ReleaseId::Torrent(TorrentId::from_bytes([6; 20]));
        let ranked = vec![
            listed(by_link, "Night.of.the.Living.Dead.1968.720p.x264", "knaben"),
            listed(by_hash, "Night Of The Living Dead (with spanish subtitles)", "archive.org"),
            listed(
                ReleaseId::Torrent(TorrentId::from_bytes([7; 20])),
                "Night of the Living Dead (1968)",
                "archive.org",
            ),
        ];
        let job = |n: u8, name: &str, release: ReleaseId| Job {
            id: TorrentId::from_bytes([n; 20]),
            info_hash: InfoHash::V1([n; 20]),
            name: Some(name.into()),
            dir: "/downloads".into(),
            path: None,
            status: JobStatus::Queued,
            progress: Progress { size: Some(734_003_200), ..Progress::default() },
            selection: Selection::All,
            added_at: 0,
            title: Some(TitleLink { title: "tt0063350".parse().unwrap(), span: Span::Film, release: Some(release) }),
            place: torrential_core::Place::Folder,
            waiting_for: None,
            unlisted: false,
            seeding: None,
        };
        let jobs =
            [job(50, "Night.1968.720p", by_link), job(6, "NightOfTheLivingDeadwithSpanishSubtitles_595", by_hash)];
        let line = titles.line(&jobs, &video("tt0063350"), ranked, here_with(&HashSet::new()));
        let rows: Vec<_> = line
            .iter()
            .map(|r| (r.id.to_ref()[..2].to_string(), r.name.as_str(), r.sources.clone(), r.size, r.published))
            .collect();
        assert_eq!(
            rows,
            [
                (
                    "32".into(),
                    "Night.of.the.Living.Dead.1968.720p.x264",
                    vec!["knaben".into()],
                    Some(734_003_200),
                    Some(1_294_411_507)
                ),
                (
                    "06".into(),
                    "Night Of The Living Dead (with spanish subtitles)",
                    vec!["archive.org".into()],
                    Some(734_003_200),
                    Some(1_294_411_507)
                ),
                (
                    "07".into(),
                    "Night of the Living Dead (1968)",
                    vec!["archive.org".into()],
                    Some(1_416_157_892),
                    Some(1_294_411_507)
                ),
            ],
            "each download here once, under the name, source, and age of the release it was found as"
        );
    }

    #[tokio::test]
    async fn a_series_plays_its_next_aired_episode_and_never_one_that_has_not_aired() {
        let dir = tempfile::tempdir().unwrap();
        let titles = titles(&dir);
        assert_eq!(resolve(&titles, "tt9999901").await, Ok("Harbor Lights S01E01".into()));
        assert_eq!(resolve(&titles, "tt0063350").await, Ok("Night of the Living Dead (1968)".into()));
        let finished = |text: &str, at| Watched {
            video: video(text),
            position: 2630.0,
            duration: Some(2640.0),
            release: None,
            at,
        };
        titles.shelf.watch(&"ada".into(), &finished("tt9999901:1:1", 10)).unwrap();
        assert_eq!(resolve(&titles, "tt9999901").await, Ok("Harbor Lights S01E02".into()));
        titles.shelf.watch(&"ada".into(), &finished("tt9999901:2:1", 20)).unwrap();
        assert_eq!(
            resolve(&titles, "tt9999901").await,
            Ok("Harbor Lights S01E01".into()),
            "caught up, so from the start"
        );
        assert_eq!(
            resolve(&titles, "tt9999901:2:2").await,
            Err((ErrorCode::Usage, "Harbor Lights S02E02 has not aired: it airs on 2100-01-01".into()))
        );
        assert_eq!(
            resolve(&titles, "tt9999901:2:3").await,
            Err((ErrorCode::Usage, "Harbor Lights S02E03 has not aired, and has no air date yet".into()))
        );
        assert_eq!(
            resolve(&titles, "tt9999901:4:1").await,
            Err((ErrorCode::NotFound, "S04E01 is not an episode of Harbor Lights".into()))
        );
    }
}
