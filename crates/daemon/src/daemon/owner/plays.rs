//! torrential's own folder for plays. Each play downloads into a folder of its own inside it.
//! Plays no one streams stop downloading, the plays watched longest ago leave once the folder is
//! over its limit, and torrential deletes only inside it, unless the person asks.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use tokio::sync::oneshot;
use torrential_core::metrics::{self, DiskKind, PlaysEvictionReason};
use torrential_core::protocol::{Change, ChangeResult, Kept};
use torrential_core::{Error, TorrentId};

use super::super::accounts::UserId;
use super::super::book::{Home, Identity, Intent, JobEntry, Observed, Play};
use super::super::files;
use super::super::store::{Store, Tombstone};
use super::deleter::{Deleter, Disposal, Doom, InUse};
use super::reach::Reach;
use super::{Finish, Owner, Removing, Reply, Shelving, Switch, now};
use crate::disk::{Space, reserve};
use crate::log::log;

/// How long a play no one streams keeps downloading. Long enough that a break, or a phone that
/// locked, comes back to a play still downloading. Short enough that a film left after a few
/// minutes soon stops taking bandwidth and disk.
pub const IDLE_AFTER: Duration = Duration::from_secs(10 * 60);

/// How long a play the person switched away from keeps downloading once no one streams it. A
/// player asks for a file a range at a time, so a moment without a stream is not the end of it.
const LEFT_AFTER: Duration = Duration::from_secs(10);

/// A play streamed this long after its player went to another source is watched by someone else.
const BACK_AFTER: Duration = Duration::from_secs(60);

/// How often the owner looks for plays to pause or to take out of the plays folder.
const TEND_EVERY: Duration = Duration::from_secs(1);

/// The plays folder and its limits.
#[derive(Clone, Debug)]
pub struct Plays {
    pub root: PathBuf,
    /// The most the plays that may leave take up before those watched longest ago leave.
    pub max: u64,
    /// How long a play no one streams keeps downloading.
    pub idle_after: Duration,
    /// Whether the plays of saved titles are kept: never paused, removed or counted towards `max`.
    pub keep_saved: bool,
    /// Whether a new play larger than `max` is refused.
    pub refuse_oversized: bool,
}

/// What the plays folder holds.
pub struct Room {
    pub folder: PathBuf,
    pub max: u64,
    /// What its disk has free past the reserve, unless the disk does not answer.
    pub free: Option<u64>,
    pub plays: Vec<Held>,
}

/// A play the plays folder holds.
pub struct Held {
    pub id: TorrentId,
    pub bytes: u64,
    /// An incognito session started it.
    pub incognito: bool,
    /// Its idle clock: when it started, or later when someone opened a stream of it or resumed it.
    pub watched_at: SystemTime,
}

/// Where a play's new download goes. A play that joins a download leaves it where it is.
#[derive(Clone, Debug)]
pub enum Destination {
    /// A new folder in the plays folder.
    Plays,
    /// This folder, or the downloads folder.
    Folder(Option<PathBuf>),
}

/// A play's share of the plays folder, for choosing which plays leave.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Share {
    pub id: TorrentId,
    pub bytes: u64,
    pub watched_at: SystemTime,
    /// Someone streams it, or a title play is testing it.
    pub busy: bool,
    /// Started from a link or in incognito, so off the Downloads page.
    pub hidden: bool,
    /// Its only player watches another source that holds all it does.
    pub switched: bool,
}

/// An episode of a pack that everyone who started it finished.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Watched {
    pub id: TorrentId,
    pub file: u32,
    pub bytes: u64,
    pub watched_at: SystemTime,
    pub hidden: bool,
}

/// What leaves the plays folder to make room.
#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct Leaving {
    pub plays: Vec<TorrentId>,
    /// Watched episodes of packs that stay.
    pub episodes: Vec<Watched>,
}

/// What leaves so the rest fit in `max`: plays switched from first, then hidden ones, then the others and `episodes`, each
/// watched longest ago first. A busy play never leaves, and neither does the one watched last, so
/// a play larger than `max` still plays outside server mode and is there to go on with. Its
/// watched episodes may.
pub fn leaving(mut shares: Vec<Share>, episodes: Vec<Watched>, max: u64) -> Leaving {
    let mut total: u64 = shares.iter().map(|s| s.bytes).sum();
    if let Some(last) = shares.iter().max_by_key(|s| (s.watched_at, s.id)).map(|s| s.id) {
        shares.retain(|s| s.id != last);
    }
    enum One {
        Play(Share),
        Episode(Watched),
    }
    let mut line: Vec<_> = shares
        .into_iter()
        .filter(|s| !s.busy)
        .map(|s| ((!s.switched, !s.hidden, s.watched_at, s.id, None), One::Play(s)))
        .chain(episodes.into_iter().map(|e| ((true, !e.hidden, e.watched_at, e.id, Some(e.file)), One::Episode(e))))
        .collect();
    line.sort_by_key(|(place, _)| *place);
    let mut leaving = Leaving::default();
    for (_, one) in line {
        if total <= max {
            break;
        }
        match one {
            One::Play(share) => {
                let gone: u64 = leaving.episodes.iter().filter(|e| e.id == share.id).map(|e| e.bytes).sum();
                total = total.saturating_sub(share.bytes.saturating_sub(gone));
                leaving.episodes.retain(|e| e.id != share.id);
                leaving.plays.push(share.id);
            }
            One::Episode(episode) if leaving.plays.contains(&episode.id) => {}
            One::Episode(episode) => {
                total = total.saturating_sub(episode.bytes);
                leaving.episodes.push(episode);
            }
        }
    }
    leaving
}

/// What the owner keeps track of for plays and deletions.
pub struct Tending {
    deleter: Deleter,
    /// The folder and the files of each download taken off the list that the engine has yet to
    /// let go of.
    letting_go: BTreeMap<TorrentId, (PathBuf, Vec<PathBuf>)>,
    /// Plays leaving the plays folder, on the list until the engine lets go of them, and when
    /// each may leave.
    leaving: BTreeMap<TorrentId, Instant>,
    /// Plays the person switched away from, until one is played again.
    left: BTreeMap<TorrentId, Left>,
    /// `rm`s that answer once their deletions are done.
    removals: Vec<Removal>,
    tended_at: Option<Instant>,
    /// Why no play may leave the plays folder now, once said.
    refused: Option<String>,
    /// Watched episodes that could not leave their pack.
    kept: BTreeSet<(TorrentId, u32)>,
    unpunched: bool,
}

impl Tending {
    pub fn new(deleter: Deleter) -> Self {
        Self {
            deleter,
            letting_go: BTreeMap::new(),
            leaving: BTreeMap::new(),
            left: BTreeMap::new(),
            removals: Vec::new(),
            tended_at: None,
            refused: None,
            kept: BTreeSet::new(),
            unpunched: false,
        }
    }

    /// Whether an episode can leave its pack here.
    pub(super) fn punches(&self) -> bool {
        self.deleter.punches && !self.unpunched
    }

    /// The room of an episode could not be freed, so from now on only whole plays leave.
    pub(super) fn unpunched(&mut self) {
        self.unpunched = true;
    }

    pub(super) fn punch(
        &self,
        dir: &Path,
        made: Identity,
        inside: &Path,
        bytes: std::ops::Range<u64>,
    ) -> Result<(), Error> {
        self.deleter.punch(dir, made, inside, bytes)
    }

    /// Never tries again to take `file` out of `id`.
    pub(super) fn keep(&mut self, id: TorrentId, file: u32) {
        self.kept.insert((id, file));
    }

    pub(super) fn kept(&self, id: TorrentId, file: u32) -> bool {
        self.kept.contains(&(id, file))
    }

    /// Refuses a folder the person chose inside the plays folder. `lineage` is the folder's lineage.
    pub(super) fn outside_plays(&self, dir: &Path, lineage: std::io::Result<Vec<Identity>>) -> Result<(), Error> {
        self.deleter.outside_plays(dir, lineage)
    }

    /// Puts the removal of a download on record, with what of it is to be deleted.
    pub(super) fn remove(
        &mut self,
        store: &mut Store,
        tombstone: &Tombstone,
        doom: Option<Doom>,
        reach: &Reach,
    ) -> Result<(), Error> {
        self.deleter.remove(store, tombstone, doom, reach)
    }

    /// The person switched from `id` to another source.
    pub(super) fn left(&mut self, id: TorrentId, for_good: Option<Switch>) {
        self.left.insert(id, Left { at: Instant::now(), for_good });
    }

    /// Someone streams `id`: long after the switch, it is not the player that left it.
    fn streamed(&mut self, id: TorrentId) {
        if let Some(left) = self.left.get_mut(&id).filter(|left| left.at.elapsed() >= BACK_AFTER) {
            left.for_good = None;
        }
    }

    /// The engine has yet to let go of a removed download, whose folder and files are these.
    pub(super) fn letting_go(&mut self, id: TorrentId, writes: (PathBuf, Vec<PathBuf>)) {
        self.letting_go.insert(id, writes);
    }

    /// The engine let go of a removed download.
    pub(super) fn let_go(&mut self, id: TorrentId) {
        self.letting_go.remove(&id);
    }
}

/// A play the person switched away from.
struct Left {
    at: Instant,
    /// The switch, while the play may leave the plays folder for it.
    for_good: Option<Switch>,
}

/// An `rm` waiting for its deletions.
struct Removal {
    waiting: BTreeSet<TorrentId>,
    changes: Vec<Change>,
    deadline: Instant,
    reply: Reply<Vec<Change>>,
}

impl Owner {
    /// The folder and the home of a new download a play makes. A play into the plays folder
    /// gets a new folder of its own.
    pub(super) fn destination(&self, id: TorrentId, to: Destination) -> Result<(Option<PathBuf>, Home), Error> {
        match to {
            Destination::Folder(dir) => Ok((dir, Home::Folder)),
            Destination::Plays => {
                let (dir, folder) = self.tending.deleter.make_play(id)?;
                Ok((Some(dir), Home::Plays(Play { watched_at: SystemTime::now(), by_hand: false, folder })))
            }
        }
    }

    /// Removes the folder `destination` made for a play that did not start. Nothing is in it.
    pub(super) fn unmade(&self, dir: Option<&Path>, home: Home) {
        if let (Some(dir), Home::Plays(_)) = (dir, home) {
            self.tending.deleter.unmake_play(dir);
        }
    }

    /// What removing `job` leaves to delete: a play's folder always, and the files of a download
    /// in a folder the person chose as `files` says.
    pub(super) fn doom(&self, job: &JobEntry, files: Disposal) -> Option<Doom> {
        let outright = files == Disposal::Delete;
        match job.record.home {
            Home::Plays(play) => {
                Some(Doom::Play { dir: job.record.dir.clone(), folder: play.folder, bytes: self.play_bytes(job) })
            }
            Home::Folder if files != Disposal::Keep => {
                let (metainfo, wanted) = (job.metainfo.as_deref()?, job.wanted()?);
                let chosen = metainfo.files.iter().zip(wanted).filter(|(_, wanted)| *wanted);
                let files = chosen.map(|(file, _)| files::relative(metainfo, file)).collect();
                Some(Doom::Files { dir: files::on_disk(&job.record.dir), files, outright })
            }
            Home::Folder => None,
        }
    }

    /// Someone pressed play on `id`. A play is watched now, and one played to keep is the
    /// person's.
    pub(super) fn pressed_play(&mut self, id: TorrentId, finish: Finish) -> Result<(), Error> {
        self.tending.left.remove(&id);
        if finish == Finish::Prefetch {
            return Ok(());
        }
        self.watched_now(id);
        if finish == Finish::Keep {
            return self.keep_play(id);
        }
        Ok(())
    }

    /// Makes a play the person's, as one they started by hand, so it never leaves the plays
    /// folder or stops by itself. It is theirs from now on even when that cannot be put on
    /// record, until the engine stops. It is put on record each time, so a record that failed
    /// before is made now.
    pub(super) fn keep_play(&mut self, id: TorrentId) -> Result<(), Error> {
        let Some(job) = self.jobs.get_mut(&id) else { return Ok(()) };
        let Home::Plays(play) = &mut job.record.home else { return Ok(()) };
        play.by_hand = true;
        self.store.by_hand(id).map_err(|error| {
            let message = format!(
                "{} is yours now, but the engine cannot note that, so it may leave the plays folder once the engine \
                 starts again: {}",
                self.named(id),
                error.message
            );
            Error { message, ..error }
        })
    }

    /// Starts the idle clock again for the plays a `resume` resumed.
    pub(super) fn touch_plays(&mut self, changes: &[Change]) {
        for change in changes.iter().filter(|change| change.result == ChangeResult::Resumed) {
            if let Ok(id) = change.id.parse() {
                self.watched_now(id);
            }
        }
    }

    pub(super) fn watched_now(&mut self, id: TorrentId) {
        let Some(job) = self.jobs.get_mut(&id) else { return };
        let Home::Plays(play) = &mut job.record.home else { return };
        play.watched_at = SystemTime::now();
        if let Err(error) = self.store.watched(id, play.watched_at) {
            log(&format!("cannot note when {id} was watched: {}", error.message));
        }
    }

    /// The first stream of `id` opened: marks when the play was watched, and resumes it if it
    /// stopped.
    pub(super) fn first_stream(&mut self, id: TorrentId) {
        self.tending.streamed(id);
        self.watched_now(id);
        if let Some(job) = self.jobs.get(&id)
            && job.record.intent == Intent::Paused
            && matches!(job.record.home, Home::Plays(_))
            && let Err(error) = self.resume(Some(&[id]))
        {
            log(&format!("{id} is streaming but cannot resume: {}", error.message));
        }
    }

    /// Marks when each play whose last stream closed was watched.
    fn closed_streams(&mut self) {
        for id in self.forget_closed_streams() {
            self.tending.streamed(id);
            self.watched_now(id);
        }
    }

    /// `rm`: takes downloads off the list, and answers once what it deletes is deleted, or once
    /// the engine has had as long to let go as a pause has to stop writing.
    pub(super) fn rm(&mut self, removing: Vec<Removing>, files: Disposal, reply: Reply<Vec<Change>>) {
        let changes = match self.remove(removing, files) {
            Ok(changes) => changes,
            Err(error) => {
                let _ = reply.send(Err(error));
                return;
            }
        };
        let removed = changes.iter().filter_map(|change| change.id.parse().ok());
        let waiting = removed.filter(|id| self.tending.deleter.waiting_in(*id).is_some()).collect();
        let deadline = Instant::now() + self.config.writes_stop_within;
        self.tending.removals.push(Removal { waiting, changes, deadline, reply });
        self.finish_deletions();
    }

    /// Runs each deletion whose download the engine has let go of, and answers the `rm`s whose
    /// deletions are done.
    pub(super) fn finish_deletions(&mut self) {
        if self.tending.deleter.ready(&self.draining) {
            let in_use = self.in_use().map(Arc::new);
            for (job, done) in self.tending.deleter.run(&self.draining, in_use, &mut self.store, &self.reach) {
                let id = job.to_hex();
                for removal in &mut self.tending.removals {
                    if removal.waiting.remove(&job)
                        && let Some(change) = removal.changes.iter_mut().find(|change| change.id == id)
                    {
                        change.deleted.extend(done.deleted.iter().cloned());
                        change.trashed.extend(done.trashed.iter().map(|(path, _)| path.clone()));
                        let kept = done.kept.iter().map(|(path, why)| Kept { path: path.clone(), reason: why.clone() });
                        change.kept.extend(kept);
                    }
                }
            }
        }
        self.finish_removals();
    }

    fn finish_removals(&mut self) {
        let now = Instant::now();
        let (done, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.tending.removals)
            .into_iter()
            .partition(|removal| removal.waiting.is_empty() || removal.deadline <= now);
        self.tending.removals = rest;
        for mut removal in done {
            for job in &removal.waiting {
                let id = job.to_hex();
                let Some(change) = removal.changes.iter_mut().find(|change| change.id == id) else { continue };
                let Some(place) = self.tending.deleter.waiting_in(*job) else { continue };
                let reason = "the engine still has it open, so it goes once the engine lets go";
                change.kept.push(Kept { path: place.to_path_buf(), reason: reason.into() });
            }
            let _ = removal.reply.send(Ok(removal.changes));
        }
    }

    /// The folder and the files `job` writes.
    pub(super) fn writes(job: &JobEntry) -> (PathBuf, Vec<PathBuf>) {
        let targets = job
            .metainfo
            .as_deref()
            .zip(job.wanted())
            .map(|(metainfo, wanted)| files::targets(metainfo, &job.record.dir, &wanted));
        (files::on_disk(&job.record.dir), targets.unwrap_or_default())
    }

    /// What the downloads on the list, and those the engine has yet to let go of, write, found by
    /// what each file and folder is rather than by its path, so no other name or link hides one.
    /// Each folder is looked in once, for every download in it.
    fn in_use(&self) -> Result<InUse, String> {
        let mut folders: BTreeMap<PathBuf, Vec<PathBuf>> = BTreeMap::new();
        let listed = self.jobs.values().map(Self::writes);
        for (dir, targets) in listed.chain(self.tending.letting_go.values().cloned()) {
            folders.entry(dir).or_default().extend(targets);
        }
        let mut in_use = InUse::default();
        for (dir, targets) in folders {
            let at = dir.clone();
            let found = self.reach.ask(&dir, move |disk| {
                let mut found = InUse::default();
                found.add(disk, &at, &targets).map(|()| found)
            });
            let found = found.map_err(|_| {
                format!("torrential is waiting for access to {}, where another download is", dir.display())
            })?;
            in_use.merge(found.map_err(|e| format!("torrential cannot tell whether another download uses it: {e}"))?);
        }
        Ok(in_use)
    }

    /// Pauses the plays no one has streamed for a while, sooner when the person switched away from
    /// them, and takes the plays watched longest ago out of the plays folder while it is over its
    /// limit. A play the person started by hand, or whose title is in the library when saved titles
    /// are kept, is the person's: it does neither, and does not count.
    pub(super) fn tend_plays(&mut self, at: Instant) {
        if self.stopping.is_some() || self.tending.tended_at.is_some_and(|last| at.duration_since(last) < TEND_EVERY) {
            return;
        }
        self.tending.tended_at = Some(at);
        self.closed_streams();
        let (clock, idle_after) = (SystemTime::now(), self.config.plays.idle_after);
        let within = |id: &TorrentId| match self.tending.left.contains_key(id) {
            true => idle_after.min(LEFT_AFTER),
            false => idle_after,
        };
        let idle: Vec<(TorrentId, Duration)> = self
            .jobs
            .values()
            .filter(|job| self.tended(job))
            .filter(|job| job.record.intent == Intent::Running && !self.playing(job.id()))
            .filter_map(|job| {
                let Home::Plays(play) = job.record.home else { return None };
                let within = within(&job.id());
                let idle = clock.duration_since(play.watched_at).unwrap_or_default() >= within;
                idle.then(|| (job.id(), within))
            })
            .collect();
        for (id, after) in idle {
            let after = torrential_core::units::elapsed(after);
            log(&format!("{} paused, for no one has streamed it for {after}", self.named(id)));
            self.pause(vec![id], oneshot::channel().0);
        }
        let leaving = self.choose_leaving(None);
        self.send_away(leaving);
    }

    /// The plays whose only player switched to a source that holds all they do, and has watched
    /// from it.
    fn switched(&self) -> BTreeSet<TorrentId> {
        let left: Vec<(&JobEntry, &Switch)> = self
            .tending
            .left
            .iter()
            .filter_map(|(id, left)| Some((self.jobs.get(id)?, left.for_good.as_ref()?)))
            .collect();
        if left.is_empty() {
            return BTreeSet::new();
        }
        let players = self.shelf.players().unwrap_or_else(|error| {
            log(&format!("cannot tell who else plays a source someone switched from: {}", error.message));
            BTreeMap::new()
        });
        let gone = |(job, switch): &(&JobEntry, &Switch)| {
            let alone = players.get(&job.id()).is_some_and(|players| *players == [switch.user.clone()]);
            alone
                && Self::videos(job).iter().all(|(_, episode)| switch.to.covers(*episode))
                && self.shelf.watched(&switch.user, &switch.video.title).is_ok_and(|watched| {
                    let place = watched.iter().find(|watched| watched.video == switch.video);
                    place.and_then(|place| place.release).is_some_and(|release| switch.known.contains(&release))
                })
        };
        left.into_iter().filter(gone).map(|(job, _)| job.id()).collect()
    }

    /// Chooses the plays to send away for a new play of `id` that takes `bytes`, after every check
    /// but the one for room on the disk, so a full plays folder does not stop the play from
    /// starting, and a play refused for another reason sends no play away.
    pub(super) fn make_room_for(&mut self, id: TorrentId, bytes: u64, hidden: bool) -> Leaving {
        self.choose_leaving(Some(Share {
            id,
            bytes,
            watched_at: SystemTime::now(),
            busy: true,
            hidden,
            switched: false,
        }))
    }

    pub(super) fn leaving(&self, id: TorrentId) -> bool {
        self.tending.leaving.contains_key(&id)
    }

    /// `space` as a new download's check for room counts it: what the plays leaving the plays
    /// folder, and what is `chosen` to leave now, take up on that disk is as good as free. A
    /// play folder that could not be deleted is not. The download starts only once they are gone,
    /// and the disk has the room then.
    pub(super) fn reclaimable(&self, space: Space, chosen: &Leaving) -> Space {
        if *chosen == Leaving::default() && self.tending.leaving.is_empty() {
            return space;
        }
        if self.space(&self.config.plays.root).is_none_or(|plays| plays.device != space.device) {
            return space;
        }
        let leaving = self
            .tending
            .leaving
            .keys()
            .chain(&chosen.plays)
            .filter_map(|id| self.jobs.get(id))
            .map(|job| self.play_bytes(job));
        let episodes: u64 = chosen.episodes.iter().map(|episode| episode.bytes).sum();
        Space { free: space.free + leaving.sum::<u64>() + episodes, ..space }
    }

    /// Whether plays leaving the plays folder will free room on the disk `space` is on.
    pub(super) fn reclaiming(&self, space: Space) -> bool {
        !self.tending.leaving.is_empty()
            && self.space(&self.config.plays.root).is_some_and(|plays| plays.device == space.device)
    }

    pub(super) fn room(&self) -> Room {
        let plays = self.jobs.values().filter_map(|job| match job.record.home {
            Home::Plays(play) => Some(Held {
                id: job.id(),
                bytes: self.play_bytes(job),
                incognito: job.record.hidden.incognito.is_some(),
                watched_at: play.watched_at,
            }),
            Home::Folder => None,
        });
        let plays: Vec<Held> = plays.collect();
        let space = self.space(&self.config.plays.root);
        if let Some(space) = space {
            metrics::disk_available(DiskKind::Plays, space.free);
        }
        let free = space.map(|space| space.free.saturating_sub(reserve(space.total)));
        let used = plays.iter().map(|play| play.bytes).sum();
        metrics::plays_space(used, self.config.plays.max);
        Room { folder: self.config.plays.root.clone(), max: self.config.plays.max, free, plays }
    }

    /// Whether `job` is a play that may pause and leave by itself: not one the person got by
    /// hand or is leaving already, and not one whose title they saved when saved titles are kept.
    pub(super) fn tended(&self, job: &JobEntry) -> bool {
        let Home::Plays(play) = job.record.home else { return false };
        let in_library = self.config.plays.keep_saved
            && job.record.title.as_ref().is_some_and(|linked| self.saved.contains(&linked.link.title));
        !play.by_hand && !in_library && !self.leaving(job.id())
    }

    /// Pauses a download a prefetch started once its first bytes are here. While someone plays
    /// it, answers false and leaves it running.
    pub(super) fn prefetched(&mut self, id: TorrentId) -> bool {
        if !self.prefetching.contains(&id) {
            return true;
        }
        if self.playing(id) {
            return false;
        }
        self.prefetching.remove(&id);
        if self.jobs.get(&id).is_some_and(|job| job.record.intent == Intent::Running) {
            log(&format!("{} paused, for the start of the next episode is here", self.named(id)));
            self.pause(vec![id], oneshot::channel().0);
        }
        true
    }

    /// Someone streams `id`, or a title play is testing it.
    pub(super) fn playing(&self, id: TorrentId) -> bool {
        self.streamed_now(id) || self.holds.testing(id)
    }

    /// Chooses the plays watched longest ago to take out of the plays folder until the rest, and
    /// `incoming`, fit in its limit.
    fn choose_leaving(&mut self, incoming: Option<Share>) -> Leaving {
        // What is still to be deleted, or is leaving, takes up room too.
        let mut going = self.tending.deleter.play_bytes();
        let mut used = 0u64;
        let starting = incoming.is_some();
        let mut shares: Vec<Share> = incoming.into_iter().collect();
        for job in self.jobs.values() {
            let Home::Plays(play) = job.record.home else { continue };
            let bytes = self.play_bytes(job);
            used += bytes;
            if self.leaving(job.id()) {
                going += bytes;
            } else if self.tended(job) {
                let id = job.id();
                shares.push(Share {
                    id,
                    bytes,
                    watched_at: play.watched_at,
                    busy: self.playing(id),
                    hidden: job.record.hidden.unlisted,
                    switched: false,
                });
            }
        }
        metrics::plays_space(used, self.config.plays.max);
        let max = self.config.plays.max.saturating_sub(going);
        let over = shares.iter().map(|share| share.bytes).sum::<u64>() > max;
        let mut episodes = Vec::new();
        if over {
            self.close_watched_packs(SystemTime::now());
            // An episode that may leave as soon as the engine lets go spares a whole play. A new
            // play cannot wait for that.
            if !starting && self.closing_watched_packs() {
                return Leaving::default();
            }
            episodes = self.watched_episodes();
            let switched = self.switched();
            shares.iter_mut().for_each(|share| share.switched = switched.contains(&share.id));
        }
        let leaving = leaving(shares, episodes, max);
        if leaving == Leaving::default() {
            return leaving;
        }
        if let Err(why) = self.tending.deleter.can_delete_plays() {
            if self.tending.refused.as_ref() != Some(&why) {
                log(&format!("no play leaves the plays folder, for {why}"));
            }
            self.tending.refused = Some(why);
            return Leaving::default();
        }
        self.tending.refused = None;
        leaving
    }

    pub(super) fn send_away(&mut self, Leaving { plays: ids, episodes }: Leaving) {
        self.send_episodes_away(episodes);
        let max = torrential_core::units::format_size(self.config.plays.max);
        for id in &ids {
            log(&format!("{} is leaving the plays folder to keep it under {max}", self.named(*id)));
        }
        self.evict(ids, PlaysEvictionReason::MaxQuota);
    }

    /// Starts taking `ids` out of the plays folder. Each stays on the list until the engine lets
    /// go of it, so that saving its title when saved titles are kept, or streaming it, in the
    /// meantime keeps it.
    fn evict(&mut self, ids: Vec<TorrentId>, reason: PlaysEvictionReason) {
        if ids.is_empty() {
            return;
        }
        for id in ids {
            let Some(job) = self.jobs.get_mut(&id) else { continue };
            metrics::plays_eviction(reason);
            if job.observed.in_engine() {
                job.observed = Observed::Absent;
                self.engine.send(id, move |e| e.remove(id));
                self.draining.insert(id);
                for pause in &mut self.pauses {
                    pause.waiting.remove(&id);
                }
            }
            self.tending.leaving.insert(id, Instant::now() + self.config.deletion_pause);
            self.publish(id);
        }
        self.finish_pauses();
        self.leave();
    }

    /// Takes out of the plays folder each leaving play the engine has let go of. Every save goes
    /// through the owner, so when saved titles are kept a play whose title was saved at any point
    /// before now stays. So does one someone streams, or one the person got by hand, since it
    /// started leaving.
    pub(super) fn leave(&mut self) {
        let now = Instant::now();
        let ready: Vec<TorrentId> = self
            .tending
            .leaving
            .iter()
            .filter(|(id, at)| !self.draining.contains(id) && **at <= now)
            .map(|(id, _)| *id)
            .collect();
        if ready.is_empty() {
            return;
        }
        for id in ready {
            self.tending.leaving.remove(&id);
            let Some(job) = self.jobs.get(&id) else { continue };
            if !self.tended(job) {
                let reason = match job.record.home {
                    Home::Plays(play) if play.by_hand => PlaysEvictionReason::ByHand,
                    _ => PlaysEvictionReason::Save,
                };
                log(&format!("{} stays in the plays folder, for it became yours", self.named(id)));
                metrics::plays_eviction(reason);
                continue;
            }
            if self.playing(id) {
                log(&format!("{} stays in the plays folder, for someone streams it", self.named(id)));
                metrics::plays_eviction(PlaysEvictionReason::Streamed);
                continue;
            }
            log(&format!("{} left the plays folder", self.named(id)));
            if let Err(error) = self.remove(vec![Removing::Download(id)], Disposal::Keep) {
                log(&format!("{} stays, for it cannot be removed: {}", self.named(id), error.message));
            }
        }
        self.finish_deletions();
        self.schedule();
    }

    /// Saves a title in `user`'s library, or takes it out. When saved titles are kept, a play of a
    /// title saved while it leaves the plays folder stays.
    pub(super) fn library(&mut self, user: &UserId, shelving: Shelving) -> Result<(), Error> {
        let card = match shelving {
            Shelving::Unsave(title) => {
                self.shelf.unsave_title(user, &title)?;
                self.saved = self.shelf.titles_saved()?;
                return Ok(());
            }
            Shelving::Save(card) => card,
        };
        self.shelf.save_title(user, &card, now())?;
        self.saved.insert(card.id.clone());
        if !self.config.plays.keep_saved {
            return Ok(());
        }
        let kept: Vec<TorrentId> = self
            .tending
            .leaving
            .keys()
            .copied()
            .filter(|id| {
                self.jobs.get(id).and_then(|job| job.record.title.as_ref()).is_some_and(|l| l.link.title == card.id)
            })
            .collect();
        for id in kept {
            self.tending.leaving.remove(&id);
            log(&format!("{} stays in the plays folder, for its title is saved", self.named(id)));
        }
        // A download waiting for the room the play was to leave finds out now whether there is.
        self.schedule();
        Ok(())
    }

    /// What a play takes up on disk now, or what the engine verified of it while its folder does
    /// not answer.
    fn play_bytes(&self, job: &JobEntry) -> u64 {
        self.reach.ask(&job.record.dir, super::allocated(job)).unwrap_or(0).max(job.verified())
    }

    pub(super) fn named(&self, id: TorrentId) -> String {
        let name = self.jobs.get(&id).and_then(|job| job.record.name.clone());
        name.unwrap_or_else(|| id.to_hex()[..6].to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u8) -> TorrentId {
        TorrentId::from_bytes([n; 20])
    }

    fn share(n: u8, bytes: u64, watched_at: u64, busy: bool) -> Share {
        let watched_at = SystemTime::UNIX_EPOCH + Duration::from_secs(watched_at);
        Share { id: id(n), bytes, watched_at, busy, hidden: false, switched: false }
    }

    fn plays(shares: Vec<Share>, max: u64) -> Vec<TorrentId> {
        leaving(shares, Vec::new(), max).plays
    }

    #[test]
    fn watched_episodes_and_plays_leave_together_the_longest_ago_first() {
        let episode = |n: u8, file: u32, at: u64| {
            let watched_at = SystemTime::UNIX_EPOCH + Duration::from_secs(at);
            Watched { id: id(n), file, bytes: 2, watched_at, hidden: false }
        };
        let shares = vec![share(1, 6, 15, false), share(2, 6, 30, false), share(3, 6, 40, false)];
        let episodes = vec![episode(3, 1, 20), episode(3, 0, 10), episode(2, 0, 5)];
        let left = |max: u64| {
            let Leaving { plays, episodes } = leaving(shares.clone(), episodes.clone(), max);
            (plays, episodes.into_iter().map(|e| (e.id, e.file)).collect::<Vec<_>>())
        };
        assert_eq!(left(18), (vec![], vec![]));
        assert_eq!(left(14), (vec![], vec![(id(2), 0), (id(3), 0)]), "of the play watched last too");
        assert_eq!(left(8), (vec![id(1)], vec![(id(2), 0), (id(3), 0)]));
        assert_eq!(left(3), (vec![id(1), id(2)], vec![(id(3), 0), (id(3), 1)]), "2 goes whole, its episode with it");
    }

    #[test]
    fn the_plays_watched_longest_ago_leave_until_the_rest_fit() {
        let shares =
            vec![share(1, 6, 30, false), share(2, 6, 10, false), share(3, 6, 20, true), share(4, 6, 40, false)];
        assert_eq!(plays(shares.clone(), 24), Vec::<TorrentId>::new());
        assert_eq!(plays(shares.clone(), 18), [id(2)]);
        assert_eq!(plays(shares.clone(), 12), [id(2), id(1)], "3 is busy");
        assert_eq!(plays(shares, 0), [id(2), id(1)], "and the play watched last never leaves");
        assert_eq!(plays(vec![share(9, 50, 1, false)], 20), Vec::<TorrentId>::new(), "one play over the cap stays");
    }

    #[test]
    fn hidden_plays_leave_before_the_others() {
        let hidden = |n, watched_at| Share { hidden: true, ..share(n, 6, watched_at, false) };
        let shares = vec![share(1, 6, 10, false), hidden(2, 30), hidden(3, 20), share(4, 6, 40, false)];
        assert_eq!(plays(shares.clone(), 18), [id(3)]);
        assert_eq!(plays(shares.clone(), 6), [id(3), id(2), id(1)]);
        let watched_last = vec![share(1, 6, 10, false), hidden(2, 50)];
        assert_eq!(plays(watched_last, 6), [id(1)], "the play watched last stays, hidden or not");
    }
}
