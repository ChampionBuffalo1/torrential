//! Films and series: finding one, playing it from the first source that works, and where a
//! person stopped.

pub mod attempt;
pub mod catalog_port;
pub mod contents;
pub mod follow;
pub mod play_log;
pub mod prefetch;
pub mod watch_time;
pub mod watching;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use torrential_core::catalog::Episode;
use torrential_core::metrics::{self, SeasonSourceOutcome};
use torrential_core::protocol::{Continue, Home, TitlePage, TitleSources};
use torrential_core::title::{Wanted, season_episodes, title_name};
use torrential_core::watching::{next, play_target};
use torrential_core::{
    Category, EpisodeInfo, Error, ErrorCode, HexPrefix, Job, Kind, Language, Next, Player, Preferences, Profile,
    Quality, Release, ReleaseId, SearchQuery, Skip, Spoken, Swarm, TitleDetails, TitleId, TorrentId, VideoRef,
};
use torrential_search::rank::besides_fit;

use super::accounts::UserId;
use super::ctx::Ctx;
use super::downloads::search;
use super::owner::Command;
use super::shelf::{SeasonSource, Shelf};
use crate::log::log;
use catalog_port::CatalogPort;

/// How long a release that did not play a video stays at the back of its line.
const FAILED_FOR: Duration = Duration::from_secs(6 * 60 * 60);
/// Plays in a row a season's source fails before another takes over.
const MISSES: u32 = 2;
/// Videos a source is too slow for before no play tries it unasked.
const BLOCKED: usize = 3;
/// Releases of the quality someone picked that a play tries before a download here of another.
const PICK_TRIES: usize = 2;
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
    /// When each release last failed to play each video, and why. In memory, so a restart gives
    /// every one a chance.
    failed: Mutex<Failed>,
    /// What each season played from before someone last picked another source, for one who goes
    /// straight back. Held while a season's source is settled, so two plays never settle at once.
    picked_over: Mutex<HashMap<(TitleId, u32), SeasonSource>>,
    /// How each release whose file list came differs from its listing, or `None` when it does
    /// not.
    contents: Mutex<HashMap<ReleaseId, Option<String>>>,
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
    /// How long a source is tested before a second one starts beside it.
    pub second: Duration,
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
    /// How long before an episode ends the player shows Up next.
    pub up_next_before: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            file_list: Duration::from_secs(20),
            first_bytes: Duration::from_secs(30),
            silent: Duration::from_secs(20),
            second: Duration::from_secs(15),
            search_beside: Duration::from_secs(8),
            budget: Duration::from_secs(180),
            tries: 6,
            home: Duration::from_secs(3),
            prefetch_at: None,
            up_next_before: Duration::from_secs(60),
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
            shelf,
            watch_time,
            play_log,
            timing,
            failed: Mutex::default(),
            picked_over: Mutex::default(),
            contents: Mutex::default(),
        }
    }

    fn failed(&self, release: ReleaseId, video: &VideoRef, why: Skip) {
        let mut failed = self.failed.lock().unwrap_or_else(PoisonError::into_inner);
        failed.retain(|_, (at, _)| at.elapsed() < FAILED_FOR);
        failed.insert((release, video.clone()), (Instant::now(), why));
    }

    /// Forgets that `release` failed to play `video`, for it plays now, and that its peers were
    /// slow for any other if any of it `arrived` just now.
    fn plays(&self, release: ReleaseId, video: &VideoRef, arrived: bool) {
        let mut failed = self.failed.lock().unwrap_or_else(PoisonError::into_inner);
        failed.retain(|(id, of), (_, why)| *id != release || (of != video && !(arrived && slow(why))));
    }

    /// How many videos the peers of `releases`, the same source under its names, were lately too
    /// slow for, with none played since.
    fn strikes(&self, releases: &[ReleaseId]) -> usize {
        strikes(&self.failed.lock().unwrap_or_else(PoisonError::into_inner), releases)
    }

    /// `video` plays from `played`: settles what everyone's next plays of its season play from. A
    /// source someone picked takes over at once. One a play fell back to takes over only from a
    /// single episode, from a download not `here` any more, or from one that has now failed
    /// [`MISSES`] plays in a row, as `failed` says of this one. Only a play whose video `arrived` ends
    /// the row. One someone picked stays while plays find nothing else of its quality, so the next
    /// ones look for it too. One someone goes back to from the source they had just picked puts back what the
    /// season played from.
    fn settle(
        &self,
        video: &VideoRef,
        played: SeasonSource,
        by: Chosen,
        here: &BTreeSet<TorrentId>,
        arrived: bool,
        failed: impl Fn(&SeasonSource) -> bool,
    ) {
        let mut picked_over = self.picked_over.lock().unwrap_or_else(PoisonError::into_inner);
        let season = (video.title.clone(), played.season);
        let settled = self.shelf.season_source(&video.title, played.season).and_then(|now| {
            let (source, outcome) = match now.filter(|now| now.season == played.season) {
                None => (Some(played), SeasonSourceOutcome::First),
                Some(now) if now.job == played.job => {
                    let picked = by == Chosen::Picked;
                    let misses = if arrived { 0 } else { now.misses };
                    let source = SeasonSource { misses, picked: now.picked || picked, ..now };
                    ((arrived || picked).then_some(source), SeasonSourceOutcome::Kept)
                }
                Some(now) if by == Chosen::Picked => {
                    picked_over.insert(season, now);
                    (Some(played), SeasonSourceOutcome::Picked)
                }
                Some(now) if by == Chosen::Back(now.job) && picked_over.contains_key(&season) => {
                    (picked_over.remove(&season), SeasonSourceOutcome::Returned)
                }
                Some(now) if off_pick(&now, &played.name) => (None, SeasonSourceOutcome::Passed),
                Some(now) => {
                    let misses = now.misses + u32::from(failed(&now));
                    if !now.pack
                        || !here.contains(&now.job)
                        || misses >= MISSES
                        || self.strikes(&[now.release, ReleaseId::Torrent(now.job)]) >= MISSES as usize
                    {
                        let picked = now.picked && Alike::of(&now.name, &played.name) != Alike::No;
                        (Some(SeasonSource { picked, ..played }), SeasonSourceOutcome::Replaced)
                    } else if misses > now.misses {
                        (Some(SeasonSource { misses, ..now }), SeasonSourceOutcome::Missed)
                    } else {
                        (None, SeasonSourceOutcome::Passed)
                    }
                }
            };
            metrics::season_source(outcome);
            let Some(source) = source else { return Ok(()) };
            if !matches!(outcome, SeasonSourceOutcome::Kept | SeasonSourceOutcome::Missed) {
                let name = torrential_core::text::sanitize(&source.name);
                log(&format!("season {} of {} plays from {name} from now on", source.season, video.title));
            }
            self.shelf.set_season_source(&video.title, &source, torrential_core::time::now())
        });
        if let Err(error) = settled {
            log(&format!("cannot note what {video} plays from: {}", error.message));
        }
    }

    /// Whether someone picked a source of `video`'s season in another quality than the release
    /// `name` has, so others are looked for before it plays.
    fn off_pick(&self, video: &VideoRef, name: &str) -> bool {
        let source = video.episode.and_then(|e| self.shelf.season_source(&video.title, e.season).ok().flatten());
        source.is_some_and(|source| off_pick(&source, name))
    }

    /// Notes how `release`'s files, now known, differ from its listing.
    pub fn listed(&self, release: &Release, metainfo: &super::metainfo::Metainfo, episode: Option<Episode>) {
        let mismatch = contents::mismatch(&release.name, release.size, metainfo, episode);
        self.contents.lock().unwrap_or_else(PoisonError::into_inner).insert(release.id, mismatch);
    }

    /// `video`'s sources in the order a play in `player` tries them and a list of sources shows
    /// them: the downloads in `jobs` that hold it, then the top of `ranked`. A download takes the
    /// place of the release of `ranked` it was found as. A download on this machine goes ahead of a
    /// release that is not, when `player` reuses it with `ffmpeg` there or not. Any other download
    /// that holds it comes after the top of `ranked`. A release that failed lately goes last, with
    /// why, one whose files differ from its listing goes after those that do not, and one lately too
    /// slow for another video after those that were not. Of the
    /// downloads, the one `user` last watched it from leads, so a source they switched to plays the
    /// next time too, even when its files differ from its listing. What the season plays from comes
    /// next, and releases of its quality lead the rest. Releases ranked below the top rarely play
    /// better, so neither shows them.
    pub fn line(
        &self,
        jobs: &[Job],
        video: &VideoRef,
        ranked: Vec<Release>,
        player: Player,
        ffmpeg: bool,
        user: Option<&UserId>,
    ) -> Vec<Release> {
        let here: BTreeSet<TorrentId> = jobs.iter().map(|job| job.id).collect();
        let failed = self.failed.lock().unwrap_or_else(PoisonError::into_inner);
        let failed_lately =
            |id: &ReleaseId| failed.get(&(*id, video.clone())).filter(|(at, _)| at.elapsed() < FAILED_FOR);
        let reuses = |release: &Release| player.reuses(Quality::parse(&release.name), ffmpeg);
        let contents = self.contents.lock().unwrap_or_else(PoisonError::into_inner);
        let reused =
            |release: &Release| matches!(release.id, ReleaseId::Torrent(id) if here.contains(&id)) && reuses(release);
        let watched = self.watched(user, &video.title).unwrap_or_default();
        let last = watched.iter().find(|watched| watched.video == *video).and_then(|watched| watched.release);
        let watched_last = |job: &Job| {
            let found_as = job.title.as_ref().and_then(|link| link.release);
            last.is_some_and(|last| last == ReleaseId::Torrent(job.id) || found_as == Some(last))
        };
        let (watched_last, others): (Vec<&Job>, Vec<&Job>) = jobs.iter().partition(|job| watched_last(job));
        let proven: HashSet<ReleaseId> = watched_last.iter().map(|job| ReleaseId::Torrent(job.id)).collect();
        let source = video.episode.and_then(|episode| {
            self.shelf.season_source(&video.title, episode.season).unwrap_or_else(|error| {
                log(&format!("cannot tell what {video} plays from: {}", error.message));
                None
            })
        });
        let shared = |id: &ReleaseId| {
            source.as_ref().is_some_and(|source| *id == source.release || *id == ReleaseId::Torrent(source.job))
        };
        let alike = |release: &Release| {
            let source = source
                .as_ref()
                .filter(|_| matches!(release.swarm, Some(Swarm::Strong | Swarm::Fair)) && reuses(release));
            source.map_or(Alike::No, |source| Alike::of(&source.name, &release.name))
        };
        // A release of the quality someone picked goes ahead of a download here of another, unless
        // something but its size for this screen speaks against it.
        let best = ranked.iter().map(|release| besides_fit(release.tier)).min();
        let of_pick = |release: &Release| {
            let fine = !matches!(release.swarm, None | Some(Swarm::Unknown)) && Some(besides_fit(release.tier)) == best;
            source.as_ref().is_some_and(|source| picks(source) && !off_pick(source, &release.name))
                && (fine || reused(release))
        };
        let mut found_as = HashSet::new();
        let held: Vec<Release> = watched_last
            .into_iter()
            .chain(others)
            .filter_map(|job| {
                let (release, found) = holding(job, video, &ranked)?;
                found_as.extend(found);
                Some(release)
            })
            .collect();
        let (first, other): (Vec<Release>, Vec<Release>) = held.into_iter().partition(|release| reused(release));
        let beyond: HashSet<ReleaseId> = other.iter().map(|release| release.id).collect();
        let mut seen = HashSet::new();
        let mut line: Vec<Release> = first
            .into_iter()
            .chain(
                ranked
                    .into_iter()
                    .enumerate()
                    .filter(|(rank, release)| {
                        *rank < MOST_CONSIDERED
                            || shared(&release.id)
                            || (*rank < 2 * MOST_CONSIDERED && of_pick(release))
                    })
                    .map(|(_, release)| release)
                    .filter(|release| !found_as.contains(&release.id)),
            )
            .chain(other)
            .filter(|release| seen.insert(release.id))
            .map(|release| Release {
                failed: failed_lately(&release.id).map(|(_, why)| why.clone()),
                mismatch: contents.get(&release.id).cloned().flatten(),
                ..release
            })
            .collect();
        line.sort_by_key(|release| {
            let (proven, shared) = (proven.contains(&release.id), shared(&release.id));
            let differs = release.mismatch.is_some() && !proven && !shared;
            let plays = reuses(release);
            // A download that plays here costs nothing to try, and any other goes after the rest.
            let tier = match (reused(release), beyond.contains(&release.id)) {
                (true, _) => 0,
                (false, true) => u16::MAX,
                (false, false) => release.tier,
            };
            (
                release.failed.is_some(),
                differs,
                release.failed.is_none() && strikes(&failed, &[release.id]) > 0,
                !proven && !of_pick(release),
                !reused(release),
                !(proven && plays),
                !(shared && plays),
                tier,
                alike(release),
            )
        });
        let failed_picks = line.iter().filter(|release| release.failed.is_some() && of_pick(release)).count();
        let ahead = PICK_TRIES.saturating_sub(failed_picks);
        let usable =
            |release: &Release| release.failed.is_none() && reused(release) && strikes(&failed, &[release.id]) == 0;
        if source.as_ref().is_some_and(picks)
            && let Some(at) = line.iter().position(usable).filter(|at| *at > ahead)
        {
            line[ahead..=at].rotate_right(1);
        }
        line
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

/// How near a release's quality is to that of the one its season plays from, the nearest first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Alike {
    /// The same resolution and range, from the same group.
    Group,
    Quality,
    No,
}

impl Alike {
    fn of(source: &str, release: &str) -> Alike {
        let (wanted, found) = (Quality::parse(source), Quality::parse(release));
        if wanted.resolution.is_none() || (wanted.resolution, wanted.hdr) != (found.resolution, found.hdr) {
            return Alike::No;
        }
        match (group(source), group(release)) {
            (Some(wanted), Some(found)) if wanted.eq_ignore_ascii_case(found) => Alike::Group,
            _ => Alike::Quality,
        }
    }
}

/// Whether someone picked `source`, or one it stands for, and its quality is known.
fn picks(source: &SeasonSource) -> bool {
    source.picked && Quality::parse(&source.name).resolution.is_some()
}

/// Whether the release `name` has another quality than `source`, which someone picked.
fn off_pick(source: &SeasonSource, name: &str) -> bool {
    picks(source) && Alike::of(&source.name, name) == Alike::No
}

/// The group that made a release, which its name ends with, as in `Show.S01.1080p.WEB.x264-GROUP`.
fn group(name: &str) -> Option<&str> {
    let (_, end) = name.rsplit_once('-')?;
    let end = end.split(|c: char| !c.is_alphanumeric()).next()?;
    Some(end).filter(|group| !group.is_empty())
}

type Failed = HashMap<(ReleaseId, VideoRef), (Instant, Skip)>;

/// Whether a source failed for its peers, not for what it holds.
fn slow(why: &Skip) -> bool {
    matches!(why, Skip::NoFileList { .. } | Skip::NoData { .. } | Skip::Stalled)
}

fn strikes(failed: &Failed, releases: &[ReleaseId]) -> usize {
    let lately = |(at, why): &(Instant, Skip)| slow(why) && at.elapsed() < FAILED_FOR;
    let videos: HashSet<&VideoRef> = failed
        .iter()
        .filter(|((release, _), why)| releases.contains(release) && lately(why))
        .map(|((_, video), _)| video)
        .collect();
    videos.len()
}

/// How a play came to its source, as far as the source of its season goes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Chosen {
    /// The engine chose it, or the person already played the video from it.
    Not,
    Picked,
    /// The person goes back to it from this download, which they had switched to.
    Back(TorrentId),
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
    let mut result = search(ctx, ctx.titles.query(&title, (ctx.preferences)(), Player::External).await?).await?;
    let jobs = ctx.owner.ask(|reply| Command::Status { refs: Vec::new(), reply }).await?;
    let ffmpeg = ctx.media.ffmpeg.converts();
    for release in &result.releases {
        if let ReleaseId::Torrent(id) = release.id
            && let Ok(Some(metainfo)) = ctx.owner.ask(|reply| Command::Cached { id, reply }).await
        {
            ctx.titles.listed(release, &metainfo, title.video.episode);
        }
    }
    let demoted: Vec<Release> = result.releases.iter().filter(|r| r.demoted.is_some()).cloned().collect();
    result.releases = ctx.titles.line(&jobs, &title.video, result.releases, Player::External, ffmpeg, user);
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
    use torrential_core::{InfoHash, JobStatus, Progress, Selection, TitleLink, Watched};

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
        }
    }

    #[test]
    fn sources_go_downloads_here_first_then_the_top_twelve_and_those_that_failed_lately_last_with_why() {
        let dir = tempfile::tempdir().unwrap();
        let titles = titles(&dir);
        let film = TitleLink { title: "tt0063350".parse().unwrap(), span: Span::Film, release: None };
        let night = video("tt0063350");
        titles.failed(release(2).id, &night, Skip::NoVideo);
        titles.failed(release(40).id, &night, Skip::NoData { waited_s: 30 });
        titles.failed(release(1).id, &video("tt0032138"), Skip::NoVideo);
        titles.failed(release(3).id, &night, Skip::NoVideo);
        titles.plays(release(3).id, &night, true);
        let jobs = [job(3, None), job(40, Some(film))];
        let line = |jobs: &[Job], video: &str, ranked: &[u8]| -> Vec<(u8, Option<Skip>)> {
            let ranked = ranked.iter().map(|n| release(*n)).collect();
            let line = titles.line(jobs, &video.parse().unwrap(), ranked, Player::External, false, None).into_iter();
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

        let source = SeasonSource {
            season: 1,
            release: release(90).id,
            job: TorrentId::from_bytes([90; 20]),
            name: "Harbor.Lights.S01.1080p.WEB.x264-ONE".into(),
            pack: true,
            picked: false,
            misses: 0,
        };
        titles.shelf.set_season_source(&"tt9999901".parse().unwrap(), &source, 1).unwrap();
        let named = |n: u8, quality: &str, tier: u16| Release {
            name: format!("Harbor.Lights.S01E02.{quality}.WEB.x264-{n}"),
            swarm: Some(Swarm::Strong),
            tier,
            ..release(n)
        };
        let ranked = vec![named(11, "720p", 0), named(13, "1080p", 0), named(12, "1080p", 1)];
        let line = titles.line(&[], &video("tt9999901:1:2"), ranked, Player::External, false, None);
        let ids: Vec<ReleaseId> = line.iter().map(|release| release.id).collect();
        assert_eq!(ids, [13, 11, 12].map(|n| release(n).id), "the quality leads only where nothing matters more");
    }

    #[test]
    fn a_season_leaves_its_pack_when_someone_picks_another_or_it_fails_twice_in_a_row() {
        let dir = tempfile::tempdir().unwrap();
        let titles = titles(&dir);
        let here: BTreeSet<TorrentId> = (1..=9).map(|n| TorrentId::from_bytes([n; 20])).collect();
        let id = |n: u8| TorrentId::from_bytes([n; 20]);
        let source = || titles.shelf.season_source(&"tt9999901".parse().unwrap(), 1).unwrap().unwrap().name;
        let settle = |video_ref: &str, n: u8, pack: bool, by: Chosen, failed: bool| {
            let video = video(video_ref);
            let season = video.episode.unwrap().season;
            let job = TorrentId::from_bytes([n; 20]);
            let release = ReleaseId::Torrent(job);
            let played = SeasonSource {
                season,
                release,
                job,
                name: format!("release {n}"),
                pack,
                picked: by == Chosen::Picked,
                misses: 0,
            };
            titles.settle(&video, played, by, &here, true, |_| failed);
            titles.shelf.season_source(&video.title, season).unwrap().unwrap().name
        };
        let play = |video_ref: &str, n: u8, pack: bool, picked: bool, failed: bool| {
            settle(video_ref, n, pack, if picked { Chosen::Picked } else { Chosen::Not }, failed)
        };
        assert_eq!(play("tt9999901:1:1", 1, false, false, false), "release 1");
        assert_eq!(play("tt9999901:1:2", 2, true, false, false), "release 2", "a pack follows a single episode");
        assert_eq!(play("tt9999901:1:3", 3, true, false, false), "release 2", "it did not fail");
        assert_eq!(play("tt9999901:1:3", 3, true, false, true), "release 2", "it failed once");
        assert_eq!(play("tt9999901:1:4", 2, true, false, false), "release 2", "and played since");
        assert_eq!(play("tt9999901:1:5", 3, true, false, true), "release 2");
        assert_eq!(play("tt9999901:1:6", 3, true, false, true), "release 3", "twice in a row");
        assert_eq!(play("tt9999901:2:1", 5, true, false, false), "release 5", "another season has its own");
        assert_eq!(play("tt9999901:1:7", 3, true, false, false), "release 3");
        assert_eq!(play("tt9999901:1:7", 4, false, true, false), "release 4", "someone picked it");
        play("tt9999901:1:8", 20, true, true, false);
        assert_eq!(play("tt9999901:1:9", 6, true, false, false), "release 6", "20 is not here any more");

        play("tt9999901:1:1", 7, true, true, false);
        assert_eq!(settle("tt9999901:1:1", 8, true, Chosen::Back(id(5)), false), "release 7", "7 was not left");
        settle("tt9999901:1:1", 8, true, Chosen::Back(id(7)), false);
        assert_eq!(source(), "release 6", "who picked 7 went back, so the season does too");

        for episode in ["tt9999901:1:2", "tt9999901:1:3"] {
            assert_eq!(play(episode, 9, true, false, false), "release 6");
            titles.failed(ReleaseId::Torrent(id(6)), &video(episode), Skip::Stalled);
        }
        assert_eq!(play("tt9999901:1:4", 9, true, false, false), "release 9", "6 failed for others twice");
    }

    #[test]
    fn the_quality_someone_picked_is_looked_for_until_they_pick_another() {
        let dir = tempfile::tempdir().unwrap();
        let titles = titles(&dir);
        let source = |n: u8, quality: &str, pack: bool, picked: bool| SeasonSource {
            season: 1,
            release: release(n).id,
            job: TorrentId::from_bytes([n; 20]),
            name: format!("Harbor.Lights.{quality}.WEB.x264-{n}"),
            pack,
            picked,
            misses: 0,
        };
        let here: BTreeSet<TorrentId> = [1, 2].map(|n| TorrentId::from_bytes([n; 20])).into();
        let settle = |episode: &str, played: SeasonSource| {
            let by = if played.picked { Chosen::Picked } else { Chosen::Not };
            titles.settle(&video(episode), played, by, &here, true, |_| false);
            titles.shelf.season_source(&"tt9999901".parse().unwrap(), 1).unwrap().unwrap()
        };
        let pack = source(1, "720p", true, false);
        settle("tt9999901:1:1", pack.clone());
        settle("tt9999901:1:1", source(2, "1080p", false, true));
        assert!(titles.off_pick(&video("tt9999901:1:2"), &pack.name));
        let next = settle("tt9999901:1:2", source(3, "1080p", false, false));
        assert_eq!((next.job, next.picked), (TorrentId::from_bytes([3; 20]), true), "the next one stands for the pick");
        for episode in ["tt9999901:1:3", "tt9999901:1:4", "tt9999901:1:5"] {
            assert_eq!(settle(episode, pack.clone()), next, "nothing in 1080p was found, and the next one looks again");
        }
        let season = TitleLink { title: "tt9999901".parse().unwrap(), span: Span::Season(1), release: None };
        let line = |ranked: Vec<Release>| -> Vec<ReleaseId> {
            let jobs = [Job { name: Some(pack.name.clone()), ..job(1, Some(season.clone())) }];
            let line = titles.line(&jobs, &video("tt9999901:1:6"), ranked, Player::External, false, None);
            line.into_iter().map(|release| release.id).collect()
        };
        let found = |n: u8, quality: &str| Release {
            name: format!("Harbor.Lights.S01E06.{quality}.WEB.x264-{n}"),
            swarm: Some(Swarm::Fair),
            ..release(n)
        };
        assert_eq!(line(vec![found(5, "720p"), found(6, "1080p")]), [6, 1, 5].map(|n| release(n).id));
        let many = vec![found(6, "1080p"), found(7, "1080p"), found(8, "1080p")];
        assert_eq!(line(many), [6, 7, 1, 8].map(|n| release(n).id), "the pack here waits for two at most");
        assert_eq!(line(vec![found(5, "720p")]), [1, 5].map(|n| release(n).id), "only 720p is left");
        let again = settle("tt9999901:1:6", SeasonSource { picked: true, ..pack.clone() });
        assert_eq!(again.job, pack.job);
        assert!(!titles.off_pick(&video("tt9999901:1:7"), &pack.name), "720p was picked now");
    }

    #[test]
    fn a_source_gets_a_strike_for_each_video_it_was_too_slow_for_until_it_sends_one() {
        let dir = tempfile::tempdir().unwrap();
        let titles = titles(&dir);
        let (pack, stalled) = (ReleaseId::Torrent(TorrentId::from_bytes([1; 20])), Skip::NoData { waited_s: 30 });
        titles.failed(pack, &video("tt9999901:1:1"), stalled.clone());
        titles.failed(pack, &video("tt9999901:1:1"), stalled.clone());
        titles.failed(pack, &video("tt9999901:1:2"), Skip::NoVideo);
        assert_eq!(titles.strikes(&[pack]), 1, "slow for one, and it lacks the other");
        titles.failed(pack, &video("tt9999901:1:3"), stalled);
        assert_eq!(titles.strikes(&[pack]), 2);
        titles.plays(pack, &video("tt9999901:1:4"), false);
        assert_eq!(titles.strikes(&[pack]), 2, "that one was here already");
        titles.plays(pack, &video("tt9999901:1:4"), true);
        assert_eq!(titles.strikes(&[pack]), 0);
        assert_eq!(titles.failed.lock().unwrap().len(), 1, "it still lacks the second");
    }

    #[test]
    fn an_episode_its_season_source_lacks_plays_in_the_same_quality_and_from_the_same_group() {
        let of = |release: &str| Alike::of("Harbor.Lights.S01E01.1080p.WEB.x264-ONE", release);
        assert_eq!(of("Harbor.Lights.S01E02.1080p.WEB.x264-one"), Alike::Group);
        assert_eq!(of("Harbor.Lights.S01E02.1080p.WEB.x264-ONE[site]"), Alike::Group);
        assert_eq!(of("Harbor.Lights.S01E02.1080p.WEB.x264-TWO"), Alike::Quality);
        assert_eq!(of("Harbor.Lights.S01E02.720p.WEB.x264-ONE"), Alike::No);
        assert_eq!(of("Harbor.Lights.S01E02.1080p.HDR10.WEB.x265-ONE"), Alike::No);
        assert_eq!(Alike::of("Harbor Lights", "Harbor Lights"), Alike::No, "neither names its quality");
        assert!(Alike::Group < Alike::Quality && Alike::Quality < Alike::No);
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
        };
        let jobs =
            [job(50, "Night.1968.720p", by_link), job(6, "NightOfTheLivingDeadwithSpanishSubtitles_595", by_hash)];
        let line = titles.line(&jobs, &video("tt0063350"), ranked, Player::External, false, None);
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
