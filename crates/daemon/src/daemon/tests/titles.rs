//! Playing a title: trying its sources in turn, the downloads that makes, and what becomes of one
//! given up.
// Some helpers serve only the tests that make links, which run only on Unix.
#![cfg_attr(windows, allow(dead_code))]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
#[cfg(unix)]
use torrential_core::error::Details;
use torrential_core::protocol::{Request, Response, TitleRequest};
use torrential_core::title::Span;
use torrential_core::{
    AttemptEvent, Category, Check, Error, ErrorCode, Job, Live, LocatorId, Player, Preferences, Release, ReleaseId,
    Screen, SearchQuery, Skip, TitleLink, TorrentId,
};
use torrential_search::CheckState;

use super::super::admission::GIB;
use super::super::downloads::{self, Answer};
use super::super::engine_port::EngineEvent;
use super::super::fake::{self, Swarm};
use super::super::owner::plays::Destination;
use super::super::owner::{Command, Finish, Hold, MetaTarget, Origin, PlayCommand, Source, TitlePlay};
use super::super::search_port::Progress;
use super::super::titles::attempt::{self, PlayTitle};
use super::super::titles::{Timing, catalog_port};
use super::super::{magnet, media};
use super::web::{magnet_link, post};
use super::{Gate, Gated, Harness, MIB, Outside, Player as Reader, ROOMY, TIMING, prefix, torrent};

/// A search result for a test torrent, listed by `source`.
pub(super) fn listed(t: &fake::TorrentFile, source: &str, seeders: Option<u32>) -> Release {
    let hex = t.info_hash.id().to_hex();
    Release {
        id: ReleaseId::Torrent(t.info_hash.id()),
        name: t.name.clone(),
        size: Some(t.files.iter().map(|(_, size)| size).sum()),
        seeders,
        leechers: None,
        published: None,
        category: Some(Category::Video),
        flags: BTreeSet::new(),
        sources: vec![source.into()],
        magnet: Some(format!("magnet:?xt=urn:btih:{hex}&dn={}", t.name)),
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

/// Four releases of Night of the Living Dead (1968), in the order the search lists them. The
/// first never sends its file list, the second holds no video, no peer has any piece of the
/// third, and the fourth plays. The search also finds the 1990 remake, which is not this film.
pub(super) fn night() -> (Harness, [fake::TorrentFile; 4]) {
    night_with(Outside::default())
}

/// Title-play timing for a test whose source sends its file list and its first bytes: each wait
/// may take the play's whole budget, so a slow machine waits for them instead of skipping the source.
pub(super) const PATIENT: Timing = Timing { file_list: TIMING.budget, first_bytes: TIMING.budget, ..TIMING };

/// `night`, with what `outside` sets.
pub(super) fn night_with(outside: Outside) -> (Harness, [fake::TorrentFile; 4]) {
    let night = [
        torrent(0xa1, "Night.of.the.Living.Dead.1968.720p.BluRay.x264", &[("Night.1968.720p.mp4", 2 * GIB)]),
        torrent(0xa2, "Night.of.the.Living.Dead.1968.DVD9", &[("VIDEO_TS/NIGHT.iso", 4 * GIB)]),
        torrent(
            0xa3,
            "Night.of.the.Living.Dead.1968.1080p.WEB.x264",
            &[("Night.1968.1080p.mp4", 3 * GIB), ("Night.1968.1080p.srt", 50_000)],
        ),
        torrent(
            0xa4,
            "night_of_the_living_dead",
            &[("night_of_the_living_dead.mp4", 700 * MIB), ("night_of_the_living_dead.srt", 50_000)],
        ),
    ];
    let remake = torrent(0xa5, "Night.of.the.Living.Dead.1990.1080p.BluRay.x264", &[("Night.1990.mkv", 9 * GIB)]);
    let mut catalog: Vec<Release> = night[..3].iter().map(|t| listed(t, "knaben", Some(40))).collect();
    catalog.push(listed(&night[3], "archive.org", None));
    catalog.push(listed(&remake, "knaben", Some(90)));
    let script = vec![fake::Source::answers("knaben", 0), fake::Source::answers("archive.org", 0)];
    let search = fake::Search::scripted(catalog, script, BTreeMap::new());
    let h = Harness::with_outside(search, outside);
    for t in &night[1..] {
        h.swarm.publish(t.clone());
    }
    h.swarm.withhold(night[2].info_hash.id(), u32::MAX);
    h.swarm.set_rate(GIB);
    (h, night)
}

/// One line of a title play, short enough to compare whole.
pub(super) fn step(line: &Value) -> String {
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let short = |v: &Value| text(v).chars().take(6).collect::<String>();
    match line["type"].as_str().unwrap() {
        "resolved" => format!("resolved {} {}", text(&line["video"]), text(&line["title"]["name"])),
        "searched" => format!("searched {}", line["found"]),
        "trying" => format!("trying {} of {} {}", line["rank"], line["of"], text(&line["release"]["name"])),
        "check" => format!("check {}", text(&line["check"])),
        "skipped" => format!("skipped {} {}", short(&line["release"]), line["reason"]),
        "playing" => {
            let (job, file) = match line.get("play") {
                Some(play) => (short(&play["id"]), play["video"]["index"].clone()),
                None => (short(&line["job"]), line["file"].clone()),
            };
            format!("playing {} {job} file {file} at {}", text(&line["video"]), line["resume_at"])
        }
        "failed" => {
            let tried: Vec<String> = line["tried"]
                .as_array()
                .unwrap()
                .iter()
                .map(|t| format!("{} {}", short(&t["release"]), t["reason"]))
                .collect();
            format!("failed {}: {} {tried:?}", text(&line["error"]["code"]), text(&line["error"]["message"]))
        }
        other => panic!("a title play has no {other} step"),
    }
}

impl Harness {
    /// The command that plays `files` of `torrent` from its file, by hand or as a title play
    /// tests a source for `title`, and the hold that play has on the download.
    fn play_command(&self, t: &fake::TorrentFile, files: &[u32], title: Option<&str>) -> (PlayCommand, Hold) {
        let hold = Hold::fresh();
        let link = |title: &str| TitleLink { title: title.parse().unwrap(), span: Span::Film, release: None };
        let play = PlayCommand {
            source: Source::Torrent { metainfo: t.metainfo().unwrap(), origin: Origin::File },
            to: Destination::Folder(Some(self.downloads())),
            files: files.to_vec(),
            setup_max_size: None,
            title: title.map(|title| TitlePlay { link: link(title), hold }),
            finish: Finish::Stream,
            hidden: Default::default(),
            spare: false,
        };
        (play, hold)
    }

    pub(super) async fn play_for(
        &self,
        t: &fake::TorrentFile,
        files: &[u32],
        title: Option<&str>,
    ) -> Result<(Job, Hold), Error> {
        let (play, hold) = self.play_command(t, files, title);
        let (job, _) = self.running.ctx.owner.ask(|reply| Command::Play { play: Box::new(play), reply }).await?;
        Ok((job, hold))
    }

    /// Gives up a source under test, as a title play does when the source does not play or the
    /// play goes away.
    async fn give_up(&self, hold: Hold) {
        self.running.ctx.owner.ask(|reply| Command::Release { hold, reply }).await.unwrap();
    }

    /// Says a download plays, as a title play does once its video has bytes.
    async fn played(&self, t: &fake::TorrentFile) {
        let id = t.info_hash.id();
        self.running.ctx.owner.ask(|reply| Command::Played { id, reply }).await.unwrap();
    }

    /// Waits long enough for the engine to stop a download and the owner to put it back.
    async fn settled(&self) {
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    }

    /// Stops the engine where it is, lets `change` at the disk, and starts it again.
    pub(super) async fn restart_after(self, change: impl FnOnce()) -> Self {
        let Self { dir, running, swarm, disk, search, outside } = self;
        running.owner.abort();
        let _ = running.owner.await;
        drop(running.ctx);
        change();
        let engine = Box::new(fake::Engine::new(swarm.clone()));
        let running = Self::boot(&dir, engine, super::fake::parse, &disk, &search, &outside);
        Self { dir, running, swarm, disk, search, outside }
    }

    /// Plays a title as `POST /api/title/play` does, and answers its steps.
    pub(super) async fn play_title(
        &self,
        video: &str,
        pin: Option<&fake::TorrentFile>,
        replace: Option<TorrentId>,
    ) -> Vec<String> {
        let ask = PlayTitle {
            video: video.parse().unwrap(),
            pin: pin.map(|t| ReleaseId::Torrent(t.info_hash.id())),
            replace,
            leaving: None,
            why: None,
            player: Player::External,
            plays: torrential_core::Plays::BROWSER,
            to: Destination::Plays,
            hidden: Default::default(),
            user: Some("ada".into()),
            held_only: false,
        };
        let mut steps = Vec::new();
        attempt::run(&self.running.ctx, ask, |event| steps.push(step(&serde_json::to_value(event).unwrap()))).await;
        steps
    }

    /// Gets the film to keep from the search, or from `pin` alone, as `torrential get tt0063350`
    /// does into the downloads folder, and answers each step as the web app reads it.
    async fn get_film(&self, pin: Option<&fake::TorrentFile>) -> Vec<Value> {
        let ask = PlayTitle {
            video: "tt0063350".parse().unwrap(),
            pin: pin.map(|t| ReleaseId::Torrent(t.info_hash.id())),
            replace: None,
            leaving: None,
            why: None,
            player: Player::External,
            plays: torrential_core::Plays::BROWSER,
            to: Destination::Folder(None),
            hidden: Default::default(),
            user: Some("ada".into()),
            held_only: false,
        };
        let mut steps = Vec::new();
        attempt::run(&self.running.ctx, ask, |event| steps.push(serde_json::to_value(event).unwrap())).await;
        steps
    }

    /// Watches a few seconds of `video` from `t`, as the web app says it.
    async fn watch(&self, video: &str, t: &fake::TorrentFile) {
        self.watch_at(video, t, 1.0).await;
        self.watch_at(video, t, 4.0).await;
    }

    async fn watch_at(&self, video: &str, t: &fake::TorrentFile, position: f64) {
        let release = t.info_hash.id().to_hex();
        let place = json!({ "video": video, "position": position, "duration": 2640.0, "release": release });
        assert_eq!(post(self, "/api/watched", place).await.0, 200);
    }

    async fn job(&self, t: &fake::TorrentFile) -> Option<Job> {
        self.status().await.into_iter().find(|j| j.id == t.info_hash.id())
    }
}

/// Writes `path` as the engine would while it downloads. The fake engine writes nothing.
fn write(path: &Path) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, b"payload").unwrap();
}

/// Every file, folder, and link below `root`, relative to it with / between its parts, and sorted.
fn tree(root: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            let parts: Vec<_> = path.strip_prefix(root).unwrap().iter().map(|part| part.to_string_lossy()).collect();
            found.push(parts.join("/"));
            if path.symlink_metadata().unwrap().is_dir() {
                folders.push(path);
            }
        }
    }
    found.sort();
    found
}

fn parts(n: u8) -> String {
    format!(".{}.parts", format!("{n:02x}").repeat(20))
}

/// Everything below `root` with what it holds: a file's bytes, a link's target, `/` for a folder.
fn contents(root: &Path) -> Vec<(String, String)> {
    let holds = |name: &str| {
        let path = root.join(name);
        match path.symlink_metadata().unwrap().file_type() {
            kind if kind.is_symlink() => format!("-> {}", std::fs::read_link(&path).unwrap().display()),
            kind if kind.is_dir() => "/".to_string(),
            _ => String::from_utf8(std::fs::read(&path).unwrap()).unwrap(),
        }
    };
    tree(root).into_iter().map(|name| (holds(&name), name)).map(|(holds, name)| (name, holds)).collect()
}

fn pairs(there: &[(&str, &str)]) -> Vec<(String, String)> {
    there.iter().map(|(name, holds)| (name.to_string(), holds.to_string())).collect()
}

/// The title each download is linked to, in the order of the list.
fn titles(jobs: &[Job]) -> Vec<Option<String>> {
    jobs.iter().map(|j| j.title.as_ref().map(|link| link.title.to_string())).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_title_play_links_the_download_it_makes_and_one_that_was_here_without_a_title() {
    let h = Harness::new();
    let made = torrent(70, "made", &[("made.mp4", GIB)]);
    let mine = torrent(71, "mine", &[("mine.mp4", GIB)]);
    let other = torrent(69, "other", &[("other.mp4", GIB)]);
    h.get(h.torrent_file(&mine), &[]).await.unwrap();
    h.get(h.torrent_file(&other), &[]).await.unwrap();
    h.play_for(&made, &[0], Some("tt0063350")).await.unwrap();
    h.play_for(&mine, &[0], Some("tt0063350")).await.unwrap();
    let (job, _) = h.play_for(&made, &[0], Some("tt0100258")).await.unwrap();
    assert_eq!(titles(&[job]), [Some("tt0063350".to_string())], "the first title to link a download keeps it");

    let h = h.crash_and_restart().await;
    let jobs = [h.job(&made).await.unwrap(), h.job(&mine).await.unwrap(), h.job(&other).await.unwrap()];
    assert_eq!(titles(&jobs), [Some("tt0063350".to_string()), Some("tt0063350".to_string()), None]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_trial_given_up_with_nothing_on_disk_leaves_the_list_and_the_download_folder_as_it_was() {
    let h = Harness::new();
    let film = torrent(72, "film", &[("film.mp4", GIB)]);
    let theirs = h.downloads().join("holiday.mp4");
    std::fs::create_dir_all(h.downloads()).unwrap();
    std::fs::write(&theirs, b"the person's own film").unwrap();
    let (job, hold) = h.play_for(&film, &[0], Some("tt0063350")).await.unwrap();
    assert_eq!(titles(&[job]), [Some("tt0063350".to_string())]);
    h.until("the trial runs", |jobs| jobs[0].status.name() == "downloading").await;
    h.give_up(hold).await;
    h.until("the trial leaves the list", |jobs| jobs.is_empty()).await;
    assert_eq!(tree(&h.downloads()), ["holiday.mp4"]);
    assert_eq!(std::fs::read(&theirs).unwrap(), b"the person's own film");
}

/// Gives a trial up with `left` on disk and nothing of it verified: it stays on the list, paused,
/// with what is on disk as it was, and is the person's from then on.
async fn given_up_with(left: &[&str]) {
    let film = torrent(73, "film", &[("film.mp4", GIB), ("film.srt", 10)]);
    let h = Harness::new();
    let (_, hold) = h.play_for(&film, &[0], Some("tt0063350")).await.unwrap();
    h.until("the trial runs", |jobs| jobs[0].status.name() == "downloading").await;
    let last = h.downloads().join(left[left.len() - 1]);
    std::fs::create_dir_all(last.parent().unwrap()).unwrap();
    match last.extension() {
        Some(_) => std::fs::write(&last, b"what the engine wrote").unwrap(),
        None => std::fs::create_dir(&last).unwrap(),
    }
    h.give_up(hold).await;
    let jobs = h.until("the trial is paused", |jobs| jobs[0].status.name() == "paused").await;
    h.settled().await;
    assert_eq!((h.states().await, titles(&jobs)), (vec!["paused"], vec![Some("tt0063350".to_string())]));
    assert_eq!(tree(&h.downloads()), left);
    if last.is_file() {
        assert_eq!(std::fs::read(&last).unwrap(), b"what the engine wrote");
    }
    let resume = Request::Resume { refs: vec![prefix(&film)], all: false };
    assert_eq!(h.changes(resume).await.unwrap(), [(prefix(&film), "resumed".into())], "it is the person's now");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_trial_given_up_with_a_written_file_stays_on_the_list_paused_and_nothing_is_deleted() {
    given_up_with(&["film", "film/film.mp4"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_trial_given_up_with_a_folder_of_its_own_stays_on_the_list_paused_and_nothing_is_deleted() {
    given_up_with(&["film", "film/extras"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_trial_given_up_with_its_parts_file_stays_on_the_list_paused_and_nothing_is_deleted() {
    given_up_with(&[parts(73).as_str()]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_trial_given_up_after_the_engine_verified_bytes_of_it_stays_on_the_list_paused() {
    let h = Harness::new();
    let film = torrent(74, "film", &[("film.mp4", GIB), ("film.srt", 10)]);
    h.swarm.set_rate(100 * MIB);
    let (_, hold) = h.play_for(&film, &[0], Some("tt0063350")).await.unwrap();
    h.until("bytes arrive", |jobs| jobs[0].progress.verified > 0).await;
    h.give_up(hold).await;
    h.settled().await;
    assert_eq!(h.states().await, ["paused"]);
}

/// Something a person has in the download folder.
enum Theirs {
    File(&'static str, &'static str),
    Folder(&'static str),
    Link(&'static str),
}

/// A source, what a person has where it writes, the path a refusal names, and what the download
/// folder holds afterwards.
type Taken<'a> = (&'a fake::TorrentFile, &'a [Theirs], &'a str, &'a [(&'a str, &'a str)]);

// Windows makes links only for an administrator or in Developer Mode.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_title_play_makes_no_download_where_anything_already_is_and_leaves_it_as_it_was() {
    use Theirs::{File, Folder, Link};
    let film = torrent(90, "film", &[("film.mp4", 21), ("film.srt", 10)]);
    let solo = torrent(91, "solo.mp4", &[("solo.mp4", 21)]);
    let parts = parts(90);
    let cases: [Taken; 8] = [
        (
            &film,
            &[Folder("film"), File("film/film.mp4", "the person's own film")],
            "film",
            &[("film", "/"), ("film/film.mp4", "the person's own film")],
        ),
        (
            &film,
            &[Folder("film"), File("film/film.mp4", "another cut")],
            "film",
            &[("film", "/"), ("film/film.mp4", "another cut")],
        ),
        (&film, &[Folder("film")], "film", &[("film", "/")]),
        (&film, &[Link("film")], "film", &[("film", "-> ../elsewhere")]),
        (&film, &[File(".5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a.parts", "pieces")], &parts, &[(&parts, "pieces")]),
        (&solo, &[File("solo.mp4", "the person's own film")], "solo.mp4", &[("solo.mp4", "the person's own film")]),
        (&solo, &[File("solo.mp4", "another cut")], "solo.mp4", &[("solo.mp4", "another cut")]),
        (&solo, &[Link("solo.mp4")], "solo.mp4", &[("solo.mp4", "-> ../elsewhere")]),
    ];
    for (source, theirs, named, there) in cases {
        let h = Harness::new();
        let downloads = h.downloads();
        std::fs::create_dir_all(&downloads).unwrap();
        for thing in theirs {
            match thing {
                File(at, bytes) => std::fs::write(downloads.join(at), bytes).unwrap(),
                Folder(at) => std::fs::create_dir(downloads.join(at)).unwrap(),
                Link(at) => std::os::unix::fs::symlink("../elsewhere", downloads.join(at)).unwrap(),
            }
        }
        let refused = h.play_for(source, &[0], Some("tt0063350")).await.unwrap_err();
        let at = downloads.join(named);
        assert_eq!(
            (refused.code, refused.message, refused.details),
            (
                ErrorCode::PathConflict,
                format!("{} already exists, and playing a title writes only where nothing is", at.display()),
                Some(Details::Paths(vec![at.display().to_string()]))
            )
        );
        assert_eq!((h.states().await, contents(&downloads)), (Vec::new(), pairs(there)), "{named}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_play_or_get_by_hand_still_starts_over_a_file_that_is_there() {
    let h = Harness::new();
    let film = torrent(92, "film", &[("film.mp4", 21)]);
    let solo = torrent(93, "solo.mp4", &[("solo.mp4", 21)]);
    std::fs::create_dir_all(h.downloads().join("film")).unwrap();
    std::fs::write(h.downloads().join("film/film.mp4"), "the person's own film").unwrap();
    std::fs::write(h.downloads().join("solo.mp4"), "the person's own film").unwrap();
    assert_eq!(h.play(h.torrent_file(&film), &[0]).await.unwrap().job.id, film.info_hash.id());
    assert_eq!(h.get(h.torrent_file(&solo), &[]).await.unwrap().job.id, solo.info_hash.id());
    let (joined, _) = h.play_for(&film, &[0], Some("tt0063350")).await.unwrap();
    assert_eq!(joined.id, film.info_hash.id(), "a title play joins a download that is on the list");
}

#[tokio::test(flavor = "multi_thread")]
async fn getting_a_title_skips_a_source_whose_folder_already_exists_and_gets_the_next() {
    let (h, night) = night();
    let theirs = h.downloads().join("Night.of.the.Living.Dead.1968.1080p.WEB.x264");
    std::fs::create_dir_all(&theirs).unwrap();
    std::fs::write(theirs.join("Night.1968.1080p.mp4"), "the person's own film").unwrap();
    let steps = h.get_film(None).await;
    let third = night[2].info_hash.id().to_hex();
    let skipped = steps.iter().find(|s| s["type"] == "skipped" && s["release"] == third.as_str());
    assert_eq!(
        skipped.map(|s| &s["reason"]),
        Some(&serde_json::json!({
            "reason": "failed",
            "error": {
                "code": "path_conflict",
                "message": format!(
                    "{} already exists, and playing a title writes only where nothing is",
                    theirs.display()
                ),
                "hint": "move it away, or run torrential get a3a3a3 to download this torrent yourself",
                "details": { "paths": [theirs.display().to_string()] },
            },
            "text": format!("{} already exists, and playing a title writes only where nothing is", theirs.display()),
        }))
    );
    assert_eq!(step(steps.last().unwrap()), "playing tt0063350 a4a4a4 file 0 at null");
    let left = h.until("the other trials are gone", |jobs| jobs.len() == 1).await;
    assert_eq!(left[0].id, night[3].info_hash.id(), "the source in the way never became a download");
    assert_eq!(contents(&theirs), pairs(&[("Night.1968.1080p.mp4", "the person's own film")]));
}

// It shuts a folder with permission bits, which Windows does not have.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn getting_a_title_skips_a_source_when_the_disk_cannot_say_that_its_path_is_free() {
    use std::os::unix::fs::PermissionsExt;
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let (h, night) = night();
    let downloads = h.downloads();
    let theirs = downloads.join("Night.of.the.Living.Dead.1968.1080p.WEB.x264");
    std::fs::create_dir_all(&theirs).unwrap();
    std::fs::write(theirs.join("Night.1968.1080p.mp4"), "the person's own film").unwrap();
    let shut = |mode| std::fs::set_permissions(&downloads, std::fs::Permissions::from_mode(mode)).unwrap();
    shut(0o000);
    let steps = h.get_film(Some(&night[2])).await;
    shut(0o755);
    let reason = &steps[steps.len() - 2]["reason"];
    let message = format!(
        "cannot see whether {} exists, and playing a title writes only where nothing is: \
         Permission denied (os error 13)",
        theirs.display()
    );
    assert_eq!(
        (reason["reason"].as_str(), reason["error"]["code"].as_str(), reason["error"]["message"].as_str()),
        (Some("failed"), Some("path_conflict"), Some(message.as_str()))
    );
    assert_eq!(steps.last().unwrap()["type"], "failed", "the source is not played");
    assert_eq!(h.states().await, Vec::<&str>::new());
    assert_eq!(contents(&theirs), pairs(&[("Night.1968.1080p.mp4", "the person's own film")]));
}

fn pack() -> fake::TorrentFile {
    torrent(84, "Harbor.Lights.S01", &[("Harbor.Lights.S01E01.mp4", GIB), ("Harbor.Lights.S01E02.mp4", GIB)])
}

const PACK: [&str; 3] =
    ["Harbor.Lights.S01", "Harbor.Lights.S01/Harbor.Lights.S01E01.mp4", "Harbor.Lights.S01/Harbor.Lights.S01E02.mp4"];

#[tokio::test(flavor = "multi_thread")]
async fn a_get_by_hand_makes_a_download_under_test_the_persons() {
    for patterns in [&["*"][..], &[]] {
        let h = Harness::new();
        let (pack, downloads) = (pack(), h.downloads());
        let (_, creator) = h.play_for(&pack, &[0], Some("tt9999901")).await.unwrap();
        h.get(h.torrent_file(&pack), patterns).await.unwrap();
        h.until("it runs", |jobs| jobs[0].status.name() == "downloading").await;
        write(&downloads.join(PACK[1]));
        write(&downloads.join(PACK[2]));
        h.give_up(creator).await;
        h.settled().await;
        assert_eq!(
            (h.states().await, tree(&downloads)),
            (vec!["downloading"], PACK.map(String::from).to_vec()),
            "getting {patterns:?}"
        );
    }
}

/// What a download was before a title play tested it.
#[derive(Clone, Copy, Debug)]
enum Was {
    Made,
    Paused,
    Stopped,
}

#[tokio::test(flavor = "multi_thread")]
async fn a_download_a_person_names_in_a_command_during_a_trial_is_left_as_they_left_it() {
    use Was::{Made, Paused, Stopped};
    let cases = [
        (Made, "get", "downloading"),
        (Made, "pause", "paused"),
        (Made, "resume", "downloading"),
        (Made, "verify", "downloading"),
        (Paused, "get", "downloading"),
        (Paused, "pause", "paused"),
        (Paused, "resume", "downloading"),
        (Paused, "verify", "downloading"),
        (Stopped, "get", "downloading"),
        (Stopped, "resume", "downloading"),
    ];
    for (was, command, left) in cases {
        let h = Harness::new();
        let film = torrent(94, "film", &[("film.mp4", GIB)]);
        let refs = vec![prefix(&film)];
        match was {
            Made => {}
            Paused => {
                h.get(h.torrent_file(&film), &[]).await.unwrap();
                h.changes(Request::Pause { refs: refs.clone() }).await.unwrap();
            }
            Stopped => {
                h.swarm.withhold(film.info_hash.id(), u32::MAX);
                h.get(h.torrent_file(&film), &[]).await.unwrap();
                h.until("it stops with no source", |jobs| jobs[0].status.name() == "error").await;
                h.swarm.withhold(film.info_hash.id(), 0);
            }
        }
        let (_, hold) = h.play_for(&film, &[0], Some("tt0063350")).await.unwrap();
        h.until("the trial runs", |jobs| jobs[0].status.name() == "downloading").await;
        let changed = match command {
            "get" => h.get(h.torrent_file(&film), &[]).await.map(drop),
            "pause" => h.changes(Request::Pause { refs }).await.map(drop),
            "resume" => h.changes(Request::Resume { refs, all: false }).await.map(drop),
            _ => h.changes(Request::Verify { reference: prefix(&film), repair: false }).await.map(drop),
        };
        assert_eq!(changed, Ok(()), "{command}");
        h.give_up(hold).await;
        h.settled().await;
        h.until("a check ends", |jobs| jobs.iter().all(|j| j.status.name() != "checking")).await;
        assert_eq!(h.states().await, [left], "{command} on a download that was {was:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_command_for_every_download_leaves_a_trial_to_the_play_testing_it() {
    let h = Harness::new();
    let film = torrent(95, "film", &[("film.mp4", GIB)]);
    let (_, hold) = h.play_for(&film, &[0], Some("tt0063350")).await.unwrap();
    h.until("the trial runs", |jobs| jobs[0].status.name() == "downloading").await;
    let resume = Request::Resume { refs: Vec::new(), all: true };
    assert_eq!(h.changes(resume).await.unwrap(), Vec::<(String, String)>::new());
    h.give_up(hold).await;
    h.until("the trial leaves the list", |jobs| jobs.is_empty()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_play_of_another_title_holds_the_download_until_it_gives_up_too() {
    let h = Harness::new();
    let film = torrent(85, "film", &[("film.mp4", GIB)]);
    let (_, creator) = h.play_for(&film, &[0], Some("tt0063350")).await.unwrap();
    let (_, other) = h.play_for(&film, &[0], Some("tt0100258")).await.unwrap();
    h.until("it runs", |jobs| jobs[0].status.name() == "downloading").await;
    h.give_up(creator).await;
    h.settled().await;
    assert_eq!(h.states().await, ["downloading"]);
    h.give_up(other).await;
    h.until("it leaves the list", |jobs| jobs.is_empty()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_download_left_under_test_when_the_engine_stopped_stays_as_it_is() {
    let h = Harness::new();
    let film = torrent(86, "film", &[("film.mp4", GIB)]);
    h.play_for(&film, &[0], Some("tt0063350")).await.unwrap();
    let h = h.crash_and_restart().await;
    let (_, later) = h.play_for(&film, &[0], Some("tt0063350")).await.unwrap();
    h.give_up(later).await;
    h.settled().await;
    assert_eq!(h.states().await, ["downloading"], "the play that made it is gone, so it is no play's to remove");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_play_whose_answer_cannot_be_delivered_gives_its_source_up_at_once() {
    let h = Harness::new();
    let made = torrent(87, "made", &[("made.mp4", GIB)]);
    let mine = torrent(88, "mine", &[("mine.mp4", GIB)]);
    h.get(h.torrent_file(&mine), &[]).await.unwrap();
    let pause = Request::Pause { refs: vec![prefix(&mine)] };
    assert_eq!(h.changes(pause).await.unwrap(), [(prefix(&mine), "paused".into())]);
    for t in [&made, &mine] {
        let (play, _) = h.play_command(t, &[0], Some("tt0063350"));
        let (reply, gone) = tokio::sync::oneshot::channel();
        drop(gone);
        h.running.ctx.owner.tell(Command::Play { play: Box::new(play), reply });
    }
    let jobs = h.until("the download the play made is gone", |jobs| jobs.len() == 1).await;
    let states: Vec<(String, &str)> = jobs.iter().map(|j| (j.name.clone().unwrap(), j.status.name())).collect();
    assert_eq!(states, [("mine".to_string(), "paused")], "the other is paused again");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hold_given_up_twice_or_never_taken_changes_nothing() {
    let h = Harness::new();
    let film = torrent(81, "film", &[("film.mp4", GIB)]);
    let (_, first) = h.play_for(&film, &[0], Some("tt0063350")).await.unwrap();
    let (_, second) = h.play_for(&film, &[0], Some("tt0063350")).await.unwrap();
    h.until("it runs", |jobs| jobs[0].status.name() == "downloading").await;
    h.give_up(Hold::fresh()).await;
    h.give_up(first).await;
    h.give_up(first).await;
    h.settled().await;
    assert_eq!(h.states().await, ["downloading"], "the second play still tests it");
    h.give_up(second).await;
    h.until("it leaves the list", |jobs| jobs.is_empty()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_download_two_plays_test_stays_until_both_give_up_and_stays_for_good_once_it_plays() {
    let film = torrent(82, "film", &[("film.mp4", GIB)]);
    let shared = |written: bool| {
        let film = &film;
        async move {
            let h = Harness::new();
            let (_, first) = h.play_for(film, &[0], Some("tt0063350")).await.unwrap();
            let (_, second) = h.play_for(film, &[0], Some("tt0063350")).await.unwrap();
            h.until("it runs", |jobs| jobs[0].status.name() == "downloading").await;
            if written {
                write(&h.downloads().join("film/film.mp4"));
                write(&h.downloads().join(parts(82)));
            }
            (h, first, second)
        }
    };
    let there = || vec![parts(82), "film".to_string(), "film/film.mp4".to_string()];

    let (h, first, second) = shared(true).await;
    h.give_up(first).await;
    h.settled().await;
    assert_eq!((h.states().await, tree(&h.downloads())), (vec!["downloading"], there()), "the second still tests it");
    h.played(&film).await;
    h.give_up(second).await;
    h.settled().await;
    assert_eq!((h.states().await, tree(&h.downloads())), (vec!["downloading"], there()), "it plays, so it stays");

    let (h, first, second) = shared(true).await;
    h.played(&film).await;
    h.give_up(first).await;
    h.give_up(second).await;
    h.settled().await;
    assert_eq!((h.states().await, tree(&h.downloads())), (vec!["downloading"], there()), "it played first");

    let (h, first, second) = shared(true).await;
    h.give_up(second).await;
    h.give_up(first).await;
    h.settled().await;
    assert_eq!((h.states().await, tree(&h.downloads())), (vec!["paused"], there()), "neither played it");

    let (h, first, second) = shared(false).await;
    h.give_up(second).await;
    h.settled().await;
    assert_eq!(h.states().await, ["downloading"], "the first still tests it");
    h.give_up(first).await;
    h.until("neither played it and it wrote nothing, so it leaves the list", |jobs| jobs.is_empty()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_title_downloaded_with_get_comes_in_plain_order_until_it_is_played() {
    let (h, night) = night();
    let id = night[3].info_hash.id();
    let ask = || TitleRequest { video: "tt0063350".parse().unwrap(), source: Some(prefix(&night[3])) };
    let Response::GetTitle { reply, .. } = h.ask_cli(Request::GetTitle(ask())).await else {
        panic!("get answers a title")
    };
    assert_eq!((reply.job.id, h.swarm.streamed(id)), (id, false));
    let Response::PlayTitle { reply, .. } = h.ask_cli(Request::PlayTitle(ask())).await else {
        panic!("play answers a title")
    };
    assert_eq!((reply.job.id, h.swarm.streamed(id)), (id, true));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_download_that_played_and_was_paused_is_paused_again_when_a_later_play_gives_it_up() {
    let h = Harness::new();
    let film = torrent(83, "film", &[("film.mp4", GIB)]);
    h.play_for(&film, &[0], Some("tt0063350")).await.unwrap();
    h.played(&film).await;
    let pause = Request::Pause { refs: vec![prefix(&film)] };
    assert_eq!(h.changes(pause).await.unwrap(), [(prefix(&film), "paused".into())]);
    let (_, later) = h.play_for(&film, &[0], Some("tt0063350")).await.unwrap();
    h.until("the later play resumes it", |jobs| jobs[0].status.name() == "downloading").await;
    h.give_up(later).await;
    assert_eq!(h.states().await, ["paused"]);
}

/// Starts a play of the film from `source` alone, and answers it once it waits for the source's
/// first bytes.
async fn testing(h: &Harness, source: &fake::TorrentFile) -> tokio::task::JoinHandle<()> {
    let ctx = h.running.ctx.clone();
    let ask = PlayTitle {
        video: "tt0063350".parse().unwrap(),
        pin: Some(ReleaseId::Torrent(source.info_hash.id())),
        replace: None,
        leaving: None,
        why: None,
        player: Player::External,
        plays: torrential_core::Plays::BROWSER,
        to: Destination::Plays,
        hidden: Default::default(),
        user: Some("ada".into()),
        held_only: false,
    };
    let (told, mut steps) = tokio::sync::mpsc::unbounded_channel();
    let play = tokio::spawn(async move {
        let report = move |event| drop(told.send(event));
        attempt::run(&ctx, ask, report).await;
    });
    while let Some(event) = steps.recv().await {
        if matches!(event, AttemptEvent::Check { check: Check::FirstBytes }) {
            return play;
        }
    }
    panic!("the play ended before it waited for first bytes");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_play_that_goes_away_leaves_the_source_another_play_tests_and_the_last_to_go_stops_it() {
    let (h, night) = night_with(Outside { timing: PATIENT, ..Outside::default() });
    h.swarm.set_rate(0);
    let first = testing(&h, &night[3]).await;
    let second = testing(&h, &night[3]).await;
    let folder = h.play_folder(&night[3]);
    write(&folder.join("night_of_the_living_dead/night_of_the_living_dead.mp4"));
    let on_disk = ["night_of_the_living_dead", "night_of_the_living_dead/night_of_the_living_dead.mp4"];

    first.abort();
    let _ = first.await;
    h.settled().await;
    // The file written above is checked before the download goes on, and a slow machine is still checking here.
    h.until("its check ends", |jobs| jobs[0].status.name() == "downloading").await;
    assert_eq!((h.states().await, tree(&folder)), (vec!["downloading"], on_disk.map(String::from).to_vec()));

    second.abort();
    let _ = second.await;
    h.until("the last play to go pauses it", |jobs| jobs[0].status.name() == "paused").await;
    h.settled().await;
    assert_eq!((h.states().await, tree(&folder)), (vec!["paused"], on_disk.map(String::from).to_vec()));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_download_played_by_hand_stays_as_it_is_when_the_play_testing_it_gives_up() {
    let h = Harness::new();
    let film = torrent(77, "film", &[("film.mp4", GIB)]);
    let (_, hold) = h.play_for(&film, &[0], Some("tt0063350")).await.unwrap();
    h.play(super::magnet(&film), &[0]).await.unwrap();
    h.give_up(hold).await;
    h.settled().await;
    assert_eq!(h.states().await, ["downloading"]);
}

impl Harness {
    /// Keeps every write to the engine's state from landing until the answer is dropped, as
    /// another process holding the database does.
    fn lock_state(&self) -> rusqlite::Connection {
        let other = rusqlite::Connection::open(self.dir.path().join("state.db")).unwrap();
        other.execute_batch("BEGIN IMMEDIATE").unwrap();
        other
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_play_whose_playing_cannot_be_recorded_keeps_its_hold_and_can_still_give_the_source_up() {
    let h = Harness::new();
    let film = torrent(96, "film", &[("film.mp4", GIB)]);
    let (_, hold) = h.play_for(&film, &[0], Some("tt0063350")).await.unwrap();
    h.until("the trial runs", |jobs| jobs[0].status.name() == "downloading").await;
    let locked = h.lock_state();
    let id = film.info_hash.id();
    let recorded = h.running.ctx.owner.ask(|reply| Command::Played { id, reply }).await;
    assert_eq!(recorded.map_err(|e| e.code), Err(ErrorCode::StateCorrupt));
    drop(locked);
    h.give_up(hold).await;
    h.until("the trial leaves the list", |jobs| jobs.is_empty()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_trial_whose_pause_cannot_be_recorded_is_put_back_at_the_next_release_or_when_the_engine_stops() {
    let film = torrent(97, "film", &[("film.mp4", GIB)]);
    let given_up_while_locked = || async {
        let h = Harness::new();
        let (_, hold) = h.play_for(&film, &[0], Some("tt0063350")).await.unwrap();
        h.until("the trial runs", |jobs| jobs[0].status.name() == "downloading").await;
        let locked = h.lock_state();
        h.give_up(hold).await;
        drop(locked);
        h.settled().await;
        assert_eq!(h.states().await, ["downloading"], "the pause did not land, so the trial still runs");
        h
    };

    let h = given_up_while_locked().await;
    h.give_up(Hold::fresh()).await;
    h.until("the trial leaves the list", |jobs| jobs.is_empty()).await;

    let h = given_up_while_locked().await;
    let (reply, stopped) = tokio::sync::oneshot::channel();
    h.running.ctx.owner.tell(Command::Shutdown { reply });
    stopped.await.unwrap();
    let h = h.restart_after(|| ()).await;
    assert_eq!(h.states().await, Vec::<&str>::new());
}

/// A trial given up while the engine has yet to say it stopped writing, so what the trial is
/// owed still waits.
async fn stopped_before_it_was_put_back(written: Option<&[u8]>) -> (Harness, PathBuf) {
    let gate = Gate::default();
    let engine = Gated { port: fake::Engine::new(Swarm::new(0)), gate: gate.clone() };
    let h = Harness::with_engine(|_| Box::new(engine), fake::parse);
    let film = torrent(80, "film", &[("film.mp4", GIB)]);
    let (_, hold) = h.play_for(&film, &[0], Some("tt0063350")).await.unwrap();
    h.until("the trial runs", |jobs| jobs[0].status.name() == "downloading").await;
    let file = h.downloads().join("film/film.mp4");
    std::fs::create_dir_all(h.downloads()).unwrap();
    if let Some(bytes) = written {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, bytes).unwrap();
    }
    gate.close();
    h.give_up(hold).await;
    gate.until_held(1).await;
    (h, file)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restart_while_a_trial_waits_to_be_put_back_changes_nothing_on_disk() {
    let (h, file) = stopped_before_it_was_put_back(Some(b"what the engine wrote")).await;
    let h = h.restart_after(|| ()).await;
    assert_eq!(std::fs::read(&file).unwrap(), b"what the engine wrote");
    assert_eq!(
        (h.states().await, tree(&h.downloads())),
        (vec!["paused"], vec!["film".to_string(), "film/film.mp4".into()])
    );

    let (h, _) = stopped_before_it_was_put_back(None).await;
    let h = h.restart_after(|| ()).await;
    h.settled().await;
    assert_eq!(tree(&h.downloads()), Vec::<String>::new());
    assert_eq!(h.states().await, ["paused"], "what the trial was owed is forgotten, so it stays on the list");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_episode_in_a_season_pack_plays_the_file_whose_name_reads_as_it() {
    let pack = torrent(
        0xb1,
        "Harbor.Lights.S01.1080p.WEB.x264",
        &[
            ("Harbor.Lights.S01E01.1080p.WEB.x264.mp4", 900 * MIB),
            ("Harbor.Lights.S01E02.1080p.WEB.x264.mp4", 900 * MIB),
            ("Harbor.Lights.S01E02.1080p.WEB.x264.srt", 40_000),
            ("Harbor.Lights.S01E03.1080p.WEB.x264.mp4", 900 * MIB),
        ],
    );
    let other = torrent(0xb2, "Harbor.Lights.S02E01.1080p.WEB.x264", &[("Harbor.Lights.S02E01.mp4", 900 * MIB)]);
    let catalog = vec![listed(&other, "knaben", Some(30)), listed(&pack, "knaben", Some(20))];
    let h = Harness::with_search(fake::Search::scripted(
        catalog,
        vec![fake::Source::answers("knaben", 0)],
        BTreeMap::new(),
    ));
    h.swarm.publish(pack.clone());
    h.swarm.set_rate(GIB);
    assert_eq!(
        h.play_title("tt9999901:1:2", None, None).await,
        [
            "resolved tt9999901:1:2 Harbor Lights",
            "searched 1",
            "trying 1 of 1 Harbor.Lights.S01.1080p.WEB.x264",
            "check file_list",
            "check start",
            "check first_bytes",
            "playing tt9999901:1:2 b1b1b1 file 1 at null",
        ]
    );
    let job = h.job(&pack).await.unwrap();
    let link = job.title.unwrap();
    assert_eq!(
        (job.selection, link.title.as_str(), link.span.to_string()),
        (
            torrential_core::Selection::Patterns(vec![
                "Harbor.Lights.S01E02.1080p.WEB.x264.mp4".into(),
                "Harbor.Lights.S01E02.1080p.WEB.x264.srt".into()
            ]),
            "tt9999901",
            "s1".to_string()
        )
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_download_here_that_holds_the_film_plays_before_any_search() {
    let (h, night) = night();
    h.play_for(&night[3], &[0], Some("tt0063350")).await.unwrap();
    assert_eq!(
        h.play_title("tt0063350", None, None).await,
        [
            "resolved tt0063350 Night of the Living Dead",
            "trying 1 of 1 night_of_the_living_dead",
            "check file_list",
            "check start",
            "check first_bytes",
            "playing tt0063350 a4a4a4 file 0 at null",
        ]
    );
    assert_eq!(h.search.searches(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn while_the_torrent_interface_is_down_a_title_play_fails_at_once_unless_its_film_is_here() {
    let (h, night) = night();
    h.play_for(&night[3], &[0], Some("tt0063350")).await.unwrap();
    h.until("the film is here", |jobs| jobs[0].status.name() == "done").await;
    h.swarm.interface("wg0", false);
    while h.running.ctx.owner.ask(|reply| Command::WaitingFor { reply }).await.unwrap().is_none() {
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(
        h.play_title("tt0063350", None, None).await,
        [
            "resolved tt0063350 Night of the Living Dead",
            "trying 1 of 1 night_of_the_living_dead",
            "check file_list",
            "check start",
            "check first_bytes",
            "playing tt0063350 a4a4a4 file 0 at null",
        ]
    );
    assert_eq!(
        h.play_title("tt0100258", None, None).await,
        [
            "resolved tt0100258 Night of the Living Dead",
            "failed network_unavailable: torrential is waiting for wg0, the torrent.interface in config.yaml, to come up []",
        ]
    );
    assert_eq!((h.search.searches(), h.status().await.len()), (0, 1), "no source was looked for or tried");

    let stalled = night[2].info_hash.id();
    h.play_title("tt0063350", None, Some(stalled)).await;
    let video = "tt0063350".parse().unwrap();
    let why = h.running.ctx.titles.health.why(ReleaseId::Torrent(stalled), &video, torrential_core::time::now());
    assert_eq!(why, None, "it could not have sent anything");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_title_whose_download_is_here_plays_while_the_catalog_search_is_unreachable() {
    let h = Harness::with_titles(Arc::new(catalog_port::Fake::without_search()));
    let film = torrent(0xa4, "night_of_the_living_dead", &[("night_of_the_living_dead.mp4", 700 * MIB)]);
    h.swarm.publish(film.clone());
    h.swarm.set_rate(GIB);
    h.play_for(&film, &[0], Some("tt0063350")).await.unwrap();
    h.played(&film).await;
    assert_eq!(
        h.play_title("tt0063350", None, None).await,
        [
            "resolved tt0063350 Night of the Living Dead",
            "trying 1 of 1 night_of_the_living_dead",
            "check file_list",
            "check start",
            "check first_bytes",
            "playing tt0063350 a4a4a4 file 0 at null",
        ]
    );
    assert_eq!(
        h.play_title("tt0100258", None, None).await,
        [
            "resolved tt0100258 Night of the Living Dead",
            "failed fetch_failed: cannot search IMDb or Cinemeta: no network []",
        ],
        "a title with no download here needs the search"
    );
    assert_eq!(h.search.searches(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_download_here_that_stopped_on_an_error_waits_for_the_search() {
    let (h, night) = night();
    h.play_for(&night[2], &[0], Some("tt0063350")).await.unwrap();
    h.until("it stops with no source", |jobs| jobs[0].status.name() == "error").await;
    assert_eq!(
        h.play_title("tt0063350", None, None).await[..3],
        [
            "resolved tt0063350 Night of the Living Dead",
            "searched 4",
            "trying 1 of 4 Night.of.the.Living.Dead.1968.1080p.WEB.x264",
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_source_whose_file_list_arrives_in_time_plays_while_a_slow_disk_holds_up_the_engine() {
    let film = torrent(0xb7, "Night.of.the.Living.Dead.1968.1080p.WEB.x264", &[("Night.1968.1080p.mp4", 3 * GIB)]);
    let catalog = vec![listed(&film, "knaben", Some(40))];
    let search = fake::Search::scripted(catalog, vec![fake::Source::answers("knaben", 0)], BTreeMap::new());
    let gate = Gate::holding(|event| matches!(event, EngineEvent::Metadata { .. }));
    let h = Harness::with_outside(search, Outside { gate: Some(gate.clone()), ..Outside::default() });
    h.swarm.publish(film.clone());
    h.swarm.set_rate(GIB);
    gate.close();
    let slow_disk = async {
        gate.until_held(1).await;
        let locked = h.lock_state();
        gate.open();
        tokio::time::sleep(TIMING.file_list + std::time::Duration::from_millis(200)).await;
        drop(locked);
    };

    let (steps, ()) = tokio::join!(h.play_title("tt0063350", None, None), slow_disk);

    assert_eq!(
        steps,
        [
            "resolved tt0063350 Night of the Living Dead",
            "searched 1",
            "trying 1 of 1 Night.of.the.Living.Dead.1968.1080p.WEB.x264",
            "check file_list",
            "check start",
            "check first_bytes",
            "playing tt0063350 b7b7b7 file 0 at null",
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_play_starts_on_a_lawful_catalog_at_once_and_does_not_wait_for_a_slow_index() {
    let dead = torrent(0xc1, "Night.of.the.Living.Dead.1968.DVDRip.x264", &[("Night.1968.mp4", 700 * MIB)]);
    let good = torrent(0xc2, "Night.of.the.Living.Dead.1968.1080p.WEB.x264", &[("Night.1968.1080p.mp4", 3 * GIB)]);
    let catalog = vec![listed(&dead, "archive.org", None), listed(&good, "knaben", Some(40))];
    let script = vec![
        fake::Source::answers("archive.org", 0),
        fake::Source::answers("knaben", 300),
        fake::Source::answers("nyaa", 5000),
    ];
    let h = Harness::with_search(fake::Search::scripted(catalog, script, BTreeMap::new()));
    h.swarm.publish(good.clone());
    h.swarm.set_rate(GIB);
    let started = std::time::Instant::now();
    assert_eq!(
        h.play_title("tt0063350", None, None).await,
        [
            "resolved tt0063350 Night of the Living Dead",
            "searched 1",
            "trying 1 of 1 Night.of.the.Living.Dead.1968.DVDRip.x264",
            "check file_list",
            r#"skipped c1c1c1 {"reason":"no_file_list","waited_s":1,"text":"no peer sent its file list in 1s"}"#,
            "trying 2 of 2 Night.of.the.Living.Dead.1968.1080p.WEB.x264",
            "check file_list",
            "check start",
            "check first_bytes",
            "playing tt0063350 c2c2c2 file 0 at null",
        ]
    );
    assert!(started.elapsed() < std::time::Duration::from_secs(4), "it took {:?}", started.elapsed());
}

#[tokio::test(flavor = "multi_thread")]
async fn three_dead_swarms_in_a_row_cost_one_wait_for_a_file_list() {
    let name = |n: u8, screen: &str| (n, format!("Night.of.the.Living.Dead.1968.{screen}.WEB.x264"));
    let night = [name(0xd1, "480p"), name(0xd2, "576p"), name(0xd3, "720p"), name(0xd4, "1080p")]
        .map(|(n, name)| torrent(n, &name, &[("Night.1968.mp4", GIB)]));
    let catalog = night.iter().map(|t| listed(t, "knaben", Some(40))).collect();
    let search = fake::Search::scripted(catalog, vec![fake::Source::answers("knaben", 0)], BTreeMap::new());
    let file_list = std::time::Duration::from_secs(1);
    let h = Harness::with_outside(search, Outside { timing: Timing { file_list, ..TIMING }, ..Outside::default() });
    h.swarm.publish(night[3].clone());
    h.swarm.set_rate(GIB);
    let started = std::time::Instant::now();
    let steps = h.play_title("tt0063350", None, None).await;
    let took = started.elapsed();
    assert_eq!(
        steps,
        [
            "resolved tt0063350 Night of the Living Dead",
            "searched 4",
            "trying 1 of 4 Night.of.the.Living.Dead.1968.480p.WEB.x264",
            "check file_list",
            r#"skipped d1d1d1 {"reason":"no_file_list","waited_s":1,"text":"no peer sent its file list in 1s"}"#,
            "trying 2 of 4 Night.of.the.Living.Dead.1968.1080p.WEB.x264",
            "check file_list",
            "check start",
            "check first_bytes",
            "playing tt0063350 d4d4d4 file 0 at null",
        ]
    );
    assert!(took < 2 * file_list, "the play took {took:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_paused_download_a_trial_resumes_is_paused_again_when_it_does_not_start() {
    let (h, night) = night();
    h.get(h.torrent_file(&night[2]), &[]).await.unwrap();
    let pause = torrential_core::protocol::Request::Pause { refs: vec![prefix(&night[2])] };
    assert_eq!(h.changes(pause).await.unwrap(), [(prefix(&night[2]), "paused".into())]);
    assert_eq!(
        h.play_title("tt0063350", Some(&night[2]), None).await[1..7],
        [
            "searched 4",
            "trying 1 of 1 Night.of.the.Living.Dead.1968.1080p.WEB.x264",
            "check file_list",
            "check start",
            "check first_bytes",
            r#"skipped a3a3a3 {"reason":"no_data","waited_s":1,"text":"no data arrived in 1s"}"#,
        ]
    );
    assert_eq!(h.states().await, ["paused"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn replace_plays_another_source_and_the_one_that_stalled_stops_once_no_one_streams_it() {
    let (h, night) = night();
    h.swarm.withhold(night[2].info_hash.id(), 0);
    h.swarm.set_rate(100 * MIB);
    let first = h.play_title("tt0063350", None, None).await;
    assert_eq!(first.last().unwrap(), "playing tt0063350 a3a3a3 file 0 at null");
    let stalled = night[2].info_hash.id();
    // Someone else watches it, from the first byte to one that is long in coming.
    let mut bo = Reader::connect(&h).await;
    let path = format!("/{}/0/Night.1968.1080p.mp4", stalled.to_hex());
    let bo = tokio::spawn(async move { bo.get(&path, "bytes=0-").await });
    assert_eq!(
        h.play_title("tt0063350", None, Some(stalled)).await,
        [
            "resolved tt0063350 Night of the Living Dead",
            "searched 4",
            "trying 1 of 3 night_of_the_living_dead",
            "check file_list",
            "check start",
            "check first_bytes",
            "playing tt0063350 a4a4a4 file 0 at null",
        ],
        "the sources that failed a moment ago go last"
    );
    let state = || async { h.job(&night[2]).await.unwrap().status.name() };
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    assert_eq!(state().await, "downloading", "someone else watches it");
    let video = "tt0063350".parse().unwrap();
    let why = h.running.ctx.titles.health.why(ReleaseId::Torrent(stalled), &video, torrential_core::time::now());
    assert_eq!(why, None, "it still sends");
    bo.abort();
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while state().await != "paused" {
        assert!(std::time::Instant::now() < deadline, "no one watches it any more");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(h.search.forgotten().contains(&ReleaseId::Torrent(stalled)), "the stalled source's live count is dropped");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_source_replaced_for_want_of_its_index_goes_last_though_it_still_sends() {
    let (h, night) = night();
    let late = night[2].info_hash.id();
    h.swarm.withhold(late, u32::MAX);
    let _held = h.play_for(&night[2], &[0], Some("tt0063350")).await.unwrap();
    h.played(&night[2]).await;
    assert!(media::keyframes(&h.running.ctx, late, 0).await.is_err(), "its index has not arrived");
    h.swarm.withhold(late, 0);
    h.swarm.set_rate(100 * MIB);
    h.until("sending", |jobs| jobs[0].progress.down_rate > 0).await;
    let (health, now) = (&h.running.ctx.titles.health, torrential_core::time::now());
    for other in ["tt0000001", "tt0000002"] {
        let other = other.parse().unwrap();
        health.failed(ReleaseId::Torrent(late), &other, Skip::Stalled, now);
        health.counts(ReleaseId::Torrent(late), &other, now);
    }
    let steps = h.play_title("tt0063350", None, Some(late)).await;
    assert_eq!(steps.last().unwrap(), "playing tt0063350 a4a4a4 file 0 at null");
    let video = "tt0063350".parse().unwrap();
    assert_eq!(health.why(ReleaseId::Torrent(late), &video, now), Some(Skip::Stalled));
    assert!(!health.blocked(ReleaseId::Torrent(late), now), "a late index is no third strike");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_release_pinned_by_the_id_it_was_found_as_plays_again_once_it_downloads_here() {
    let film = torrent(0xe3, "night_of_the_living_dead", &[("night_of_the_living_dead.mp4", 700 * MIB)]);
    let other = torrent(0xe4, "Night.of.the.Living.Dead.1968.720p.x264", &[("Night.1968.720p.mp4", 2 * GIB)]);
    let url = "https://index.example/night.torrent";
    let link = ReleaseId::Locator(LocatorId::from_bytes([0xef; 20]));
    let by_link =
        Release { id: link, magnet: None, torrent_url: Some(url.into()), ..listed(&film, "archive.org", None) };
    let script = vec![fake::Source::answers("knaben", 0), fake::Source::answers("archive.org", 0)];
    let torrents = BTreeMap::from([(url.to_string(), film.bytes())]);
    let catalog = vec![listed(&other, "knaben", Some(40)), by_link];
    let h = Harness::with_search(fake::Search::scripted(catalog, script, torrents));
    h.swarm.publish(film.clone());
    h.swarm.publish(other.clone());
    h.swarm.set_rate(100 * MIB);
    let play = || async {
        let ask = PlayTitle {
            video: "tt0063350".parse().unwrap(),
            pin: Some(link),
            replace: None,
            leaving: None,
            why: None,
            player: Player::External,
            plays: torrential_core::Plays::BROWSER,
            to: Destination::Plays,
            hidden: Default::default(),
            user: None,
            held_only: false,
        };
        let mut last = String::new();
        attempt::run(&h.running.ctx, ask, |event| last = step(&serde_json::to_value(event).unwrap())).await;
        last
    };
    assert_eq!(play().await, "playing tt0063350 e3e3e3 file 0 at null");
    assert_eq!(play().await, "playing tt0063350 e3e3e3 file 0 at null", "listed as the download it is now");
}

#[tokio::test(flavor = "multi_thread")]
async fn replace_skips_a_release_whose_torrent_file_turns_out_to_be_the_stalled_download() {
    let stalled = torrent(0xe1, "Night.of.the.Living.Dead.1968.1080p.WEB.x264", &[("Night.1968.1080p.mp4", 3 * GIB)]);
    let other = torrent(0xe2, "night_of_the_living_dead", &[("night_of_the_living_dead.mp4", 700 * MIB)]);
    let url = "https://index.example/night.torrent";
    let by_link = Release {
        id: ReleaseId::Locator(LocatorId::from_bytes([0xee; 20])),
        magnet: None,
        torrent_url: Some(url.into()),
        ..listed(&stalled, "knaben", Some(40))
    };
    let catalog = vec![by_link, listed(&other, "archive.org", None)];
    let script = vec![fake::Source::answers("knaben", 0), fake::Source::answers("archive.org", 0)];
    let torrents = BTreeMap::from([(url.to_string(), stalled.bytes())]);
    let h = Harness::with_search(fake::Search::scripted(catalog, script, torrents));
    h.swarm.publish(stalled.clone());
    h.swarm.publish(other.clone());
    h.swarm.set_rate(100 * MIB);
    // Played for the film by its torrent, so no listing names it until its .torrent file is read.
    h.play_for(&stalled, &[0], Some("tt0063350")).await.unwrap();
    h.played(&stalled).await;
    assert_eq!(
        h.play_title("tt0063350", None, Some(stalled.info_hash.id())).await,
        [
            "resolved tt0063350 Night of the Living Dead",
            "searched 2",
            "trying 1 of 2 Night.of.the.Living.Dead.1968.1080p.WEB.x264",
            "check file_list",
            r#"skipped ueeeee {"reason":"stalled","text":"it stalled"}"#,
            "trying 2 of 2 night_of_the_living_dead",
            "check file_list",
            "check start",
            "check first_bytes",
            "playing tt0063350 e2e2e2 file 0 at null",
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_download_found_by_its_torrent_link_is_listed_once_and_still_answers_to_that_id() {
    let night = torrent(0xe3, "Night.of.the.Living.Dead.1968.1080p.WEB.x264", &[("Night.1968.1080p.mp4", 2 * GIB)]);
    let url = "https://index.example/night.torrent";
    let by_link = Release {
        id: ReleaseId::Locator(LocatorId::from_bytes([0xed; 20])),
        magnet: None,
        torrent_url: Some(url.into()),
        ..listed(&night, "knaben", Some(40))
    };
    let script = vec![fake::Source::answers("knaben", 0)];
    let torrents = BTreeMap::from([(url.to_string(), night.bytes())]);
    let h = Harness::with_search(fake::Search::scripted(vec![by_link], script, torrents));
    h.swarm.publish(night.clone());
    h.swarm.set_rate(100 * MIB);
    let first = h.play_title("tt0063350", None, None).await;
    assert_eq!(first.last().unwrap(), "playing tt0063350 e3e3e3 file 0 at null");

    let Response::Sources { sources } = h.ask(Request::Sources { video: "tt0063350".parse().unwrap() }).await else {
        panic!("not a list of sources")
    };
    let rows: Vec<(String, &str, &[String])> = sources
        .result
        .releases
        .iter()
        .map(|r| (r.id.to_ref()[..6].to_string(), r.name.as_str(), r.sources.as_slice()))
        .collect();
    assert_eq!(
        rows,
        [("e3e3e3".to_string(), "Night.of.the.Living.Dead.1968.1080p.WEB.x264", &["knaben".to_string()][..])]
    );

    let ask = TitleRequest { video: "tt0063350".parse().unwrap(), source: Some("uededed".into()) };
    let Response::PlayTitle { reply, .. } = h.ask_cli(Request::PlayTitle(ask)).await else {
        panic!("a source named by the ID it was listed under before its download plays")
    };
    assert_eq!(reply.job.id, night.info_hash.id());
}

#[tokio::test(flavor = "multi_thread")]
async fn replace_with_no_other_source_fails_and_leaves_the_stalled_download_alone() {
    let (h, night) = night();
    h.swarm.set_rate(100 * MIB);
    let first = h.play_title("tt0063350", None, None).await;
    assert_eq!(first.last().unwrap(), "playing tt0063350 a4a4a4 file 0 at null");
    let id = night[3].info_hash.id();
    h.until("it is past its check", |jobs| jobs.iter().any(|j| j.id == id && j.status.name() == "downloading")).await;
    let before = h.job(&night[3]).await.unwrap();
    let steps = h.play_title("tt0063350", None, Some(id)).await;
    assert_eq!(
        steps.last().unwrap(),
        concat!(
            "failed no_source: no other source of Night of the Living Dead (1968) plays now [",
            r#""a3a3a3 {\"reason\":\"no_data\",\"waited_s\":1,\"text\":\"no data arrived in 1s\"}", "#,
            r#""a1a1a1 {\"reason\":\"no_file_list\",\"waited_s\":1,\"text\":\"no peer sent its file list in 1s\"}", "#,
            r#""a2a2a2 {\"reason\":\"no_video\",\"text\":\"none of its files is the video\"}"]"#
        )
    );
    let after = h.job(&night[3]).await.unwrap();
    assert_eq!(
        (after.status.name(), after.selection, after.title),
        (before.status.name(), before.selection, before.title)
    );
    h.until("the trials it made are gone", |jobs| jobs.len() == 1).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pinned_source_that_fails_is_the_only_one_tried() {
    let (h, night) = night();
    assert_eq!(
        h.play_title("tt0063350", Some(&night[2]), None).await,
        [
            "resolved tt0063350 Night of the Living Dead",
            "searched 4",
            "trying 1 of 1 Night.of.the.Living.Dead.1968.1080p.WEB.x264",
            "check file_list",
            "check start",
            "check first_bytes",
            r#"skipped a3a3a3 {"reason":"no_data","waited_s":1,"text":"no data arrived in 1s"}"#,
            concat!(
                "failed no_source: this source of Night of the Living Dead (1968) does not play now ",
                r#"["a3a3a3 {\"reason\":\"no_data\",\"waited_s\":1,\"text\":\"no data arrived in 1s\"}"]"#
            ),
        ]
    );
    h.until("the download the trial made leaves the list", |jobs| jobs.is_empty()).await;
    assert!(
        h.search.forgotten().contains(&ReleaseId::Torrent(night[2].info_hash.id())),
        "the failed source's live count is dropped"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_title_play_reads_the_torrent_file_the_engine_kept_from_an_earlier_fetch() {
    let film = torrent(0xb1, "night_of_the_living_dead", &[("night_of_the_living_dead.mp4", 700 * MIB)]);
    let url = "https://archive.org/download/night_of_the_living_dead/night_of_the_living_dead_archive.torrent";
    let release = Release { magnet: None, torrent_url: Some(url.into()), ..listed(&film, "archive.org", None) };
    let torrents = BTreeMap::from([(url.to_string(), film.bytes())]);
    let script = vec![fake::Source::answers("archive.org", 0)];
    let h = Harness::with_search(fake::Search::scripted(vec![release], script, torrents));
    h.swarm.publish(film.clone());
    h.swarm.set_rate(GIB);
    let played = "playing tt0063350 b1b1b1 file 0 at null".to_string();
    assert_eq!(h.play_title("tt0063350", None, None).await.last(), Some(&played));
    h.changes(Request::Remove { refs: vec![prefix(&film)], delete: false }).await.unwrap();
    h.until("the download leaves the list", |jobs| jobs.is_empty()).await;
    assert_eq!(h.play_title("tt0063350", None, None).await.last(), Some(&played));
    assert_eq!(h.search.fetched(), [url], "the second play reads the .torrent file the first one fetched");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_locator_resolved_in_the_burst_is_not_fetched_again_by_its_trial() {
    let film = torrent(0xc1, "Night.of.the.Living.Dead.1968.720p.BluRay.x264", &[("Night.1968.720p.mp4", 2 * GIB)]);
    let url = "https://index.example/night.torrent";
    let by_link = Release {
        id: ReleaseId::Locator(LocatorId::from_bytes([0xc2; 20])),
        magnet: None,
        torrent_url: Some(url.into()),
        ..listed(&film, "knaben", Some(40))
    };
    let search = fake::Search::scripted(
        vec![by_link],
        vec![fake::Source::answers("knaben", 0)],
        BTreeMap::from([(url.to_string(), film.bytes())]),
    );
    search.resolve_locators();
    let h = Harness::with_search(search);
    h.swarm.publish(film.clone());
    h.swarm.set_rate(GIB);

    let steps = h.play_title("tt0063350", None, None).await;

    assert!(steps.last().is_some_and(|step| step.starts_with("playing tt0063350 c1c1c1")), "{steps:?}");
    assert_eq!(h.search.fetched(), [url], "the burst resolution and the trial share one fetch");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_resolved_locator_for_the_stalled_torrent_is_not_retried() {
    let stalled = torrent(0xd1, "Night.of.the.Living.Dead.1968.1080p.WEB.x264", &[("Night.1968.1080p.mp4", 3 * GIB)]);
    let other = torrent(0xd2, "night_of_the_living_dead", &[("night_of_the_living_dead.mp4", 700 * MIB)]);
    let url = "https://index.example/night.torrent";
    let by_link = Release {
        id: ReleaseId::Locator(LocatorId::from_bytes([0xd3; 20])),
        magnet: None,
        torrent_url: Some(url.into()),
        ..listed(&stalled, "knaben", Some(40))
    };
    let catalog = vec![listed(&stalled, "knaben", Some(60)), by_link, listed(&other, "archive.org", None)];
    let script = vec![fake::Source::answers("knaben", 0), fake::Source::answers("archive.org", 0)];
    let search = fake::Search::scripted(catalog, script, BTreeMap::from([(url.to_string(), stalled.bytes())]));
    search.resolve_locators();
    let h = Harness::with_search(search);
    h.swarm.publish(stalled.clone());
    h.swarm.publish(other.clone());
    h.swarm.set_rate(100 * MIB);
    h.play_for(&stalled, &[0], Some("tt0063350")).await.unwrap();
    h.played(&stalled).await;

    let steps = h.play_title("tt0063350", None, Some(stalled.info_hash.id())).await;

    assert!(steps.iter().all(|step| !step.contains("skipped")), "the stalled locator is never tried: {steps:?}");
    assert!(steps.last().is_some_and(|step| step.starts_with("playing tt0063350 d2d2d2")), "{steps:?}");
    assert_eq!(h.search.fetched(), [url]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_held_pack_warms_the_next_episode_with_prefetch_off_and_plays_it_without_searching() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    const E01_SIZE: u64 = 128 * MIB;
    const E02_SIZE: u64 = 24 * MIB;
    let pack = torrent(
        0xb1,
        "Harbor.Lights.S01.1080p.WEB.x264",
        &[("Harbor.Lights.S01E01.1080p.WEB.x264.mp4", E01_SIZE), ("Harbor.Lights.S01E02.1080p.WEB.x264.mp4", E02_SIZE)],
    );
    let catalog = vec![listed(&pack, "knaben", Some(40))];
    let h = Harness::with_search(fake::Search::scripted(
        catalog,
        vec![fake::Source::answers("knaben", 0)],
        BTreeMap::new(),
    ));
    h.swarm.publish(pack.clone());
    h.swarm.set_rate(100 * GIB);
    assert_eq!(
        h.play_title("tt9999901:1:1", None, None).await,
        [
            "resolved tt9999901:1:1 Harbor Lights",
            "searched 1",
            "trying 1 of 1 Harbor.Lights.S01.1080p.WEB.x264",
            "check file_list",
            "check start",
            "check first_bytes",
            "playing tt9999901:1:1 b1b1b1 file 0 at null",
        ]
    );
    h.until("the first episode is done", |jobs| jobs.len() == 1 && jobs[0].status.name() == "done").await;

    // Keep the first episode streaming while the pack warms the next file.
    let folder = h.play_folder(&pack);
    let e01 = folder.join("Harbor.Lights.S01.1080p.WEB.x264/Harbor.Lights.S01E01.1080p.WEB.x264.mp4");
    std::fs::create_dir_all(e01.parent().unwrap()).unwrap();
    std::fs::File::create(&e01).unwrap().set_len(E01_SIZE).unwrap();
    let id = pack.info_hash.id();
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", h.running.ctx.http_port)).await.unwrap();
    let request = format!(
        "GET /{}/0/e01.mp4 HTTP/1.1\r\nHost: 127.0.0.1\r\n{}\r\nRange: bytes=0-\r\n\r\n",
        id.to_hex(),
        super::cookie()
    );
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut byte).await.unwrap();
        head.push(byte[0]);
    }
    assert!(String::from_utf8_lossy(&head).starts_with("HTTP/1.1 206"), "{}", String::from_utf8_lossy(&head));

    // Below 90% the held pack warms nothing.
    let watch = |position: f64| json!({ "video": "tt9999901:1:1", "position": position, "duration": 2640.0 });
    assert_eq!(post(&h, "/api/watched", watch(2370.0)).await.0, 200);
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert!(h.swarm.wanted(id).iter().all(|(file, ..)| *file == 0), "nothing of the next episode came early");
    assert_eq!(h.search.searches(), 1);

    let freeze = freeze_next(h.swarm.clone(), h.running.ctx.clone(), id, E01_SIZE + E02_SIZE);
    assert_eq!(post(&h, "/api/watched", watch(2380.0)).await.0, 200);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    let next = loop {
        let (_, saved) = post(&h, "/api/watched", watch(2600.0)).await;
        let next = saved["next"].clone();
        if next["state"] == json!("ready") {
            break next;
        }
        assert!(std::time::Instant::now() < deadline, "the next episode never got ready: {next}");
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    };
    assert_eq!(json!([next["video"], next["state"]]), json!(["tt9999901:1:2", "ready"]));
    freeze.await.unwrap();

    let wanted = h.swarm.wanted(id);
    let tail = crate::playback::media::RUNTIME_BYTES.min(E02_SIZE);
    let head_n = super::super::titles::prefetch::head_bytes(E02_SIZE, Some(44));
    assert!(wanted.contains(&(1, 0, head_n)), "the next file's start was not requested: {wanted:?}");
    assert!(wanted.contains(&(1, E02_SIZE - tail, tail)), "the next file's end was not requested: {wanted:?}");
    assert_eq!(h.search.searches(), 1, "warming a held pack never searches");
    assert!(h.outside.segments.asked().is_empty(), "warming a held pack asks for no segments");
    assert_eq!(h.states().await, ["downloading"], "the next file keeps fetching while the first is streamed");

    drop(stream);
    h.until("the warmed pack pauses once the first episode's stream closes", |jobs| {
        jobs.len() == 1 && jobs[0].status.name() == "paused"
    })
    .await;
    let (_, saved) = post(&h, "/api/watched", watch(2600.0)).await;
    assert_eq!(saved["next"]["state"], json!("ready"), "Up next still shows the warmed episode");
    assert_eq!(
        h.play_title("tt9999901:1:2", None, None).await,
        [
            "resolved tt9999901:1:2 Harbor Lights",
            "trying 1 of 1 Harbor.Lights.S01.1080p.WEB.x264",
            "check file_list",
            "check start",
            "check first_bytes",
            "playing tt9999901:1:2 b1b1b1 file 1 at null",
        ]
    );
    assert_eq!(h.search.searches(), 1, "the next episode played from the pack without a search");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_source_that_sends_data_gets_longer_for_its_first_piece() {
    let film = torrent(0xc6, "Night.of.the.Living.Dead.1968.1080p.WEB.x264", &[("Night.1968.1080p.mp4", GIB)]);
    let timing = Timing { file_list: TIMING.budget, first_bytes: Duration::from_secs(2), ..TIMING };
    let search = fake::Search::scripted(
        vec![listed(&film, "knaben", Some(40))],
        vec![fake::Source::answers("knaben", 0)],
        BTreeMap::new(),
    );
    let h = Harness::with_outside(search, Outside { timing, ..Outside::default() });
    h.swarm.publish(film.clone());
    // A piece is 1 MiB, so the first takes 2.4 of the 3 seconds a source that sends data gets.
    h.swarm.set_rate(MIB * 5 / 12);
    assert_eq!(h.play_title("tt0063350", None, None).await.last().unwrap(), "playing tt0063350 c6c6c6 file 0 at null");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pack_played_again_still_leads_for_the_next_episode() {
    let pack = |n: u8, group: &str| {
        let name = format!("Harbor.Lights.S01.1080p.WEB.x264-{group}");
        let file = |e: u32| format!("Harbor.Lights.S01E0{e}.1080p.WEB.x264-{group}.mp4");
        torrent(n, &name, &[(&file(1), 128 * MIB), (&file(2), 128 * MIB)])
    };
    let (first, second) = (pack(0xb3, "ONE"), pack(0xb4, "TWO"));
    let catalog = vec![listed(&first, "knaben", Some(40)), listed(&second, "knaben", Some(30))];
    let h = Harness::with_outside(
        fake::Search::scripted(catalog, vec![fake::Source::answers("knaben", 0)], BTreeMap::new()),
        Outside { timing: PATIENT, ..Outside::default() },
    );
    h.swarm.publish(first.clone());
    h.swarm.publish(second.clone());
    h.swarm.set_rate(100 * GIB);
    for (pin, id) in [(&first, "b3b3b3"), (&second, "b4b4b4"), (&first, "b3b3b3")] {
        let steps = h.play_title("tt9999901:1:1", Some(pin), None).await;
        assert_eq!(steps.last().unwrap(), &format!("playing tt9999901:1:1 {id} file 0 at null"));
        h.watch("tt9999901:1:1", pin).await;
    }
    let steps = h.play_title("tt9999901:1:2", None, None).await;
    assert_eq!(steps.last().unwrap(), "playing tt9999901:1:2 b3b3b3 file 1 at null");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_source_picked_for_one_episode_plays_the_next_ones() {
    let pack = |n: u8, group: &str| {
        let name = format!("Harbor.Lights.S01.1080p.WEB.x264-{group}");
        let file = |e: u32| format!("Harbor.Lights.S01E0{e}.1080p.WEB.x264-{group}.mp4");
        torrent(n, &name, &[(&file(1), 128 * MIB), (&file(2), 128 * MIB)])
    };
    let (first, second) = (pack(0xb5, "ONE"), pack(0xb6, "TWO"));
    let catalog = vec![listed(&first, "knaben", Some(40)), listed(&second, "knaben", Some(30))];
    let h = Harness::with_outside(
        fake::Search::scripted(catalog, vec![fake::Source::answers("knaben", 0)], BTreeMap::new()),
        Outside { timing: PATIENT, ..Outside::default() },
    );
    h.swarm.publish(first.clone());
    h.swarm.publish(second.clone());
    h.swarm.set_rate(100 * GIB);
    for (pin, id) in [(&first, "b5b5b5"), (&second, "b6b6b6")] {
        let steps = h.play_title("tt9999901:1:1", Some(pin), None).await;
        assert_eq!(steps.last().unwrap(), &format!("playing tt9999901:1:1 {id} file 0 at null"));
        h.watch("tt9999901:1:1", pin).await;
    }
    let steps = h.play_title("tt9999901:1:2", None, None).await;
    assert_eq!(steps.last().unwrap(), "playing tt9999901:1:2 b6b6b6 file 1 at null", "both packs are here");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_episode_that_did_not_play_leaves_the_download_it_was_added_to() {
    let h = Harness::new();
    let pack = pack();
    h.get(h.torrent_file(&pack), &["*E01*"]).await.unwrap();
    let (_, hold) = h.play_for(&pack, &[1], Some("tt9999901")).await.unwrap();
    h.until("both are selected", |jobs| jobs[0].progress.size == Some(2 * GIB)).await;
    h.give_up(hold).await;
    h.until("only the first is", |jobs| jobs[0].progress.size == Some(GIB) && jobs[0].status.name() == "downloading")
        .await;
    assert_eq!(h.states().await, ["downloading"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_next_episode_does_not_wait_on_the_pack_that_stalled() {
    let pack = |n: u8, group: &str| {
        let name = format!("Harbor.Lights.S01.1080p.WEB.x264-{group}");
        let file = |e: u32| format!("Harbor.Lights.S01E0{e}.1080p.WEB.x264-{group}.mp4");
        torrent(n, &name, &[(&file(1), 128 * MIB), (&file(2), 128 * MIB)])
    };
    let (stalled, other) = (pack(0xb9, "ONE"), pack(0xba, "TWO"));
    let catalog = vec![listed(&stalled, "knaben", Some(40)), listed(&other, "knaben", Some(30))];
    let h = Harness::with_outside(
        fake::Search::scripted(catalog, vec![fake::Source::answers("knaben", 0)], BTreeMap::new()),
        Outside { timing: PATIENT, ..Outside::default() },
    );
    h.swarm.publish(stalled.clone());
    h.swarm.publish(other.clone());
    h.swarm.withhold(stalled.info_hash.id(), 2);
    h.swarm.set_rate(100 * GIB);
    let steps = h.play_title("tt9999901:1:1", Some(&stalled), None).await;
    assert_eq!(steps.last().unwrap(), "playing tt9999901:1:1 b9b9b9 file 0 at null");
    h.until("no one has the rest of it", |jobs| jobs[0].status.name() == "error").await;
    let steps = h.play_title("tt9999901:1:1", None, Some(stalled.info_hash.id())).await;
    assert_eq!(steps.last().unwrap(), "playing tt9999901:1:1 bababa file 0 at null");
    let steps = h.play_title("tt9999901:1:2", None, None).await;
    let trying: Vec<&String> = steps.iter().filter(|step| step.starts_with("trying")).collect();
    assert_eq!(trying, [&format!("trying 1 of 1 {}", other.name)]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_source_starts_beside_a_slow_one_and_the_first_to_start_plays() {
    let slow = torrent(0xbc, "Night.of.the.Living.Dead.1968.1080p.WEB.x264-ONE", &[("Night.1968.mp4", GIB)]);
    let other = torrent(0xbd, "Night.of.the.Living.Dead.1968.1080p.WEB.x264-TWO", &[("Night.1968.mp4", GIB)]);
    let catalog = vec![listed(&slow, "knaben", Some(40)), listed(&other, "knaben", Some(30))];
    let timing = Timing { second: Duration::from_secs(1), ..PATIENT };
    let h = Harness::with_outside(
        fake::Search::scripted(catalog, vec![fake::Source::answers("knaben", 0)], BTreeMap::new()),
        Outside { timing, ..Outside::default() },
    );
    h.swarm.publish(slow.clone());
    h.swarm.publish(other.clone());
    h.swarm.withhold(slow.info_hash.id(), u32::MAX);
    h.swarm.set_rate(GIB);
    let steps = h.play_title("tt0063350", None, None).await;
    let short: Vec<&str> = steps[2..].iter().map(|step| step.split(' ').next().unwrap()).collect();
    assert_eq!(
        short,
        ["trying", "check", "check", "check", "skipped", "trying", "check", "playing"],
        "the second is on the screen once it takes over: {steps:?}"
    );
    assert_eq!(steps.last().unwrap(), "playing tt0063350 bdbdbd file 0 at null");
    h.until("the slow one stops", |jobs| jobs.iter().filter(|job| job.status.name() == "downloading").count() <= 1)
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn sources_that_send_all_but_the_start_lose_to_one_that_has_it() {
    let sources = [(0xbe, "ONE"), (0xc1, "TWO"), (0xbf, "SIX")].map(|(n, group)| {
        torrent(n, &format!("Night.of.the.Living.Dead.1968.1080p.WEB.x264-{group}"), &[("Night.1968.mp4", GIB)])
    });
    let catalog = [40, 35, 30].iter().zip(&sources).map(|(n, t)| listed(t, "knaben", Some(*n))).collect();
    let timing = Timing { second: Duration::from_millis(500), ..PATIENT };
    let h = Harness::with_outside(
        fake::Search::scripted(catalog, vec![fake::Source::answers("knaben", 0)], BTreeMap::new()),
        Outside { timing, ..Outside::default() },
    );
    for source in &sources {
        h.swarm.publish(source.clone());
    }
    for stuck in &sources[..2] {
        h.swarm.ends_last(stuck.info_hash.id());
    }
    h.swarm.set_rate(50 * MIB);
    let steps = h.play_title("tt0063350", None, None).await;
    assert_eq!(steps.last().unwrap(), "playing tt0063350 bfbfbf file 0 at null", "{steps:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_source_that_stops_before_its_start_came_plays_in_the_end_when_no_other_does() {
    let film = torrent(0xc0, "Night.of.the.Living.Dead.1968.1080p.WEB.x264-ONE", &[("Night.1968.mp4", GIB)]);
    let dead = torrent(0xc2, "Night.of.the.Living.Dead.1968.1080p.WEB.x264-TWO", &[("Night.1968.mp4", GIB)]);
    let search = fake::Search::scripted(
        vec![listed(&film, "knaben", Some(40)), listed(&dead, "knaben", Some(30))],
        vec![fake::Source::answers("knaben", 0)],
        BTreeMap::new(),
    );
    let timing = Timing { budget: Duration::from_millis(1500), silent: Duration::from_millis(300), ..PATIENT };
    let h = Harness::with_outside(search, Outside { timing, ..Outside::default() });
    h.swarm.publish(film.clone());
    h.swarm.ends_last(film.info_hash.id());
    h.swarm.set_rate(100 * MIB);
    let stops = async {
        h.until("some of it comes", |jobs| jobs.iter().any(|job| job.progress.verified > 0)).await;
        h.swarm.set_rate(0);
    };
    let (steps, ()) = tokio::join!(h.play_title("tt0063350", None, None), stops);
    assert_eq!(steps.last().unwrap(), "playing tt0063350 c0c0c0 file 0 at null", "{steps:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_source_takes_no_play_out_of_a_full_plays_folder() {
    let slow = torrent(0xc8, "Night.of.the.Living.Dead.1968.1080p.WEB.x264-ONE", &[("Night.1968.mp4", GIB / 2)]);
    let other = torrent(0xc9, "Night.of.the.Living.Dead.1968.1080p.WEB.x264-TWO", &[("Night.1968.mp4", GIB)]);
    let older = torrent(0xca, "older", &[("older.mp4", GIB)]);
    let catalog = vec![listed(&slow, "knaben", Some(40)), listed(&other, "knaben", Some(30))];
    let timing = Timing { second: Duration::from_millis(500), ..PATIENT };
    let h = Harness::with_outside(
        fake::Search::scripted(catalog, vec![fake::Source::answers("knaben", 0)], BTreeMap::new()),
        Outside { timing, plays_max: GIB * 7 / 4, ..Outside::default() },
    );
    for t in [&slow, &other, &older] {
        h.swarm.publish(t.clone());
    }
    h.swarm.set_rate(100 * GIB);
    assert_eq!(post(&h, "/api/play", json!({ "ref": magnet_link(&older) })).await.0, 200);
    h.until("the older play is here", |jobs| jobs.len() == 1 && jobs[0].status.name() == "done").await;
    h.swarm.set_rate(0);
    let late = async {
        tokio::time::sleep(Duration::from_secs(3)).await;
        h.swarm.set_rate(GIB);
    };
    let (steps, ()) = tokio::join!(h.play_title("tt0063350", None, None), late);
    assert_eq!(steps.last().unwrap(), "playing tt0063350 c8c8c8 file 0 at null", "{steps:?}");
    assert_eq!(h.job(&older).await.unwrap().status.name(), "done");
    assert!(h.job(&other).await.is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_full_disk_is_not_held_against_a_source() {
    let film = torrent(0xcb, "Night.of.the.Living.Dead.1968.1080p.WEB.x264", &[("Night.1968.mp4", 2 * GIB)]);
    let search = fake::Search::scripted(
        vec![listed(&film, "knaben", Some(40))],
        vec![fake::Source::answers("knaben", 0)],
        BTreeMap::new(),
    );
    let h = Harness::with_outside(search, Outside { timing: PATIENT, ..Outside::default() });
    h.swarm.publish(film.clone());
    h.disk.set_free(crate::disk::reserve(ROOMY.total) + GIB);
    let steps = h.play_title("tt0063350", None, None).await;
    assert!(steps.last().unwrap().starts_with("failed disk_full"), "{steps:?}");
    let (video, now) = ("tt0063350".parse().unwrap(), torrential_core::time::now());
    assert_eq!(h.running.ctx.titles.health.why(ReleaseId::Torrent(film.info_hash.id()), &video, now), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn after_a_pick_in_1080p_the_next_episode_leaves_the_720p_pack_here() {
    let file = |e: u32, quality: &str| format!("Harbor.Lights.S01E0{e}.{quality}.WEB.x264-ONE.mp4");
    let files = [(file(1, "720p"), 128 * MIB), (file(2, "720p"), 128 * MIB)];
    let files: Vec<(&str, u64)> = files.iter().map(|(name, size)| (name.as_str(), *size)).collect();
    let pack = torrent(0xd5, "Harbor.Lights.S01.720p.WEB.x264-ONE", &files);
    let single = |n: u8, e: u32| {
        let name = file(e, "1080p");
        torrent(n, name.trim_end_matches(".mp4"), &[(&name, 128 * MIB)])
    };
    let (first, second) = (single(0xd6, 1), single(0xd7, 2));
    let found = |t: &fake::TorrentFile| Release {
        swarm: Some(torrential_core::Swarm::Strong),
        ..listed(t, "knaben", Some(40))
    };
    let h = Harness::with_outside(
        fake::Search::scripted(
            vec![found(&pack), found(&first), found(&second)],
            vec![fake::Source::answers("knaben", 0)],
            BTreeMap::new(),
        ),
        Outside { timing: PATIENT, ..Outside::default() },
    );
    for t in [&pack, &first, &second] {
        h.swarm.publish(t.clone());
    }
    h.swarm.set_rate(100 * GIB);
    for (pin, id) in [(&pack, "d5d5d5"), (&first, "d6d6d6")] {
        let steps = h.play_title("tt9999901:1:1", Some(pin), None).await;
        assert_eq!(steps.last().unwrap(), &format!("playing tt9999901:1:1 {id} file 0 at null"));
        h.watch("tt9999901:1:1", pin).await;
    }
    let steps = h.play_title("tt9999901:1:2", None, None).await;
    assert_eq!(steps.last().unwrap(), "playing tt9999901:1:2 d7d7d7 file 0 at null", "{steps:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn another_source_is_found_while_the_pack_here_is_slow() {
    let pack = |n: u8, group: &str| {
        let name = format!("Harbor.Lights.S01.1080p.WEB.x264-{group}");
        let file = |e: u32| format!("Harbor.Lights.S01E0{e}.1080p.WEB.x264-{group}.mp4");
        torrent(n, &name, &[(&file(1), 128 * MIB), (&file(2), 128 * MIB)])
    };
    let (slow, other) = (pack(0xbe, "ONE"), pack(0xbf, "TWO"));
    let catalog = vec![listed(&slow, "knaben", Some(40)), listed(&other, "knaben", Some(30))];
    let (second, search_beside) = (Duration::from_millis(600), Duration::from_millis(300));
    let h = Harness::with_outside(
        fake::Search::scripted(catalog, vec![fake::Source::answers("knaben", 0)], BTreeMap::new()),
        Outside { timing: Timing { second, search_beside, ..PATIENT }, ..Outside::default() },
    );
    h.swarm.publish(slow.clone());
    h.swarm.publish(other.clone());
    h.swarm.set_rate(100 * GIB);
    let steps = h.play_title("tt9999901:1:1", Some(&slow), None).await;
    assert_eq!(steps.last().unwrap(), "playing tt9999901:1:1 bebebe file 0 at null");
    h.until("the first episode is here", |jobs| jobs.len() == 1 && jobs[0].status.name() == "done").await;
    h.swarm.withhold(slow.info_hash.id(), u32::MAX);
    let steps = h.play_title("tt9999901:1:2", None, None).await;
    assert_eq!(steps.last().unwrap(), "playing tt9999901:1:2 bfbfbf file 1 at null", "{steps:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dead_pack_does_not_play_an_episode_for_the_pieces_it_had_of_it() {
    let files = [("Harbor.Lights.S01E01.mp4", 100 * MIB + 1000), ("Harbor.Lights.S01E02.mp4", 100 * MIB)];
    let pack = torrent(0xbb, "Harbor.Lights.S01.1080p.WEB.x264", &files);
    let search = fake::Search::scripted(
        vec![listed(&pack, "knaben", Some(40))],
        vec![fake::Source::answers("knaben", 0)],
        BTreeMap::new(),
    );
    let h = Harness::with_search(search);
    h.swarm.publish(pack.clone());
    h.swarm.set_rate(100 * GIB);
    h.play_title("tt9999901:1:1", Some(&pack), None).await;
    h.until("the first episode is here", |jobs| jobs.len() == 1 && jobs[0].status.name() == "done").await;
    h.swarm.set_rate(0);
    let steps = h.play_title("tt9999901:1:2", Some(&pack), None).await;
    assert!(steps.last().unwrap().starts_with("failed"), "{steps:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pack_too_slow_for_three_episodes_is_tried_only_when_there_is_no_other() {
    let pack = |n: u8, group: &str| {
        let name = format!("Harbor.Lights.S01.1080p.WEB.x264-{group}");
        let file = |e: u32| format!("Harbor.Lights.S01E0{e}.1080p.WEB.x264-{group}.mp4");
        torrent(n, &name, &[(&file(1), 128 * MIB), (&file(2), 128 * MIB), (&file(3), 128 * MIB)])
    };
    let (slow, other) = (pack(0xb7, "ONE"), pack(0xb8, "TWO"));
    for (found, tried) in [(vec![&slow, &other], &other), (vec![&slow], &slow)] {
        let catalog = found.iter().map(|t| listed(t, "knaben", Some(40))).collect();
        let search = fake::Search::scripted(catalog, vec![fake::Source::answers("knaben", 0)], BTreeMap::new());
        let h = Harness::with_outside(search, Outside::default());
        for t in &found {
            h.swarm.publish((*t).clone());
            h.swarm.withhold(t.info_hash.id(), u32::MAX);
        }
        let (health, id) = (&h.running.ctx.titles.health, ReleaseId::Torrent(slow.info_hash.id()));
        for video in ["tt9999901:1:2", "tt9999901:1:3", "tt9999901:2:1"] {
            let (video, now) = (video.parse().unwrap(), torrential_core::time::now());
            health.failed(id, &video, torrential_core::Skip::Stalled, now);
            health.counts(id, &video, now);
        }
        let steps = h.play_title("tt9999901:1:1", None, None).await;
        let trying: Vec<&String> = steps.iter().filter(|step| step.starts_with("trying")).collect();
        assert_eq!(trying, [&format!("trying 1 of 1 {}", tried.name)]);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_list_asked_for_again_as_the_first_wait_ends_still_comes() {
    let h = Harness::new();
    let pack = pack();
    let ask = |within: Duration| {
        let target = MetaTarget::Magnet(magnet::from_hash(pack.info_hash));
        downloads::metadata(&h.running.ctx, target, std::time::Instant::now() + within)
    };
    assert_eq!(ask(Duration::from_millis(200)).await.unwrap_err().code, ErrorCode::MetadataTimeout);
    let late = async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        h.swarm.publish(pack.clone());
    };
    let (found, ()) = tokio::join!(ask(Duration::from_secs(10)), late);
    assert_eq!(found.unwrap().id, pack.info_hash.id());
}

/// Harbor Lights in 720p as a pack, and in 1080p as an episode at a time.
fn qualities() -> (Harness, fake::TorrentFile, [fake::TorrentFile; 3]) {
    qualities_with(Timing { second: Duration::from_secs(1), quality: Duration::from_secs(4), ..PATIENT })
}

fn qualities_with(timing: Timing) -> (Harness, fake::TorrentFile, [fake::TorrentFile; 3]) {
    let file = |e: u32, quality: &str| format!("Harbor.Lights.S01E0{e}.{quality}.WEB.x264-ONE.mp4");
    let files = [1, 2, 3].map(|e| (file(e, "720p"), 24 * MIB));
    let files: Vec<(&str, u64)> = files.iter().map(|(name, size)| (name.as_str(), *size)).collect();
    let pack = torrent(0xd0, "Harbor.Lights.S01.720p.WEB.x264-ONE", &files);
    let singles = [1u8, 2, 3].map(|e| {
        let name = file(e.into(), "1080p");
        torrent(0xd0 + e, name.trim_end_matches(".mp4"), &[(&name, 48 * MIB)])
    });
    let catalog = [&pack].into_iter().chain(&singles).map(|t| listed(t, "knaben", Some(40))).collect();
    let search = fake::Search::scripted(catalog, vec![fake::Source::answers("knaben", 0)], BTreeMap::new());
    let h = Harness::with_outside(search, Outside { timing, ..Outside::default() });
    for t in [&pack].into_iter().chain(&singles) {
        h.swarm.publish(t.clone());
    }
    h.swarm.set_rate(100 * GIB);
    (h, pack, singles)
}

/// Someone watches the first episode in 720p from the pack, then picks 1080p.
async fn picks_1080p(h: &Harness, pack: &fake::TorrentFile, first: &fake::TorrentFile) {
    for source in [pack, first] {
        h.play_title("tt9999901:1:1", Some(source), None).await;
        h.watch("tt9999901:1:1", source).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_limit_keeps_a_picked_4k_season_but_not_an_unpicked_one() {
    let uhd = torrent(
        0xe1,
        "Harbor.Lights.S01E02.2160p.WEB.x265-ONE",
        &[("Harbor.Lights.S01E02.2160p.WEB.x265-ONE.mp4", 2 * GIB)],
    );
    let hd = torrent(
        0xe2,
        "Harbor.Lights.S01E02.1080p.WEB.x264-ONE",
        &[("Harbor.Lights.S01E02.1080p.WEB.x264-ONE.mp4", GIB)],
    );
    let catalog = vec![listed(&hd, "knaben", Some(40)), listed(&uhd, "knaben", Some(40))];
    let job = TorrentId::from_bytes([0xe0; 20]);
    let source = super::super::titles::choice::Source {
        release: ReleaseId::Torrent(job),
        job,
        name: "Harbor.Lights.S01E01.2160p.WEB.x265-ONE".into(),
    };
    for picked in [false, true] {
        let search = fake::Search::scripted(catalog.clone(), vec![fake::Source::answers("knaben", 0)], BTreeMap::new());
        let preferences = Preferences { screen: Some(Screen::Laptop), ..Preferences::default() };
        let h = Harness::with_outside(search, Outside { preferences, ..Outside::default() });
        for t in [&uhd, &hd] {
            h.swarm.publish(t.clone());
        }
        h.swarm.set_rate(100 * GIB);
        h.running.ctx.titles.shelf.season_played(&"tt9999901".parse().unwrap(), 1, &source, picked, None, 1).unwrap();
        let steps = h.play_title("tt9999901:1:2", None, None).await;
        let first = steps.iter().find(|step| step.starts_with("trying 1 of ")).unwrap();
        let expected = if picked { uhd.name.as_str() } else { hd.name.as_str() };
        assert!(first.ends_with(expected), "picked {picked}: {steps:?}");
    }

    let pack = torrent(
        0xe3,
        "Harbor.Lights.S01.2160p.WEB.x265-ONE",
        &[
            ("Harbor.Lights.S01E01.2160p.WEB.x265-ONE.mp4", 128 * MIB),
            ("Harbor.Lights.S01E02.2160p.WEB.x265-ONE.mp4", 128 * MIB),
        ],
    );
    let search = fake::Search::scripted(
        vec![listed(&hd, "knaben", Some(40)), listed(&pack, "knaben", Some(40))],
        vec![fake::Source::answers("knaben", 0)],
        BTreeMap::new(),
    );
    let preferences = Preferences { screen: Some(Screen::Laptop), ..Preferences::default() };
    let h = Harness::with_outside(search, Outside { preferences, ..Outside::default() });
    for t in [&pack, &hd] {
        h.swarm.publish(t.clone());
    }
    h.swarm.set_rate(100 * GIB);
    assert_eq!(
        h.play_title("tt9999901:1:1", None, None).await.last().unwrap(),
        "playing tt9999901:1:1 e3e3e3 file 0 at null"
    );
    h.until("the first episode is here", |jobs| jobs.len() == 1 && jobs[0].status.name() == "done").await;
    h.watch("tt9999901:1:1", &pack).await;
    let searches = h.search.searches();
    let steps = h.play_title("tt9999901:1:2", None, None).await;
    assert_eq!(steps.last().unwrap(), "playing tt9999901:1:2 e2e2e2 file 0 at null", "{steps:?}");
    assert_eq!(h.search.searches(), searches + 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_season_looks_for_the_picked_quality_each_time_and_plays_the_pack_when_it_is_slow() {
    let (h, pack, [first, second, _]) = qualities();
    picks_1080p(&h, &pack, &first).await;

    h.swarm.withhold(second.info_hash.id(), u32::MAX);
    let steps = h.play_title("tt9999901:1:2", None, None).await;
    assert_eq!(steps.last().unwrap(), "playing tt9999901:1:2 d0d0d0 file 1 at null", "{steps:?}");
    assert!(steps.iter().any(|step| step.starts_with("trying 1 of") && step.ends_with(&second.name)), "{steps:?}");
    h.watch("tt9999901:1:2", &pack).await;
    h.until("the slow one stops", |jobs| {
        jobs.iter().any(|job| job.id == second.info_hash.id() && job.status.name() != "downloading")
            || !jobs.iter().any(|job| job.id == second.info_hash.id())
    })
    .await;

    let h = h.restart_after(|| ()).await;
    let steps = h.play_title("tt9999901:1:3", None, None).await;
    assert_eq!(steps.last().unwrap(), "playing tt9999901:1:3 d3d3d3 file 0 at null", "{steps:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_picked_quality_plays_when_it_starts_in_time_though_another_was_ready_first() {
    let (h, pack, [first, second, _]) =
        qualities_with(Timing { second: Duration::from_millis(500), quality: Duration::from_secs(15), ..PATIENT });
    picks_1080p(&h, &pack, &first).await;
    h.swarm.unpublish(second.info_hash.id());
    let late = async {
        tokio::time::sleep(Duration::from_secs(10)).await;
        h.swarm.publish(second.clone());
    };
    let (steps, ()) = tokio::join!(h.play_title("tt9999901:1:2", None, None), late);
    assert_eq!(steps.last().unwrap(), "playing tt9999901:1:2 d2d2d2 file 0 at null", "{steps:?}");
    assert!(!steps.iter().any(|step| step.starts_with("skipped")), "the pack was ready, not slow: {steps:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_switch_that_never_plays_changes_nothing_for_the_next_episode() {
    let (h, pack, [first, ..]) = qualities();
    h.play_title("tt9999901:1:1", Some(&pack), None).await;
    h.watch("tt9999901:1:1", &pack).await;
    h.play_title("tt9999901:1:1", Some(&first), None).await;
    h.watch("tt9999901:1:1", &pack).await;
    let steps = h.play_title("tt9999901:1:2", None, None).await;
    assert_eq!(steps.last().unwrap(), "playing tt9999901:1:2 d0d0d0 file 1 at null", "{steps:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_prefetch_fetches_the_picked_quality_and_not_the_pack_here() {
    let (h, pack, [first, second, _]) = qualities_with(Timing { prefetch_at: Some(85), ..PATIENT });
    picks_1080p(&h, &pack, &first).await;
    h.watch_at("tt9999901:1:1", &first, 2400.0).await;
    let id = second.info_hash.id();
    h.until("the next episode comes in 1080p", |jobs| jobs.iter().any(|job| job.id == id)).await;
    let steps = h.play_title("tt9999901:1:2", None, None).await;
    assert_eq!(steps.last().unwrap(), "playing tt9999901:1:2 d2d2d2 file 0 at null", "{steps:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_prefetch_whose_start_is_stuck_moves_to_another_source_which_then_plays() {
    let single = |n: u8, e: u32, group: &str| {
        let name = format!("Harbor.Lights.S01E0{e}.1080p.WEB.x264-{group}");
        torrent(n, &name, &[(&format!("{name}.mp4"), GIB)])
    };
    let (first, stuck, other) = (single(0xd8, 1, "ONE"), single(0xd9, 2, "ONE"), single(0xda, 2, "TWO"));
    let catalog = [(&first, 40), (&stuck, 40), (&other, 30)].map(|(t, seeders)| listed(t, "knaben", Some(seeders)));
    let timing = Timing { prefetch_at: Some(85), prefetch_stuck: Duration::from_millis(500), ..PATIENT };
    let h = Harness::with_outside(
        fake::Search::scripted(catalog.to_vec(), vec![fake::Source::answers("knaben", 0)], BTreeMap::new()),
        Outside { timing, ..Outside::default() },
    );
    for t in [&first, &stuck, &other] {
        h.swarm.publish(t.clone());
    }
    h.swarm.ends_last(stuck.info_hash.id());
    h.swarm.set_rate(100 * GIB);
    h.play_title("tt9999901:1:1", None, None).await;
    h.until("the first episode is here", |jobs| jobs.len() == 1 && jobs[0].status.name() == "done").await;
    h.swarm.set_rate(50 * MIB);
    h.watch_at("tt9999901:1:1", &first, 2400.0).await;
    let comes = |t: &fake::TorrentFile, jobs: &[Job]| {
        jobs.iter().any(|job| job.id == t.info_hash.id() && job.progress.verified > 20 * MIB)
    };
    h.until("the first choice comes", |jobs| comes(&stuck, jobs)).await;
    h.until("another one comes too", |jobs| comes(&other, jobs)).await;
    let steps = h.play_title("tt9999901:1:2", None, None).await;
    assert_eq!(steps.last().unwrap(), "playing tt9999901:1:2 dadada file 0 at null", "{steps:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_prefetch_that_found_no_other_source_still_plays_without_a_search() {
    let single = |n: u8, e: u32| {
        let name = format!("Harbor.Lights.S01E0{e}.1080p.WEB.x264-ONE");
        torrent(n, &name, &[(&format!("{name}.mp4"), GIB)])
    };
    let (first, stuck) = (single(0xdb, 1), single(0xdc, 2));
    let catalog = vec![listed(&first, "knaben", Some(40)), listed(&stuck, "knaben", Some(40))];
    let timing = Timing { prefetch_at: Some(85), prefetch_stuck: Duration::from_millis(300), ..PATIENT };
    let h = Harness::with_outside(
        fake::Search::scripted(catalog, vec![fake::Source::answers("knaben", 0)], BTreeMap::new()),
        Outside { timing, ..Outside::default() },
    );
    h.swarm.publish(first.clone());
    h.swarm.publish(stuck.clone());
    h.swarm.ends_last(stuck.info_hash.id());
    h.swarm.set_rate(100 * GIB);
    h.play_title("tt9999901:1:1", None, None).await;
    h.until("the first episode is here", |jobs| jobs.len() == 1 && jobs[0].status.name() == "done").await;
    h.swarm.set_rate(50 * MIB);
    h.watch_at("tt9999901:1:1", &first, 2400.0).await;
    let searched = h.search.searches();
    h.until("another source is looked for", |_| h.search.searches() >= searched + 2).await;
    h.swarm.ends_come(stuck.info_hash.id());
    let steps = h.play_title("tt9999901:1:2", None, None).await;
    assert_eq!(steps.last().unwrap(), "playing tt9999901:1:2 dcdcdc file 0 at null", "{steps:?}");
    assert!(!steps.iter().any(|step| step.starts_with("searched")), "it waited for a search: {steps:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pack_here_plays_when_the_search_for_the_picked_quality_cannot_start() {
    let h = Harness::with_titles(Arc::new(catalog_port::Fake::without_search()));
    let pack = pack();
    h.swarm.publish(pack.clone());
    h.swarm.set_rate(100 * GIB);
    let (mut play, _) = h.play_command(&pack, &[0], Some("tt9999901"));
    play.title.as_mut().unwrap().link.span = Span::Season(1);
    let owner = &h.running.ctx.owner;
    owner.ask(|reply| Command::Play { play: Box::new(play), reply }).await.unwrap();
    h.played(&pack).await;
    let job = TorrentId::from_bytes([9; 20]);
    let name = "Harbor.Lights.S01E01.1080p.WEB.x264".into();
    let source = super::super::titles::choice::Source { release: ReleaseId::Torrent(job), job, name };
    h.running.ctx.titles.shelf.season_played(&"tt9999901".parse().unwrap(), 1, &source, true, None, 1).unwrap();
    let steps = h.play_title("tt9999901:1:2", None, None).await;
    assert!(steps.last().unwrap().starts_with("playing tt9999901:1:2"), "{steps:?}");
}

/// Slows the fake swarm to a stop just after the next file's head and tail are here, so it does
/// not finish and leave the engine before the prefetch looks.
fn freeze_next(
    swarm: Swarm,
    ctx: Arc<super::super::ctx::Ctx>,
    id: TorrentId,
    total: u64,
) -> tokio::task::JoinHandle<()> {
    let e02 = 24 * MIB;
    let head = super::super::titles::prefetch::head_bytes(e02, Some(44));
    let tail = crate::playback::media::RUNTIME_BYTES.min(e02);
    tokio::spawn(async move {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        loop {
            let both = ctx
                .engine
                .ask(move |engine| {
                    let first = engine.written(id, 1, 0, head, 1)?;
                    let last = engine.written(id, 1, e02 - tail, tail, 1)?;
                    Ok(first.iter().all(|slice| slice.is_complete()) && last.iter().all(|slice| slice.is_complete()))
                })
                .await
                .unwrap_or(false);
            if both {
                swarm.set_rate(0);
                return;
            }
            let verified = ctx
                .owner
                .ask(|reply| Command::Status { refs: vec![id.to_hex()], reply })
                .await
                .ok()
                .and_then(|jobs| jobs.first().map(|job| job.progress.verified))
                .unwrap_or(0);
            let rate = if verified + 4 * MIB >= total { 2 * MIB } else { 30 * MIB };
            swarm.set_rate(rate);
            assert!(std::time::Instant::now() < deadline, "the next episode never got its start and end");
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn with_prefetch_next_set_a_search_still_runs_when_no_held_pack_covers_the_next_episode() {
    let e01 =
        torrent(0xc1, "Harbor.Lights.S01E01.1080p.WEB.x264", &[("Harbor.Lights.S01E01.1080p.WEB.x264.mp4", 24 * MIB)]);
    let e02 =
        torrent(0xc2, "Harbor.Lights.S01E02.1080p.WEB.x264", &[("Harbor.Lights.S01E02.1080p.WEB.x264.mp4", 24 * MIB)]);
    let catalog = vec![listed(&e01, "knaben", Some(40)), listed(&e02, "knaben", Some(40))];
    let outside = Outside { timing: Timing { prefetch_at: Some(85), ..TIMING }, ..Outside::default() };
    let h = Harness::with_outside(
        fake::Search::scripted(catalog, vec![fake::Source::answers("knaben", 0)], BTreeMap::new()),
        outside,
    );
    h.swarm.publish(e01.clone());
    h.swarm.publish(e02.clone());
    h.swarm.set_rate(100 * GIB);
    assert_eq!(
        h.play_title("tt9999901:1:1", None, None).await.last().unwrap(),
        "playing tt9999901:1:1 c1c1c1 file 0 at null"
    );
    h.swarm.set_rate(0);
    let watch = json!({ "video": "tt9999901:1:1", "position": 2280.0, "duration": 2640.0 });
    assert_eq!(post(&h, "/api/watched", watch).await.0, 200);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let warmed = h.outside.segments.asked().iter().any(|video| video.to_string() == "tt9999901:1:2");
        if h.search.searches() >= 2 && warmed {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the configured search prefetch did not start: searches {}, segments {:?}",
            h.search.searches(),
            h.outside.segments.asked()
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(h.search.searches(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_walk_waits_for_a_stale_strong_indexer_count_and_wakes_when_its_check_lands() {
    let film = torrent(0xb1, "Night.of.the.Living.Dead.1968.720p.BluRay.x264", &[("Night.1968.720p.mp4", 2 * GIB)]);
    let stale = listed(&film, "knaben", Some(40));
    let mut checked = stale.clone();
    checked.seeders = Some(40);
    checked.live = Some(Live::Dht { peers: 40 });
    checked.swarm = Some(torrential_core::Swarm::Strong);
    checked.span = Some(Span::Film);
    let search = fake::Search::scripted(vec![stale.clone()], vec![fake::Source::answers("knaben", 0)], BTreeMap::new());
    search.hold_check(&stale);
    search.script_check(Duration::from_millis(200), checked, CheckState::Positive);
    let h = Harness::with_outside(search, Outside { timing: PATIENT, ..Outside::default() });
    h.swarm.publish(film.clone());
    h.swarm.set_rate(GIB);
    let started = std::time::Instant::now();
    let steps = tokio::time::timeout(Duration::from_secs(10), h.play_title("tt0063350", None, None))
        .await
        .expect("the check update woke the walk after its final result");
    assert!(
        started.elapsed() >= Duration::from_millis(150),
        "the stale indexer Strong started before its check landed: {:?}",
        started.elapsed()
    );
    assert_eq!(
        steps.last().unwrap(),
        &format!("playing tt0063350 {} file 0 at null", &film.info_hash.id().to_hex()[..6])
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn first_listed_gives_rank_zero_its_deadline_before_a_torrent_release_wins() {
    let cold = torrent(0xc1, "Night.of.the.Living.Dead.1968.720p.BluRay.x264", &[("Night.1968.720p.mp4", 2 * GIB)]);
    let ready = torrent(0xc2, "Night.of.the.Living.Dead.1968.1080p.WEB.x264", &[("Night.1968.1080p.mp4", 3 * GIB)]);
    let url = "https://index.example/night.torrent";
    let by_torrent = Release { magnet: None, torrent_url: Some(url.into()), ..listed(&ready, "knaben", Some(40)) };
    let catalog = vec![listed(&cold, "knaben", Some(40)), by_torrent];
    let torrents = BTreeMap::from([(url.to_string(), ready.bytes())]);
    let script = vec![fake::Source::answers("knaben", 0)];
    let timing = Timing { file_list: Duration::from_millis(300), ..TIMING };
    let h = Harness::with_outside(
        fake::Search::scripted(catalog, script, torrents),
        Outside { timing, ..Outside::default() },
    );
    h.swarm.publish(ready.clone());
    h.swarm.set_rate(GIB);
    let started = std::time::Instant::now();
    let steps = tokio::time::timeout(Duration::from_secs(5), h.play_title("tt0063350", None, None))
        .await
        .expect("the rank 1 torrent release plays");
    assert!(
        started.elapsed() >= Duration::from_millis(200),
        "the lower-ranked torrent release won before rank 0's deadline: {:?}",
        started.elapsed()
    );
    assert_eq!(
        steps.last().unwrap(),
        &format!("playing tt0063350 {} file 0 at null", &ready.info_hash.id().to_hex()[..6])
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn first_listed_falls_back_to_rank_zero_when_every_source_fails() {
    let first = torrent(0xc3, "Night.of.the.Living.Dead.1968.720p.BluRay.x264", &[("Night.1968.720p.mp4", 2 * GIB)]);
    let second = torrent(0xc4, "Night.of.the.Living.Dead.1968.1080p.WEB.x264", &[("Night.1968.1080p.mp4", 3 * GIB)]);
    let catalog = vec![listed(&first, "knaben", Some(40)), listed(&second, "knaben", Some(40))];
    let script = vec![fake::Source::answers("knaben", 0)];
    let timing = Timing { file_list: Duration::from_millis(80), ..TIMING };
    let h = Harness::with_outside(
        fake::Search::scripted(catalog, script, BTreeMap::new()),
        Outside { timing, ..Outside::default() },
    );
    let steps = tokio::time::timeout(Duration::from_secs(5), h.play_title("tt0063350", None, None))
        .await
        .expect("a play whose sources never answer ends");
    assert_eq!(
        steps.iter().find(|step| step.starts_with("trying 1 of 2")).map(String::as_str),
        Some("trying 1 of 2 Night.of.the.Living.Dead.1968.720p.BluRay.x264")
    );
    assert!(steps.last().unwrap().starts_with("failed no_source"));
}

#[tokio::test(flavor = "multi_thread")]
async fn check_only_updates_are_not_recorded() {
    let final_torrent = torrent(0xb2, "night final", &[("night final.mp4", GIB)]);
    let checked_torrent = torrent(0xb3, "night checked", &[("night checked.mp4", GIB)]);
    let final_release = listed(&final_torrent, "fake", Some(10));
    let checked_release = listed(&checked_torrent, "fake", Some(10));
    let search =
        fake::Search::scripted(vec![final_release.clone()], vec![fake::Source::answers("fake", 0)], BTreeMap::new());
    search.script_check(Duration::ZERO, checked_release.clone(), CheckState::Positive);
    let h = Harness::with_search(search);
    let query = SearchQuery { sources: vec!["fake".into()], ..SearchQuery::new("night") };
    let mut searching = downloads::Searching::start(&h.running.ctx, query);
    let (mut saw_check, mut saw_done) = (false, false);
    while !(saw_check && saw_done) {
        match searching.next().await {
            Answer::SoFar(Progress { result, checks, check_only, .. }) => {
                if check_only {
                    saw_check = true;
                    assert!(result.releases.iter().any(|release| release.id == checked_release.id));
                    assert_eq!(checks.get(&checked_release.id).map(|info| info.state), Some(CheckState::Positive));
                }
            }
            Answer::Done(Ok(snapshot)) => {
                assert_eq!(snapshot.result.releases[0].id, final_release.id);
                saw_done = true;
            }
            Answer::Done(Err(error)) => panic!("the search failed: {error:?}"),
        }
    }
    let _ = h.status().await;
    let conn = rusqlite::Connection::open(h.dir.path().join("state.db")).unwrap();
    let mut stmt = conn.prepare("SELECT id FROM results").unwrap();
    let ids: Vec<String> = stmt.query_map([], |row| row.get(0)).unwrap().map(Result::unwrap).collect();
    assert!(ids.contains(&final_release.id.to_ref()));
    assert!(!ids.contains(&checked_release.id.to_ref()), "a check-only update writes no result");
}
