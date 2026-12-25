//! Where each person stopped each film and episode, and which of their screens keeps that place. A
//! browser tab, a TV, a title play and `torrential play` all read and save it here.
//!
//! The last of a person's screens to start or resume a video keeps their place. Another of theirs
//! that plays it on saves nothing until it starts or resumes again, or until the keeper stops.
//! Two people watching the same video each keep their own.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use torrential_core::metrics::{self, SourceChange};
use torrential_core::watching::WORTH_SAVING;
use torrential_core::{Error, ReleaseId, TorrentId, VideoRef, Watched};

use super::super::accounts::UserId;
use super::super::shelf::Shelf;
use super::choice::Source;
use crate::log::log;

/// How far a video moves before its source counts as watched, in seconds. One that a person leaves
/// at once, or whose picture never comes, changes nothing for the episodes after it.
const WATCHED_AFTER: f64 = 2.0;

/// A screen that plays a video and saves where it is.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum Screen {
    /// A browser tab, by the word it made up for the video it plays.
    Tab(String),
    /// A cast to a TV, by its number.
    Cast(u64),
    /// A player `torrential play` opened, by its number.
    Player(u64),
}

/// The source of a video that started to play.
pub struct Started {
    pub source: Source,
    /// Every ID a screen may know it by.
    pub known: Vec<ReleaseId>,
    /// Someone chose it by hand.
    pub picked: bool,
    /// Their screen does not decode it, so the engine converts it.
    pub converted: bool,
    /// The season goes by it. A play that had to leave the season's source alone, for it does not
    /// decode on that screen, says nothing for the others.
    pub counts: bool,
    /// How it compares to the source before, when the person changed it by hand.
    pub changed: Option<SourceChange>,
}

/// The sources a person's play of a video came from: the one it plays, once it moves, and one yet
/// to move, as while they switch.
#[derive(Default)]
struct Sources {
    moved: Option<TorrentId>,
    waits: Option<(Started, Option<f64>)>,
}

pub struct Watching {
    shelf: Arc<Shelf>,
    sources: Mutex<HashMap<(UserId, VideoRef), Sources>>,
    /// The screen that keeps each person's place in each video.
    keepers: Mutex<HashMap<(UserId, VideoRef), Screen>>,
}

impl Watching {
    pub fn new(shelf: Arc<Shelf>) -> Self {
        Self { shelf, sources: Mutex::default(), keepers: Mutex::default() }
    }

    fn sources(&self) -> MutexGuard<'_, HashMap<(UserId, VideoRef), Sources>> {
        self.sources.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `user` gets `video` from a source, which its season plays from once the video moves.
    pub fn starts(&self, user: &UserId, video: &VideoRef, started: Started) {
        let mut sources = self.sources();
        // Of what they watch, only the video they started last matters.
        sources.retain(|(owner, of), _| owner != user || of == video);
        sources.entry((user.clone(), video.clone())).or_default().waits = Some((started, None));
    }

    /// The download `user` last watched `video` move from, while it is the last they started.
    pub fn watches(&self, user: &UserId, video: &VideoRef) -> Option<TorrentId> {
        self.sources().get(&(user.clone(), video.clone()))?.moved
    }

    /// Notes what a season plays from once `watched` has moved in it.
    fn moves(&self, user: &UserId, watched: &Watched) {
        let Watched { video, position, release, at, .. } = watched;
        let mut sources = self.sources();
        let Some(sources) = sources.get_mut(&(user.clone(), video.clone())) else { return };
        let Some((started, from)) = &mut sources.waits else { return };
        if release.is_none_or(|release| !started.known.contains(&release)) {
            return;
        }
        let from = from.get_or_insert(*position);
        *from = from.min(*position);
        if *position - *from < WATCHED_AFTER {
            return;
        }
        if let Some(quality) = started.changed.take() {
            metrics::source_change(quality);
        }
        let Started { source, picked, converted, counts, .. } = started;
        let picked = *picked;
        sources.moved = Some(source.job);
        let Some(episode) = video.episode.filter(|_| *counts) else {
            sources.waits = None;
            return;
        };
        let converts_for = (picked && *converted).then_some(user);
        let noted = self.shelf.season(&video.title, episode.season).and_then(|season| {
            metrics::season_source(season.compare(&source.name));
            self.shelf.season_played(&video.title, episode.season, source, picked, converts_for, *at)
        });
        match noted {
            Ok(()) if picked => {
                let name = torrential_core::text::sanitize(&source.name);
                log(&format!("season {} of {} plays from {name} from now on", episode.season, video.title));
            }
            Ok(()) => {}
            // The next save tries again.
            Err(error) => {
                log(&format!("cannot note what {video} plays from: {}", error.message));
                return;
            }
        }
        sources.waits = None;
    }

    fn keepers(&self) -> MutexGuard<'_, HashMap<(UserId, VideoRef), Screen>> {
        self.keepers.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Where the person stopped `video`, unless they finished it or stopped too near the start.
    pub fn resume_at(&self, user: &UserId, video: &VideoRef) -> Result<Option<f64>, Error> {
        Ok(torrential_core::watching::resume_at(&self.shelf.watched(user, &video.title)?, video))
    }

    /// `screen` starts or resumes `video`, so it keeps the place from now on.
    pub fn start(&self, user: &UserId, screen: &Screen, video: &VideoRef) {
        self.keepers().insert((user.clone(), video.clone()), screen.clone());
    }

    /// `screen` no longer plays `video`. Of the screens still playing it, the next to save keeps
    /// the place.
    pub fn stop(&self, user: &UserId, screen: &Screen, video: &VideoRef) {
        let mut keepers = self.keepers();
        let key = (user.clone(), video.clone());
        if keepers.get(&key) == Some(screen) {
            keepers.remove(&key);
        }
    }

    /// Saves where `screen` is in the video if it keeps the place, and answers whether it does. A
    /// screen keeps it when it was the last to start or resume the video, or when no screen that
    /// did plays it any more. A place too near the start is not saved.
    pub fn save(&self, user: &UserId, screen: &Screen, watched: &Watched) -> Result<bool, Error> {
        self.moves(user, watched);
        let key = (user.clone(), watched.video.clone());
        let kept = self.keepers().entry(key).or_insert_with(|| screen.clone()) == screen;
        if kept && watched.position > WORTH_SAVING {
            self.shelf.watch(user, watched)?;
        }
        Ok(kept)
    }

    /// Forgets where the person stopped `video`, so it plays from the beginning.
    pub fn forget(&self, user: &UserId, video: &VideoRef, series: bool) -> Result<(), Error> {
        self.shelf.forget(user, video, series)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn watching(dir: &tempfile::TempDir) -> Watching {
        let db = crate::daemon::db::connect(&dir.path().join("state.db")).unwrap();
        db.open()
            .unwrap()
            .execute(
                "INSERT INTO users (id, name, password, role, added_at, password_at) \
                 VALUES ('ada', 'ada', '', 'admin', 1, 1), ('bo', 'bo', '', 'viewer', 2, 2)",
                [],
            )
            .unwrap();
        Watching::new(Arc::new(Shelf::open(&db).unwrap()))
    }

    fn at(position: f64, at: i64) -> Watched {
        Watched { video: "tt0063350".parse().unwrap(), position, duration: Some(5760.0), release: None, at }
    }

    #[test]
    fn the_last_screen_to_start_or_resume_a_video_keeps_its_place() {
        let dir = tempfile::tempdir().unwrap();
        let watching = watching(&dir);
        let video: VideoRef = "tt0063350".parse().unwrap();
        let (tab, tv) = (Screen::Tab("a1".into()), Screen::Cast(1));
        let ada = UserId::from("ada");
        let place = || watching.resume_at(&ada, &video).unwrap();

        watching.start(&ada, &tab, &video);
        assert!(watching.save(&ada, &tab, &at(100.0, 10)).unwrap());
        watching.start(&ada, &tv, &video);
        assert!(!watching.save(&ada, &tab, &at(110.0, 20)).unwrap(), "the TV started since");
        assert!(watching.save(&ada, &tv, &at(600.0, 30)).unwrap());
        assert_eq!(place(), Some(600.0));

        watching.start(&ada, &tab, &video);
        assert!(!watching.save(&ada, &tv, &at(605.0, 40)).unwrap(), "the tab resumed since");
        assert!(watching.save(&ada, &tab, &at(120.0, 50)).unwrap());
        assert_eq!(place(), Some(120.0));

        watching.stop(&ada, &tv, &video);
        assert!(watching.save(&ada, &tab, &at(130.0, 60)).unwrap(), "the TV stopping takes nothing");
        watching.stop(&ada, &tab, &video);
        assert!(watching.save(&ada, &tv, &at(700.0, 70)).unwrap(), "with no keeper, the next save keeps it");
        assert!(watching.save(&ada, &tv, &at(WORTH_SAVING, 80)).unwrap());
        assert_eq!(place(), Some(700.0), "a place at the start is not saved");

        watching.forget(&ada, &video, false).unwrap();
        assert_eq!(place(), None);
    }

    #[test]
    fn a_source_is_what_its_season_plays_from_once_the_video_moves_in_it() {
        let dir = tempfile::tempdir().unwrap();
        let watching = watching(&dir);
        let video: VideoRef = "tt9999901:1:1".parse().unwrap();
        let (ada, tab) = (UserId::from("ada"), Screen::Tab("a1".into()));
        let id = |n: u8| TorrentId::from_bytes([n; 20]);
        let starts = |n: u8, picked: bool| {
            let release = ReleaseId::Torrent(id(n));
            let source = Source { release, job: id(n), name: format!("release {n}") };
            watching.starts(
                &ada,
                &video,
                Started { source, known: vec![release], picked, converted: false, counts: true, changed: None },
            );
        };
        let plays = |n: u8, position: f64| {
            let release = Some(ReleaseId::Torrent(id(n)));
            watching.save(&ada, &tab, &Watched { video: video.clone(), release, ..at(position, 1) }).unwrap();
        };
        let chosen = || {
            let season = watching.shelf.season(&video.title, 1).unwrap();
            season.chosen.map(|source| (source.job, season.picked))
        };
        starts(1, false);
        plays(1, 600.0);
        plays(1, 601.0);
        assert_eq!((chosen(), watching.watches(&ada, &video)), (None, None), "it barely moved");
        plays(1, 603.0);
        assert_eq!((chosen(), watching.watches(&ada, &video)), (Some((id(1), false)), Some(id(1))));

        starts(2, true);
        plays(1, 610.0);
        plays(1, 620.0);
        assert_eq!(chosen(), Some((id(1), false)), "the old one plays on during a switch");
        starts(1, false);
        plays(1, 630.0);
        plays(1, 640.0);
        assert_eq!(chosen(), Some((id(1), false)), "the switch was given up");
        starts(2, true);
        plays(2, 640.0);
        plays(2, 645.0);
        assert_eq!(chosen(), Some((id(2), true)));

        let db = rusqlite::Connection::open(dir.path().join("state.db")).unwrap();
        db.execute_batch("ALTER TABLE season_sources RENAME TO away").unwrap();
        starts(3, true);
        plays(3, 700.0);
        plays(3, 705.0);
        db.execute_batch("ALTER TABLE away RENAME TO season_sources").unwrap();
        assert_eq!(chosen(), Some((id(2), true)));
        plays(3, 710.0);
        assert_eq!(chosen(), Some((id(3), true)), "a pick that could not be saved is saved later");
    }

    #[test]
    fn two_people_on_one_video_each_keep_their_own_place() {
        let dir = tempfile::tempdir().unwrap();
        let watching = watching(&dir);
        let video: VideoRef = "tt0063350".parse().unwrap();
        let (ada, bo) = (UserId::from("ada"), UserId::from("bo"));
        let tab = Screen::Tab("a1".into());
        watching.start(&ada, &tab, &video);
        watching.start(&bo, &Screen::Cast(1), &video);
        assert!(watching.save(&ada, &tab, &at(100.0, 10)).unwrap(), "bo's TV takes nothing from ada");
        assert!(watching.save(&bo, &Screen::Cast(1), &at(600.0, 20)).unwrap());
        assert!(!watching.save(&bo, &tab, &at(700.0, 30)).unwrap(), "bo's place is kept by bo's TV");
        assert_eq!(
            (watching.resume_at(&ada, &video).unwrap(), watching.resume_at(&bo, &video).unwrap()),
            (Some(100.0), Some(600.0))
        );
    }
}
