//! Watched episodes that leave the pack they came in, so a season someone is still on keeps the
//! rest of its download.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use torrential_core::catalog::Episode;
use torrential_core::filetype::{FileType, Kind};
use torrential_core::metrics::{self, PlaysEvictionReason};
use torrential_core::text::sanitize;
use torrential_core::{Error, ErrorCode, Selection, TorrentId};

use super::super::book::{Home, Intent, JobEntry, Observed, Phase};
use super::super::files;
use super::Owner;
use super::plays::Watched;
use crate::log::log;

/// How long a play idle for long enough stays in the engine, so its progress is saved by then.
const SAVED_WITHIN: Duration = Duration::from_secs(5);

/// The files of `videos` that may go, each with when it was last watched: those `finished` says
/// everyone who started them finished. Two files of one episode are of different series, and stay.
/// One video always stays, so a pack never empties this way.
fn done_with(
    videos: &[(u32, Option<Episode>)],
    finished: impl Fn(Episode) -> Option<SystemTime>,
) -> Vec<(u32, SystemTime)> {
    let only =
        |(_, episode): &&(u32, Option<Episode>)| videos.iter().filter(|(_, other)| other == episode).count() == 1;
    let mut done: Vec<(u32, SystemTime)> =
        videos.iter().filter(only).filter_map(|&(file, episode)| Some((file, finished(episode?)?))).collect();
    done.sort_by_key(|&(file, at)| (at, file));
    if done.len() == videos.len() {
        done.pop();
    }
    done
}

impl Owner {
    /// The episodes of the packs in the plays folder that may leave now. A pack the engine has
    /// open gives none.
    pub(super) fn watched_episodes(&self) -> Vec<Watched> {
        if !self.tending.punches() {
            return Vec::new();
        }
        let closed = |job: &&JobEntry| {
            job.observed == Observed::Absent
                && matches!(job.record.intent, Intent::Done { .. } | Intent::Paused)
                && !self.draining.contains(&job.id())
        };
        self.jobs.values().filter(closed).flat_map(|job| self.watched_in(job)).collect()
    }

    /// The videos `job` has selected, each with the episode it is.
    pub(super) fn videos(job: &JobEntry) -> Vec<(u32, Option<Episode>)> {
        let (Some(metainfo), Some(wanted)) = (&job.metainfo, job.wanted()) else { return Vec::new() };
        let video = |path: &str| FileType::of(path).is_some_and(|file| file.kind == Some(Kind::Video));
        (0u32..)
            .zip(metainfo.files.iter().zip(wanted))
            .filter(|(_, (file, wanted))| *wanted && video(&file.path))
            .map(|(index, (file, _))| (index, torrential_core::title::episode(&file.path, &metainfo.name)))
            .collect()
    }

    fn watched_in(&self, job: &JobEntry) -> Vec<Watched> {
        let id = job.id();
        let (Some(metainfo), Some(linked)) = (&job.metainfo, &job.record.title) else { return Vec::new() };
        let Home::Plays(play) = job.record.home else { return Vec::new() };
        let (now, idle_after) = (SystemTime::now(), self.config.plays.idle_after);
        let idle = |at: SystemTime| now.duration_since(at).unwrap_or_default() >= idle_after;
        // An episode played again streams only a moment after its play was pressed.
        if !self.tended(job) || self.playing(id) || !idle(play.watched_at) {
            return Vec::new();
        }
        let videos = Self::videos(job);
        if videos.len() < 2 {
            return Vec::new();
        }
        let finished = self.shelf.finished(&linked.link.title, torrential_core::time::now()).unwrap_or_else(|error| {
            log(&format!("cannot tell which episodes of {} were watched: {}", self.named(id), error.message));
            Default::default()
        });
        let at = |episode: Episode| {
            let at = UNIX_EPOCH + Duration::from_secs((*finished.get(&episode)?).max(0) as u64);
            idle(at).then_some(at)
        };
        done_with(&videos, at)
            .into_iter()
            .filter(|(file, _)| !self.tending.kept(id, *file))
            .map(|(file, watched_at)| Watched {
                id,
                file,
                bytes: self.episode_bytes(job, metainfo, file as usize),
                watched_at,
                hidden: job.record.hidden.unlisted,
            })
            .collect()
    }

    /// What a file of `job` has here: all of it once the download is done.
    fn episode_bytes(&self, job: &JobEntry, metainfo: &super::Metainfo, file: usize) -> u64 {
        let size = metainfo.files[file].size;
        match (&job.record.intent, &job.record.files_verified) {
            (Intent::Done { .. }, _) | (_, None) => size,
            (_, Some(files)) => files.get(file).map_or(size, |verified| (*verified).min(size)),
        }
    }

    /// Whether the engine has yet to let go of a paused pack with an episode that may leave.
    pub(super) fn closing_watched_packs(&self) -> bool {
        self.tending.punches()
            && self.draining.iter().filter_map(|id| self.jobs.get(id)).any(|job| {
                job.record.intent == Intent::Paused
                    && job.observed == Observed::Absent
                    && !self.watched_in(job).is_empty()
            })
    }

    /// Has the engine let go of the paused packs with episodes that may leave, which it holds open.
    pub(super) fn close_watched_packs(&mut self, clock: SystemTime) {
        if !self.tending.punches() {
            return;
        }
        let within = self.config.plays.idle_after + SAVED_WITHIN;
        let paused = |job: &&JobEntry| {
            job.record.intent == Intent::Paused
                && job.observed == Observed::InEngine(Phase::Paused)
                && matches!(job.record.home, Home::Plays(play)
                    if clock.duration_since(play.watched_at).unwrap_or_default() >= within)
        };
        let packs: Vec<TorrentId> = self
            .jobs
            .values()
            .filter(paused)
            .filter(|job| !self.watched_in(job).is_empty())
            .map(JobEntry::id)
            .collect();
        for id in packs {
            self.jobs.get_mut(&id).expect("listed above").observed = Observed::Absent;
            self.engine.send(id, move |e| e.remove(id));
            self.draining.insert(id);
        }
    }

    /// Takes each of `episodes` out of its pack. One that cannot go stays until the engine starts
    /// again, unless only the record of it could not be written now.
    pub(super) fn send_episodes_away(&mut self, episodes: Vec<Watched>) {
        for Watched { id, file, .. } in episodes {
            match self.free_episode(id, file) {
                Ok((name, Ok(()))) => {
                    log(&format!("{name} left {} to make room, for everyone finished it", self.named(id)));
                    metrics::plays_eviction(PlaysEvictionReason::Episode);
                }
                // It is off the record already, so what stays on disk goes with the rest of the play.
                Ok((name, Err(error))) => {
                    log(&format!(
                        "{name} is off the list of {}, but its room is not free, so whole plays leave from now on: {}",
                        self.named(id),
                        error.message
                    ));
                    self.tending.unpunched();
                    self.publish(id);
                    return;
                }
                Err(error) => {
                    log(&format!("a watched episode stays in {}: {}", self.named(id), error.message));
                    if !matches!(error.code, ErrorCode::StateCorrupt | ErrorCode::StorageError) {
                        self.tending.keep(id, file);
                    }
                }
            }
            self.publish(id);
        }
    }

    /// Unselects `file` of `id` and frees what it takes up on disk, except the pieces it shares
    /// with the files beside it, which those need. The record goes first: a stop in between
    /// leaves bytes no one counts, never a file the engine takes for whole. Answers the file's name
    /// and whether its room is free.
    fn free_episode(&mut self, id: TorrentId, file: u32) -> Result<(String, Result<(), Error>), Error> {
        let job = &self.jobs[&id];
        let (Some(metainfo), Some(mut wanted), Home::Plays(play)) =
            (job.metainfo.clone(), job.wanted(), job.record.home)
        else {
            return Err(Error::internal("it is not a pack in the plays folder"));
        };
        let index = file as usize;
        wanted[index] = false;
        let selection = only(&metainfo, &wanted)?;
        let resume = self.store.resume(id)?.ok_or_else(|| Error::internal("its progress is not saved"))?;
        let trimmed = (self.config.trim)(&metainfo, &resume, index)?;
        let mut kept = job.record.files_verified.clone();
        let had = kept.as_mut().and_then(|files| files.get_mut(index)).map(std::mem::take);
        let sizes = metainfo.files.iter().zip(&wanted).filter(|(_, wanted)| **wanted).map(|(file, _)| file.size);
        let verified: u64 = match job.record.intent {
            Intent::Done { .. } => sizes.sum(),
            _ => job.record.verified.saturating_sub(had.unwrap_or(0)),
        };
        self.store.trim(id, &selection, &trimmed.resume, verified, kept.as_deref(), super::now())?;
        let dir = job.record.dir.clone();
        let job = self.jobs.get_mut(&id).expect("indexed above");
        job.record.selection = selection;
        job.record.verified = verified;
        job.record.files_verified = kept;
        job.record.piece_map = None;
        job.stats.verified = verified;
        job.stats.piece_map = None;
        let gone = &metainfo.files[index];
        let name = sanitize(&gone.path);
        let freed = self.tending.punch(&dir, play.folder, &files::relative(&metainfo, gone), trimmed.hole);
        Ok((name, freed))
    }
}

/// The selection of exactly the `wanted` files.
fn only(metainfo: &super::Metainfo, wanted: &[bool]) -> Result<Selection, Error> {
    let chosen = metainfo.files.iter().zip(wanted).filter(|(_, wanted)| **wanted);
    let selection = Selection::Patterns(chosen.map(|(file, _)| globset::escape(&sanitize(&file.path))).collect());
    if files::wanted(metainfo, &selection)? != wanted {
        return Err(Error::internal("its name does not tell it apart from another file"));
    }
    Ok(selection)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_episode_everyone_finished_may_go_but_never_the_last_video_of_a_pack() {
        let at = |seconds: u64| UNIX_EPOCH + Duration::from_secs(seconds);
        let video = |file: u32| (file, Some(Episode { season: 1, episode: file + 1 }));
        let finished = |episode: Episode| match episode.episode {
            1 => Some(at(20)),
            2 => Some(at(10)),
            _ => None,
        };
        assert_eq!(done_with(&[video(0), video(1), video(2)], finished), [(1, at(10)), (0, at(20))]);
        assert_eq!(done_with(&[video(0), video(1)], finished), [(1, at(10))], "the one watched last stays");
        assert_eq!(done_with(&[video(0), (7, None)], finished), [(0, at(20))], "a file of no episode stays");
        assert_eq!(done_with(&[video(1)], finished), []);
        let twin = (9, video(0).1);
        assert_eq!(done_with(&[video(0), twin, video(2)], finished), [], "two series number their episodes alike");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_freed_part_of_a_file_takes_no_disk_and_the_rest_stays() {
        use std::os::unix::fs::MetadataExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("e01.mp4");
        std::fs::write(&path, vec![7; 1 << 20]).unwrap();
        std::fs::File::open(&path).unwrap().sync_all().unwrap();
        let before = path.metadata().unwrap().blocks();
        let hole = 128 << 10..768 << 10;
        crate::folder::Folder::open(dir.path()).unwrap().punch("e01.mp4".as_ref(), hole.clone()).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let zeroed = |at: usize| hole.contains(&(at as u64));
        assert!(bytes.iter().enumerate().all(|(at, byte)| *byte == if zeroed(at) { 0 } else { 7 }));
        assert_eq!(bytes.len(), 1 << 20);
        assert!(path.metadata().unwrap().blocks() < before);
    }
}
