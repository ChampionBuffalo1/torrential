//! Fetching the start of a show's next episode while the current one ends, so Up next starts at
//! once.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::{Duration, Instant};

use serde::Serialize;
use tokio::task::AbortHandle;
use torrential_core::metrics::{self, PrefetchOutcome, PrefetchSwitch};
use torrential_core::title::{Span, title_name};
use torrential_core::watching::{FINISHED_SHARE, FINISHED_WITHIN, Watched, following};
use torrential_core::{Player, Plays, TorrentId, VideoRef};

use super::super::accounts::UserId;
use super::super::book::Hidden;
use super::super::ctx::Ctx;
use super::super::downloads;
use super::super::owner::plays::Destination;
use super::super::owner::{Command, MetaTarget};
use super::attempt::{self, Outcome, PlayTitle, Why};
use crate::log::log;
use crate::playback::media::RUNTIME_BYTES;

/// How long a prefetch goes on trying sources, and waits for the play on screen to have its file.
pub const BUDGET: Duration = Duration::from_secs(30 * 60);
/// How long a prefetch looks for the quality the season should play in before it takes another.
pub const QUALITY_WITHIN: Duration = Duration::from_secs(2 * 60);
/// The share played at which a held pack's next file starts downloading when config.yaml leaves
/// search prefetch off.
const WARM_AT: u8 = 90;
/// Seconds of the next episode's start a prefetch fetches: enough to start at once, with the rest
/// of the file coming as it plays.
const HEAD_SECONDS: u64 = 20;
/// The head over the runtime's average share, in percent, for a start that runs richer than the
/// average and for the container's header.
const HEAD_MARGIN_PERCENT: u64 = 150;
/// The least of a file's start a prefetch fetches, for a short or thin file.
const HEAD_FLOOR: u64 = 8 << 20;
/// An episode's runtime when the catalog does not know it.
const RUNTIME_MIN: u32 = 45;
/// How many times a prefetch leaves a source whose start or end does not come.
const SWITCHES: usize = 3;
/// How often a prefetch looks whether its bytes are here.
const LOOK_EVERY: Duration = Duration::from_secs(1);

/// How the play a prefetch follows ran: the next episode is ranked and checked for the same
/// screen, and does not slow the file on screen.
#[derive(Clone)]
pub struct Seed {
    pub player: Player,
    pub plays: Plays,
    pub hidden: Hidden,
    pub job: TorrentId,
    pub file: u32,
    /// What of the series the download holds, so a pack can warm the next episode.
    pub span: Span,
}

/// What the player shows of the next episode.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct UpNext {
    pub video: VideoRef,
    pub state: NextState,
    /// Bytes a second, while fetching.
    pub rate: u64,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub enum NextState {
    Fetching,
    Ready,
    None,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Stage {
    Looking,
    Fetching(TorrentId),
    Ready,
    Failed,
}

struct Running {
    next: Option<VideoRef>,
    stage: Stage,
    task: Option<AbortHandle>,
}

impl Running {
    fn cancel(&mut self) {
        let Some(task) = self.task.take() else { return };
        task.abort();
        if matches!(self.stage, Stage::Looking | Stage::Fetching(_)) {
            metrics::prefetch(PrefetchOutcome::Cancelled);
        }
    }
}

#[derive(Default)]
struct State {
    seeds: HashMap<(UserId, VideoRef), Seed>,
    fired: HashSet<(UserId, VideoRef)>,
    running: HashMap<UserId, Running>,
}

pub struct Prefetch {
    ctx: Weak<Ctx>,
    /// Whether a prefetch of an episode no download here covers searches for its sources.
    search: bool,
    /// The percent played that starts fetching the next episode's start.
    warm_at: u8,
    /// How long before an episode ends, or from its credits when they start earlier, the player
    /// shows Up next. Time left, not a share, so it comes at the same point in a short episode and
    /// a long one.
    card_before: Duration,
    state: Mutex<State>,
}

impl Prefetch {
    pub fn new(ctx: Weak<Ctx>, at: Option<u8>, card_before: Duration) -> Self {
        Self { ctx, search: at.is_some(), warm_at: at.unwrap_or(WARM_AT), card_before, state: Mutex::default() }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `user` plays the episode `video` as `seed` says. Watching it to the end again fetches
    /// the next one again.
    pub fn seed(&self, user: &UserId, video: &VideoRef, seed: Seed) {
        if video.episode.is_none() {
            return;
        }
        let key = (user.clone(), video.clone());
        let mut state = self.state();
        state.seeds.retain(|(owner, _), _| owner != user);
        state.fired.retain(|(owner, _)| owner != user);
        state.seeds.insert(key, seed);
    }

    /// `user` is where `watched` says: past the share, the next episode's start starts coming,
    /// once.
    pub fn saved(&self, user: &UserId, watched: &Watched) {
        if !past(watched, self.warm_at) {
            return;
        }
        let key = (user.clone(), watched.video.clone());
        let mut state = self.state();
        let Some(seed) = state.seeds.get(&key).cloned() else { return };
        // With search prefetch off, only a pack can hold the next episode.
        if !self.search && matches!(seed.span, Span::Film | Span::Episode(_)) {
            metrics::prefetch(PrefetchOutcome::Skipped);
            return;
        }
        if !state.fired.insert(key) {
            return;
        }
        let Some(ctx) = self.ctx.upgrade() else { return };
        let (user, from) = (user.clone(), watched.video.clone());
        let task = tokio::spawn(fetch(ctx, user.clone(), from, seed)).abort_handle();
        let running = Running { next: None, stage: Stage::Looking, task: Some(task) };
        if let Some(mut old) = state.running.insert(user, running) {
            old.cancel();
        }
    }

    /// A play of `video` by `user` starts: a prefetch of it still under way stops, and the play
    /// finds whatever it got.
    pub fn cancel(&self, user: &UserId, video: &VideoRef) {
        let mut state = self.state();
        let Some(running) = state.running.get_mut(user) else { return };
        if running.next.as_ref() == Some(video) {
            running.cancel();
        }
    }

    /// What the player shows of the episode after `watched`, once it nears its end: `None` before
    /// that, for a film, and after the last aired episode.
    pub async fn up_next(&self, ctx: &Ctx, user: &UserId, watched: &Watched) -> Option<UpNext> {
        let episode = watched.video.episode?;
        if !ending(watched, self.card_before) {
            return None;
        }
        let details = ctx.titles.catalog.title(&watched.video.title).await.ok()?;
        let next = following(&details, episode, torrential_core::time::now())?;
        let video = VideoRef { title: watched.video.title.clone(), episode: Some(next) };
        let stage = {
            let state = self.state();
            state.running.get(user).filter(|running| running.next.as_ref() == Some(&video)).map(|running| running.stage)
        };
        let (state, rate) = match stage {
            Some(Stage::Ready) => (NextState::Ready, 0),
            Some(Stage::Looking) => (NextState::Fetching, 0),
            Some(Stage::Fetching(id)) => {
                let jobs = ctx.owner.ask(|reply| Command::Status { refs: vec![id.to_hex()], reply }).await;
                (
                    NextState::Fetching,
                    jobs.ok().and_then(|jobs| jobs.first().map(|job| job.progress.down_rate)).unwrap_or(0),
                )
            }
            Some(Stage::Failed) | None => (NextState::None, 0),
        };
        Some(UpNext { video, state, rate })
    }

    fn note(&self, user: &UserId, change: impl FnOnce(&mut Running)) {
        if let Some(running) = self.state().running.get_mut(user) {
            change(running);
        }
    }
}

/// Whether `watched` is within `before` of its end, or in its credits.
fn ending(watched: &Watched, before: Duration) -> bool {
    watched.duration.filter(|duration| *duration > 0.0).is_some_and(|duration| {
        let credits = (duration * FINISHED_SHARE).max(FINISHED_WITHIN);
        duration - watched.position <= credits.max(before.as_secs_f64())
    })
}

fn past(watched: &Watched, percent: u8) -> bool {
    watched
        .duration
        .filter(|duration| *duration > 0.0)
        .is_some_and(|duration| watched.position / duration >= f64::from(percent) / 100.0)
}

/// The bytes of a file's start that play about `HEAD_SECONDS`, by the episode's runtime.
pub fn head_bytes(size: u64, runtime_min: Option<u32>) -> u64 {
    let runtime = u64::from(runtime_min.filter(|min| *min > 0).unwrap_or(RUNTIME_MIN)) * 60;
    let share = size.saturating_mul(HEAD_SECONDS * HEAD_MARGIN_PERCENT) / (runtime * 100);
    share.max(HEAD_FLOOR).min(size)
}

/// The bytes a second a file of `size` plays at on average.
pub fn rate(size: u64, runtime_min: Option<u32>) -> u64 {
    size / (u64::from(runtime_min.filter(|min| *min > 0).unwrap_or(RUNTIME_MIN)) * 60)
}

/// Asks the engine for the first `head` bytes of `file` and its last bytes, and for nothing
/// more of it.
pub fn fetch_head(ctx: &Ctx, id: TorrentId, file: u32, head: u64, size: u64) {
    let tail = size.min(RUNTIME_BYTES);
    ctx.engine.run(move |engine| {
        let _ = engine.want_range(id, file, 0, head);
        let _ = engine.want_range(id, file, size - tail, tail);
    });
}

/// How much of the first `head` bytes of `file`, and of its last bytes, is on disk without a gap,
/// asking peers for the rest.
async fn written(ctx: &Ctx, id: TorrentId, file: u32, head: u64, size: u64) -> (u64, u64) {
    let tail = size.min(RUNTIME_BYTES);
    ctx.engine
        .ask(move |engine| Ok((engine.want_range(id, file, 0, head)?, engine.want_range(id, file, size - tail, tail)?)))
        .await
        .unwrap_or_default()
}

/// Whether the first `head` bytes of `file` and its last bytes are on disk, asking peers for
/// those that are not.
pub async fn here(ctx: &Ctx, id: TorrentId, file: u32, head: u64, size: u64) -> bool {
    let (start, end) = written(ctx, id, file, head, size).await;
    start >= head && end >= size.min(RUNTIME_BYTES)
}

/// Whether download `id` is held to a trickle for the play on screen, so its pace says nothing of
/// its peers.
pub async fn held_back(ctx: &Ctx, id: TorrentId) -> bool {
    ctx.owner.ask(|reply| Command::Trickled { id, reply }).await.unwrap_or(false)
}

/// Waits until neither end of `file` has grown for as long as a prefetch waits on one source.
async fn stuck(ctx: &Ctx, id: TorrentId, file: u32, head: u64, size: u64) {
    let within = ctx.titles.timing.prefetch_stuck;
    let every = LOOK_EVERY.min(within);
    let (mut before, mut still) = ((0, 0), Duration::ZERO);
    while still < within {
        tokio::time::sleep(every).await;
        let now = written(ctx, id, file, head, size).await;
        if now != before {
            (before, still) = (now, Duration::ZERO);
        } else if !held_back(ctx, id).await {
            still += every;
        }
    }
}

/// Waits until `file` of download `id`, the one on screen, is all here, so the next file of the
/// same pack does not take its peers.
pub async fn after(ctx: &Ctx, id: TorrentId, file: u32, size: u64) {
    loop {
        let progress = ctx.engine.ask(move |engine| engine.file_progress(id)).await;
        match progress.ok().and_then(|files| files.get(file as usize).copied()) {
            Some(bytes) if bytes < size => tokio::time::sleep(LOOK_EVERY).await,
            _ => return,
        }
    }
}

/// Plays the episode after `from` as a prefetch for `user`, then waits for its start to be here
/// and pauses its download. A source whose start or end is stuck goes on while another is tried,
/// and the first to have both is the one.
async fn fetch(ctx: Arc<Ctx>, user: UserId, from: VideoRef, seed: Seed) {
    let prefetch = &ctx.titles.prefetch;
    let fail = |why: String| {
        log(&why);
        metrics::prefetch(PrefetchOutcome::Failed);
        prefetch.note(&user, |running| running.stage = Stage::Failed);
    };
    if ctx.playing.open().is_err() {
        return fail(format!("the next episode after {from} is not fetched ahead while torrential updates"));
    }
    let Some(episode) = from.episode else { return };
    let details = match ctx.titles.catalog.title(&from.title).await {
        Ok(details) => details,
        Err(error) => return fail(format!("cannot tell which episode follows {from}: {error}")),
    };
    let Some(next) = following(&details, episode, torrential_core::time::now()) else {
        metrics::prefetch(PrefetchOutcome::Skipped);
        return;
    };
    if !prefetch.search && !seed.span.covers(Some(next)) {
        metrics::prefetch(PrefetchOutcome::Skipped);
        return;
    }
    let video = VideoRef { title: from.title.clone(), episode: Some(next) };
    let name = title_name(&details.card, Some(next));
    prefetch.note(&user, |running| running.next = Some(video.clone()));
    if prefetch.search {
        ctx.web.segments.warm(video.clone());
    }
    log(&format!("fetching the start of {name} ahead"));
    let ask = PlayTitle {
        video,
        pin: None,
        replace: None,
        leaving: None,
        why: None,
        player: seed.player,
        plays: seed.plays,
        to: Destination::Plays,
        hidden: seed.hidden,
        user: Some(user.clone()),
        held_only: !prefetch.search,
    };
    let beside = (seed.job, seed.file);
    let (mut id, mut file) = match attempt::prefetch(&ctx, ask.clone(), beside).await {
        Outcome::Played(played) => (played.job, played.file),
        Outcome::Failed { error, .. } => return fail(format!("the start of {name} was not fetched ahead: {error}")),
    };
    let deadline = Instant::now() + BUDGET;
    let mut switches = 0;
    loop {
        prefetch.note(&user, |running| running.stage = Stage::Fetching(id));
        let size = match downloads::metadata(&ctx, MetaTarget::Job(id), deadline).await {
            Ok(info) => info.metainfo.files[file as usize].size,
            Err(error) => return fail(format!("the start of {name} was not fetched ahead: {error}")),
        };
        let head = head_bytes(size, details.runtime_min);
        let comes = async {
            while !here(&ctx, id, file, head, size).await {
                tokio::time::sleep(LOOK_EVERY).await;
            }
        };
        let another = async {
            if switches < SWITCHES {
                stuck(&ctx, id, file, head, size).await;
                log(&format!("the start of {name} is stuck, so another source is looked for"));
                let ask = PlayTitle { replace: Some(id), why: Some(Why::Stalled), ..ask.clone() };
                if let Outcome::Played(played) = attempt::prefetch(&ctx, ask, beside).await {
                    metrics::prefetch_switch(PrefetchSwitch::Switched);
                    return (played.job, played.file);
                }
                metrics::prefetch_switch(PrefetchSwitch::NoOther);
            }
            std::future::pending().await
        };
        tokio::select! {
            () = comes => break,
            next = another => {
                (id, file) = next;
                switches += 1;
            }
            () = tokio::time::sleep_until(deadline.into()) => {
                return fail(format!("the start of {name} did not come in time"));
            }
        }
    }
    prefetch.note(&user, |running| running.stage = Stage::Ready);
    metrics::prefetch(PrefetchOutcome::Ready);
    log(&format!("the start of {name} is here"));
    while Instant::now() < deadline {
        if ctx.owner.ask(|reply| Command::Prefetched { id, reply }).await.unwrap_or(true) {
            return;
        }
        tokio::time::sleep(LOOK_EVERY).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn up_next_shows_a_minute_before_the_end_or_from_the_credits() {
        let at = |position: f64, duration: f64| {
            let video = "tt0898266:1:6".parse().unwrap();
            ending(
                &Watched { video, position, duration: Some(duration), release: None, at: 0 },
                Duration::from_secs(60),
            )
        };
        assert!(!at(1170.0, 1231.0), "61 s left of a sitcom");
        assert!(at(1171.0, 1231.0), "60 s left of a sitcom");
        assert!(!at(3480.0, 3600.0), "two minutes left of a drama");
        assert!(at(3492.0, 3600.0), "a drama's credits, the last 3%, start before its last minute");
    }

    #[test]
    fn a_prefetch_fetches_about_twenty_seconds_of_the_start_and_never_less_than_8_mib() {
        const MB: u64 = 1_000_000;
        assert_eq!(head_bytes(300 * MB, Some(44)), HEAD_FLOOR, "a small file gets the floor");
        assert_eq!(head_bytes(2_500 * MB, Some(44)), 2_500 * MB * 60 / (44 * 60 * 2));
        assert_eq!(head_bytes(2_500 * MB, None), head_bytes(2_500 * MB, Some(45)), "45 min when unknown");
        assert_eq!(head_bytes(4 * MB, Some(5)), 4 * MB, "never more than the file");
    }
}
