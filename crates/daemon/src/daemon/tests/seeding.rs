use std::num::NonZeroU32;
use std::time::{Duration, Instant};

use torrential_core::protocol::{GetOutcome, GetRequest, Request};
use torrential_core::{Error, ErrorCode, JobStatus, Target, TorrentId};

use super::super::admission::GIB;
use super::super::engine_port::EngineEvent;
use super::super::fake;
use super::super::files;
use super::super::owner::Command;
use super::{Gate, Harness, MIB, Outside, Player, prefix, torrent};
use crate::config::Seeding;
use crate::daemon::metrics as engine_metrics;

static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn serial() -> tokio::sync::MutexGuard<'static, ()> {
    SERIAL.lock().await
}

const FAST: u64 = 100 * GIB;

fn limits(ratio: Option<f64>, time: Option<Duration>) -> Seeding {
    Seeding { ratio, time, upload_limit: NonZeroU32::new(500_000) }
}

fn with_seeding(seeding: Seeding) -> Harness {
    Harness::with_outside(
        fake::Search::new(vec![]),
        Outside {
            seeding: Some(seeding),
            seed_retry: Duration::from_millis(25),
            stream_idle: Duration::from_millis(120),
            ..Outside::default()
        },
    )
}

fn outside(seeding: Option<Seeding>) -> Outside {
    Outside {
        seeding,
        seed_retry: Duration::from_millis(25),
        stream_idle: Duration::from_millis(120),
        ..Outside::default()
    }
}

fn place(h: &Harness, t: &fake::TorrentFile) {
    let metainfo = t.metainfo().unwrap();
    let dir = h.downloads();
    h.disk.directory(&dir);
    for file in &metainfo.files {
        h.disk.file(files::path(&metainfo, file, &dir), file.size);
    }
}

fn db_row(h: &Harness, id: TorrentId) -> (String, Option<String>) {
    let conn = rusqlite::Connection::open(h.dir.path().join("state.db")).unwrap();
    conn.query_row("SELECT intent, seeding FROM jobs WHERE id = ?1", [id.to_hex()], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
}

fn mark(h: &Harness, id: TorrentId) -> Option<String> {
    db_row(h, id).1
}

async fn eventually(what: &str, mut ok: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if ok() {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting until {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn seeded_job(h: &Harness, t: &fake::TorrentFile) -> TorrentId {
    h.swarm.set_rate(FAST);
    let id = h.get(h.torrent_file(t), &[]).await.unwrap().job.id;
    h.until("done", |jobs| jobs.iter().any(|j| j.id == id && matches!(j.status, JobStatus::Done { .. }))).await;
    eventually("seeded", || h.swarm.is_seed(id)).await;
    id
}

async fn wait_gone_from_engine(h: &Harness, id: TorrentId) {
    eventually("left the engine", || !h.swarm.is_seed(id)).await;
}

fn metric_value(text: &str, key: &str) -> f64 {
    let prefix = format!("{key} ");
    text.lines()
        .find_map(|line| line.strip_prefix(&prefix).and_then(|rest| rest.split_whitespace().next()))
        .and_then(|value| value.parse().ok())
        .unwrap_or(0.0)
}

fn ended(reason: &str) -> f64 {
    let handle = (*engine_metrics::handle().expect("a metrics recorder")).clone();
    let key = format!("torrential_seeding_ended_total{{reason=\"{reason}\"}}");
    metric_value(&handle.render(), &key)
}

fn seconds_count() -> f64 {
    let handle = (*engine_metrics::handle().expect("a metrics recorder")).clone();
    metric_value(&handle.render(), "torrential_seeding_seconds_count")
}

fn seconds_sum() -> f64 {
    let handle = (*engine_metrics::handle().expect("a metrics recorder")).clone();
    metric_value(&handle.render(), "torrential_seeding_seconds_sum")
}

#[tokio::test(flavor = "multi_thread")]
async fn seeding_off_leaves_engine_at_finish_without_mark() {
    let _guard = serial().await;
    let h = Harness::new();
    h.swarm.set_rate(FAST);
    let film = torrent(150, "film.mkv", &[("film.mkv", GIB)]);
    let id = h.get(h.torrent_file(&film), &[]).await.unwrap().job.id;
    h.until("done", |jobs| jobs[0].status.name() == "done").await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!h.swarm.is_seed(id));
    assert_eq!(mark(&h, id), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn seeding_stops_at_ratio_and_time_with_first_wins_and_no_seed_if_already_met() {
    let _guard = serial().await;
    let h = with_seeding(limits(Some(2.0), Some(Duration::from_secs(10))));
    let ratio = torrent(151, "ratio", &[("a.mkv", GIB)]);
    let id_ratio = seeded_job(&h, &ratio).await;
    let before_time = ended("time");
    let before_ratio = ended("ratio");
    h.swarm.set_counters(id_ratio, 2 * GIB, GIB, Duration::ZERO);
    eventually("ratio ended", || mark(&h, id_ratio).is_none() && !h.swarm.is_seed(id_ratio)).await;
    assert_eq!(ended("ratio") - before_ratio, 1.0);
    assert_eq!(ended("time") - before_time, 0.0);

    let timed = torrent(152, "timed", &[("b.mkv", GIB)]);
    let id_time = seeded_job(&h, &timed).await;
    let before_time = ended("time");
    h.swarm.set_counters(id_time, 0, GIB, Duration::from_secs(10));
    eventually("time ended", || mark(&h, id_time).is_none() && !h.swarm.is_seed(id_time)).await;
    assert_eq!(ended("time") - before_time, 1.0);

    let both = torrent(153, "both", &[("c.mkv", GIB)]);
    let id_both = seeded_job(&h, &both).await;
    let before_time = ended("time");
    let before_ratio = ended("ratio");
    h.swarm.set_counters(id_both, 2 * GIB, GIB, Duration::from_secs(10));
    eventually("both ended", || mark(&h, id_both).is_none() && !h.swarm.is_seed(id_both)).await;
    assert_eq!(ended("time") - before_time, 1.0, "time is checked first");
    assert_eq!(ended("ratio") - before_ratio, 0.0);

    let met = torrent(154, "met", &[("d.mkv", GIB)]);
    h.swarm.set_rate(0);
    let id_met = h.get(h.torrent_file(&met), &[]).await.unwrap().job.id;
    h.until("downloading", |jobs| jobs.iter().any(|j| j.id == id_met && j.status.name() == "downloading")).await;
    h.swarm.set_counters(id_met, 2 * GIB, 0, Duration::from_secs(10));
    h.swarm.set_rate(FAST);
    h.until("done", |jobs| jobs.iter().any(|j| j.id == id_met && j.status.name() == "done")).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(mark(&h, id_met), None);
    assert!(!h.swarm.is_seed(id_met));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_seed_takes_no_download_slot() {
    let _guard = serial().await;
    let h = with_seeding(limits(None, None));
    let seed = torrent(155, "seed", &[("s.mkv", GIB)]);
    let id_seed = seeded_job(&h, &seed).await;
    h.swarm.set_rate(0);
    let downloads: Vec<_> = (156..159).map(|n| torrent(n, &format!("d{n}"), &[("f.mkv", GIB)])).collect();
    for t in &downloads {
        h.get(h.torrent_file(t), &[]).await.unwrap();
    }
    h.until("all three downloading", |jobs| {
        downloads.iter().all(|t| jobs.iter().any(|j| j.id == t.info_hash.id() && j.status.name() == "downloading"))
    })
    .await;
    assert!(h.swarm.is_seed(id_seed));
    assert_eq!(mark(&h, id_seed).as_deref(), Some("on"));
}

#[tokio::test(flavor = "multi_thread")]
async fn pausing_a_seed_right_after_the_finish_keeps_its_counts_across_restart_and_resume() {
    let _guard = serial().await;
    let h = with_seeding(limits(Some(2.0), None));
    let film = torrent(160, "film", &[("film.mkv", GIB)]);
    let id = seeded_job(&h, &film).await;
    place(&h, &film);
    let saved_upload = GIB + 99 * GIB / 100;
    h.swarm.set_counters(id, saved_upload, GIB, Duration::ZERO);
    let paused = h.changes(Request::Pause { refs: vec![prefix(&film)] }).await.unwrap();
    assert_eq!(paused, [(prefix(&film), "paused".into())]);
    wait_gone_from_engine(&h, id).await;
    eventually("mark paused", || mark(&h, id).as_deref() == Some("paused")).await;

    let h = h.crash_and_restart().await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(h.states().await, ["done"]);
    assert_eq!(mark(&h, id).as_deref(), Some("paused"));
    assert!(!h.swarm.is_seed(id));

    let resumed = h.changes(Request::Resume { refs: vec![prefix(&film)], all: false }).await.unwrap();
    assert_eq!(resumed, [(prefix(&film), "resumed".into())]);
    eventually("seeded again", || h.swarm.is_seed(id)).await;
    assert_eq!(mark(&h, id).as_deref(), Some("on"));
    h.swarm.set_upload_rate(GIB / 10);
    eventually("old counts ended it", || mark(&h, id).is_none() && !h.swarm.is_seed(id)).await;
    assert_eq!(h.states().await, ["done"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restart_seeds_only_marked_jobs_and_none_with_seeding_off() {
    let _guard = serial().await;
    let h = with_seeding(limits(None, None));
    let a = torrent(161, "a", &[("a.mkv", GIB)]);
    let b = torrent(162, "b", &[("b.mkv", GIB)]);
    let id_a = seeded_job(&h, &a).await;
    place(&h, &a);

    let h = h.restart_with(outside(None)).await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(h.states().await, ["done"]);
    assert!(!h.swarm.is_seed(id_a));
    assert_eq!(mark(&h, id_a).as_deref(), Some("on"), "the database keeps the mark");

    h.swarm.set_rate(FAST);
    let id_b = h.get(h.torrent_file(&b), &[]).await.unwrap().job.id;
    h.until("b done", |jobs| jobs.iter().any(|j| j.id == id_b && j.status.name() == "done")).await;
    assert_eq!(mark(&h, id_b), None);
    assert!(!h.swarm.is_seed(id_b));
    place(&h, &b);

    let h = h.restart_with(outside(Some(limits(None, None)))).await;
    eventually("a seeds again", || h.swarm.is_seed(id_a)).await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert!(!h.swarm.is_seed(id_b), "an unmarked done job does not seed");
    assert_eq!(mark(&h, id_b), None);
    assert_eq!(h.states().await, ["done", "done"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_missing_file_ends_seeding_and_a_missing_folder_waits_then_seeds() {
    let _guard = serial().await;
    let h = with_seeding(limits(None, None));
    let gone = torrent(163, "gone", &[("gone.mkv", GIB)]);
    let id_gone = seeded_job(&h, &gone).await;
    assert_eq!(mark(&h, id_gone).as_deref(), Some("on"));
    h.disk.directory(h.downloads());
    let h = h.crash_and_restart().await;
    eventually("missing file ended seeding", || mark(&h, id_gone).is_none()).await;
    assert!(!h.swarm.is_seed(id_gone));
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(h.states().await, ["done"]);
    assert!(!h.swarm.is_seed(id_gone), "nothing was downloaded");

    let h = with_seeding(limits(None, None));
    let folder = torrent(164, "folder", &[("folder.mkv", GIB)]);
    let id_folder = seeded_job(&h, &folder).await;
    assert_eq!(mark(&h, id_folder).as_deref(), Some("on"));
    let h = h.crash_and_restart().await;
    tokio::time::sleep(Duration::from_millis(180)).await;
    assert_eq!(h.states().await, ["done"]);
    assert_eq!(mark(&h, id_folder).as_deref(), Some("on"));
    assert!(!h.swarm.is_seed(id_folder), "a missing folder keeps it waiting");
    place(&h, &folder);
    eventually("seed once the folder is back", || h.swarm.is_seed(id_folder)).await;
    assert_eq!(mark(&h, id_folder).as_deref(), Some("on"));
    assert_eq!(h.states().await, ["done"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_engine_error_or_failed_save_keeps_a_seed_done() {
    let _guard = serial().await;
    let mut h = with_seeding(limits(None, None));
    let t1 = torrent(165, "t1", &[("t1.mkv", GIB)]);
    let id1 = seeded_job(&h, &t1).await;
    h.swarm.refuse_saves(id1, Error::new(ErrorCode::StorageError, "could not save the resume data: disk full"));
    eventually("engine error ended seeding", || mark(&h, id1).is_none() && !h.swarm.is_seed(id1)).await;
    assert_eq!(h.states().await, ["done"]);

    let t2 = torrent(166, "t2", &[("t2.mkv", GIB)]);
    let id2 = seeded_job(&h, &t2).await;
    h.swarm.refuse_saves(id2, Error::new(ErrorCode::StorageError, "could not save the resume data: disk full"));
    let paused = h.changes(Request::Pause { refs: vec![prefix(&t2)] }).await.unwrap();
    assert_eq!(paused, [(prefix(&t2), "paused".into())]);
    wait_gone_from_engine(&h, id2).await;
    eventually("paused mark kept", || mark(&h, id2).as_deref() == Some("paused")).await;
    assert_eq!(h.states().await, ["done", "done"]);

    let t3 = torrent(167, "t3", &[("t3.mkv", GIB)]);
    let id3 = seeded_job(&h, &t3).await;
    h.swarm.refuse_saves(id3, Error::new(ErrorCode::StorageError, "could not save the resume data: disk full"));
    let (reply, done) = tokio::sync::oneshot::channel();
    h.running.ctx.owner.tell(Command::Shutdown { reply });
    let ended = tokio::time::timeout(Duration::from_secs(5), &mut h.running.owner).await.unwrap().unwrap();
    done.await.unwrap();
    assert_eq!(ended, super::super::owner::Ended::Stopped);
    let (intent, seeding) = db_row(&h, id3);
    assert_eq!((intent.as_str(), seeding.as_deref()), ("done", Some("on")));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_selection_reopens_a_seed_while_dry_and_refused_gets_leave_it_seeding() {
    let _guard = serial().await;
    let h = with_seeding(limits(None, None));
    let film = torrent(168, "film", &[("film.mkv", GIB), ("film.srt", 50_000)]);
    h.swarm.set_rate(FAST);
    let id = h.get(h.torrent_file(&film), &["film.mkv"]).await.unwrap().job.id;
    h.until("done", |jobs| jobs[0].status.name() == "done").await;
    eventually("seeded", || h.swarm.is_seed(id)).await;

    let dry = h
        .get_with(GetRequest {
            target: Target::Prefix(prefix(&film)),
            dir: Some(h.downloads()),
            files: vec!["film.srt".into()],
            max_size: None,
            dry_run: true,
        })
        .await
        .unwrap();
    assert_eq!(dry.outcome, GetOutcome::Planned);
    assert!(h.swarm.is_seed(id));
    assert_eq!(mark(&h, id).as_deref(), Some("on"));

    let refused = h
        .get_with(GetRequest {
            target: Target::Prefix(prefix(&film)),
            dir: Some(h.downloads()),
            files: vec!["film.srt".into()],
            max_size: Some(1),
            dry_run: false,
        })
        .await
        .unwrap_err();
    assert_eq!(refused.code, ErrorCode::TooLarge);
    assert!(h.swarm.is_seed(id));
    assert_eq!(mark(&h, id).as_deref(), Some("on"));

    h.swarm.set_rate(0);
    let updated = h.get(Target::Prefix(prefix(&film)), &["film.mkv", "film.srt"]).await.unwrap();
    assert_eq!(updated.outcome, GetOutcome::Updated);
    eventually("old seed left the engine", || !h.swarm.is_seed(id)).await;
    h.until("downloading the new file", |jobs| jobs[0].status.name() == "downloading").await;
    h.swarm.set_rate(FAST);
    h.until("done again", |jobs| jobs[0].status.name() == "done").await;
    eventually("seeded again", || h.swarm.is_seed(id)).await;
    assert_eq!(mark(&h, id).as_deref(), Some("on"));
    assert_eq!(h.status().await[0].progress.verified, GIB + 50_000);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_sixth_finish_displaces_the_oldest_and_resuming_does_not_make_six() {
    let _guard = serial().await;
    let h = with_seeding(limits(None, None));
    let torrents: Vec<_> = (169..175).map(|n| torrent(n, &format!("t{n}"), &[("f.mkv", GIB)])).collect();
    for t in &torrents {
        place(&h, t);
    }
    let ids: Vec<TorrentId> = torrents.iter().map(|t| t.info_hash.id()).collect();
    let first = seeded_job(&h, &torrents[0]).await;
    let first_second = torrential_core::time::now();
    while torrential_core::time::now() == first_second {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    for t in &torrents[1..] {
        seeded_job(&h, t).await;
    }
    eventually("oldest displaced", || !h.swarm.is_seed(first)).await;
    assert_eq!(mark(&h, first).as_deref(), Some("on"), "the displaced job keeps its mark");
    for id in &ids[1..] {
        eventually("newer seeds stay", || h.swarm.is_seed(*id)).await;
    }

    let newest = ids[5];
    h.changes(Request::Pause { refs: vec![prefix(&torrents[5])] }).await.unwrap();
    wait_gone_from_engine(&h, newest).await;
    eventually("oldest took the free place", || h.swarm.is_seed(first)).await;
    assert_eq!(mark(&h, newest).as_deref(), Some("paused"));

    h.changes(Request::Resume { refs: vec![prefix(&torrents[5])], all: false }).await.unwrap();
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert!(!h.swarm.is_seed(newest), "five seeds already hold every place");
    assert_eq!(mark(&h, newest).as_deref(), Some("on"));
    assert_eq!(ids.iter().filter(|id| h.swarm.is_seed(**id)).count(), 5);
}

#[tokio::test(flavor = "multi_thread")]
async fn streaming_holds_two_seeds_to_32k_each_and_releases_them() {
    let _guard = serial().await;
    let h = with_seeding(limits(None, None));
    let s1 = torrent(175, "s1", &[("s1.mkv", GIB)]);
    let s2 = torrent(176, "s2", &[("s2.mkv", GIB)]);
    let id1 = seeded_job(&h, &s1).await;
    let id2 = seeded_job(&h, &s2).await;
    h.swarm.set_rate(0);
    let film = torrent(177, "film.mkv", &[("film.mkv", 4 * MIB)]);
    h.swarm.withhold(film.info_hash.id(), u32::MAX);
    let id_film = h.get(h.torrent_file(&film), &[]).await.unwrap().job.id;
    h.until("film downloading", |jobs| jobs.iter().any(|j| j.id == id_film && j.status.name() == "downloading")).await;
    let path = format!("/{}/0/film.mkv", id_film.to_hex());
    let mut player = Player::connect(&h).await;
    let reading = tokio::spawn(async move { player.get(&path, "bytes=1000000-1000000099").await });
    let per_seed = NonZeroU32::new(32 * 1024);
    eventually("seeds held to 32 KiB/s each", || {
        h.swarm.upload_limit(id1) == per_seed && h.swarm.upload_limit(id2) == per_seed
    })
    .await;
    assert_eq!(h.swarm.upload_limit(id_film), None, "a downloading film gets no upload limit");
    reading.abort();
    eventually("seeds released", || h.swarm.upload_limit(id1).is_none() && h.swarm.upload_limit(id2).is_none()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn verifying_a_seed_clean_stays_seeding_and_repair_downloads_then_seeds() {
    let _guard = serial().await;
    let h = with_seeding(limits(None, None));
    let film = torrent(178, "film", &[("film.mkv", GIB), ("extras.mkv", GIB)]);
    let id = seeded_job(&h, &film).await;
    let verify = |repair| Request::Verify { reference: prefix(&film), repair };
    h.changes(verify(false)).await.unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let jobs = h.status().await;
        if h.swarm.is_seed(id) && matches!(jobs[0].status, JobStatus::Done { .. }) {
            break;
        }
        assert!(Instant::now() < deadline, "clean check did not go back to seeding: {jobs:?}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(mark(&h, id).as_deref(), Some("on"));

    h.swarm.damage(id, 2);
    h.swarm.set_rate(0);
    h.changes(verify(true)).await.unwrap();
    eventually("old seed left the engine", || !h.swarm.is_seed(id)).await;
    h.until("repairing", |jobs| jobs[0].status.name() == "downloading").await;
    assert_eq!(mark(&h, id), None);
    h.swarm.set_rate(FAST);
    h.until("done again", |jobs| jobs[0].status.name() == "done").await;
    eventually("seeded after repair", || h.swarm.is_seed(id)).await;
    assert_eq!(mark(&h, id).as_deref(), Some("on"));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_aborted_update_restart_seeds_again() {
    let _guard = serial().await;
    let h = with_seeding(limits(None, None));
    let film = torrent(179, "film", &[("film.mkv", GIB)]);
    let id = seeded_job(&h, &film).await;
    place(&h, &film);
    let db = rusqlite::Connection::open(h.dir.path().join("state.db")).unwrap();
    db.execute_batch(
        "CREATE TRIGGER no_seed_saves BEFORE INSERT ON resume BEGIN SELECT RAISE(FAIL, 'disk I/O error'); END;",
    )
    .unwrap();
    let refused = h.running.ctx.owner.ask(|reply| Command::Restart { reply }).await;
    assert_eq!(
        refused.map_err(|e| (e.code, e.message)),
        Err((ErrorCode::StorageError, "the engine could not save the progress of every download".into()))
    );
    db.execute_batch("DROP TRIGGER no_seed_saves").unwrap();
    eventually("seeded again after aborted restart", || h.swarm.is_seed(id)).await;
    assert_eq!(mark(&h, id).as_deref(), Some("on"));
    assert_eq!(h.states().await, ["done"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn seeding_metrics_count_ended_reason_and_seconds() {
    let _guard = serial().await;
    let h = with_seeding(limits(Some(2.0), Some(Duration::from_secs(5))));
    let ratio = torrent(180, "ratio", &[("a.mkv", GIB)]);
    let timed = torrent(181, "timed", &[("b.mkv", GIB)]);
    let before_ratio = ended("ratio");
    let before_time = ended("time");
    let before_count = seconds_count();
    let before_sum = seconds_sum();
    let id_ratio = seeded_job(&h, &ratio).await;
    h.swarm.set_counters(id_ratio, 2 * GIB, GIB, Duration::from_secs(1));
    eventually("ratio ended", || mark(&h, id_ratio).is_none() && !h.swarm.is_seed(id_ratio)).await;
    let id_time = seeded_job(&h, &timed).await;
    h.swarm.set_counters(id_time, 0, GIB, Duration::from_secs(5));
    eventually("time ended", || mark(&h, id_time).is_none() && !h.swarm.is_seed(id_time)).await;
    assert_eq!(ended("ratio") - before_ratio, 1.0);
    assert_eq!(ended("time") - before_time, 1.0);
    assert_eq!(seconds_count() - before_count, 2.0);
    let summed = seconds_sum() - before_sum;
    assert!((5.8..8.0).contains(&summed), "seeding seconds summed {summed}");
    let handle = (*engine_metrics::handle().expect("a metrics recorder")).clone();
    let text = handle.render();
    assert!(text.contains("torrential_seeding_torrents{state=\"active\"}"), "{text}");
}

#[tokio::test(flavor = "multi_thread")]
async fn verifying_a_paused_mark_out_of_engine_leaves_it_paused() {
    let _guard = serial().await;
    let h = with_seeding(limits(None, None));
    let film = torrent(182, "film", &[("film.mkv", GIB)]);
    let id = seeded_job(&h, &film).await;
    h.changes(Request::Pause { refs: vec![prefix(&film)] }).await.unwrap();
    wait_gone_from_engine(&h, id).await;
    eventually("paused mark", || mark(&h, id).as_deref() == Some("paused")).await;
    h.changes(Request::Verify { reference: prefix(&film), repair: false }).await.unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let jobs = h.status().await;
        if mark(&h, id).as_deref() == Some("paused")
            && matches!(jobs[0].status, JobStatus::Done { .. })
            && !h.swarm.is_seed(id)
        {
            break;
        }
        assert!(Instant::now() < deadline, "verify of a paused seed stuck: {jobs:?}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn verify_report_damage_clears_mark_and_fails_the_job() {
    let _guard = serial().await;
    let h = with_seeding(limits(None, None));
    let film = torrent(183, "film", &[("film.mkv", GIB)]);
    let id = seeded_job(&h, &film).await;
    h.swarm.damage(id, 2);
    let before_failed = ended("failed");
    let before_reopened = ended("reopened");
    h.changes(Request::Verify { reference: prefix(&film), repair: false }).await.unwrap();
    h.until("failed", |jobs| jobs[0].status.name() == "error").await;
    eventually("left engine", || !h.swarm.is_seed(id)).await;
    assert_eq!(mark(&h, id), None);
    assert_eq!(ended("failed") - before_failed, 1.0);
    assert_eq!(ended("reopened") - before_reopened, 0.0);
    let jobs = h.status().await;
    let JobStatus::Error { error } = &jobs[0].status else { panic!("{jobs:?}") };
    assert_eq!(error.code, ErrorCode::VerificationFailed);
    assert_eq!(error.message, "2 damaged pieces in the selected files");
}

#[tokio::test(flavor = "multi_thread")]
async fn rechecking_a_seed_ignores_compression_and_removes_it_for_lost_files() {
    let _guard = serial().await;
    let h = with_seeding(limits(None, None));
    let intact = torrent(188, "intact", &[("intact.mkv", GIB)]);
    let id_intact = seeded_job(&h, &intact).await;
    h.disk.directory(h.downloads());
    let metadata = intact.metainfo().unwrap();
    let intact_path = files::path(&metadata, &metadata.files[0], &h.downloads());
    h.disk.file_with_allocated(&intact_path, GIB, GIB / 2);
    let conn = rusqlite::Connection::open(h.dir.path().join("state.db")).unwrap();
    let before_resume: Vec<u8> =
        conn.query_row("SELECT bytes FROM resume WHERE job = ?1", [id_intact.to_hex()], |r| r.get(0)).unwrap();
    let reply = h.get(Target::Prefix(prefix(&intact)), &[]).await.unwrap();
    assert_eq!(reply.outcome, GetOutcome::Existing);
    assert_eq!(mark(&h, id_intact).as_deref(), Some("on"));
    assert!(h.swarm.is_seed(id_intact));
    let after_resume: Vec<u8> =
        conn.query_row("SELECT bytes FROM resume WHERE job = ?1", [id_intact.to_hex()], |r| r.get(0)).unwrap();
    assert_eq!(after_resume, before_resume, "the seeding counts were kept");

    let film = torrent(184, "film", &[("film.mkv", GIB)]);
    let id = seeded_job(&h, &film).await;
    let before = ended("reopened");
    h.swarm.set_rate(0);
    let reply = h.get(Target::Prefix(prefix(&film)), &[]).await.unwrap();
    assert!(matches!(reply.outcome, GetOutcome::Queued | GetOutcome::Started), "{:?}", reply.outcome);
    assert_eq!(reply.job.progress.verified, 0);
    h.until("downloading from scratch", |jobs| jobs.iter().any(|j| j.id == id && j.status.name() == "downloading"))
        .await;
    let jobs = h.status().await;
    assert_eq!(jobs.iter().find(|j| j.id == id).unwrap().progress.verified, 0);
    assert_eq!(mark(&h, id), None);
    assert_eq!(ended("reopened") - before, 1.0);
    let saved: i64 = conn.query_row("SELECT COUNT(*) FROM resume WHERE job = ?1", [id.to_hex()], |r| r.get(0)).unwrap();
    assert_eq!(saved, 0, "the dropped resume data did not come back");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_evicted_seed_that_stays_in_the_plays_folder_seeds_again() {
    let _guard = serial().await;
    let gate =
        Gate::holding(|event| matches!(event, EngineEvent::Removed { id } if *id == TorrentId::from_bytes([185; 20])));
    let h = Harness::with_outside(
        fake::Search::new(vec![]),
        Outside {
            seeding: Some(limits(None, None)),
            seed_retry: Duration::from_millis(25),
            stream_idle: Duration::from_millis(120),
            plays_max: 2 * MIB,
            gate: Some(gate.clone()),
            ..Outside::default()
        },
    );
    h.swarm.set_rate(FAST);
    let older = torrent(185, "older.mkv", &[("older.mkv", 2 * MIB)]);
    h.swarm.publish(older.clone());
    let (status, body) =
        super::web::post(&h, "/api/play", serde_json::json!({ "ref": super::web::magnet_link(&older) })).await;
    assert_eq!(status, 200, "{body}");
    let id = older.info_hash.id();
    h.until("older done", |jobs| jobs.iter().any(|j| j.id == id && matches!(j.status, JobStatus::Done { .. }))).await;
    eventually("older seeded", || h.swarm.is_seed(id)).await;
    assert_eq!(mark(&h, id).as_deref(), Some("on"));
    let folder = h.play_folder(&older);
    h.disk.directory(&folder);
    let metainfo = older.metainfo().unwrap();
    for file in &metainfo.files {
        h.disk.file(files::path(&metainfo, file, &folder), file.size);
    }

    gate.close();
    let newer = torrent(186, "newer.mkv", &[("newer.mkv", 2 * MIB)]);
    h.swarm.publish(newer.clone());
    h.swarm.set_rate(0);
    let (status, body) =
        super::web::post(&h, "/api/play", serde_json::json!({ "ref": super::web::magnet_link(&newer) })).await;
    assert_eq!(status, 200, "{body}");
    gate.until_held(1).await;
    let (_file, _lease) = h.running.ctx.owner.ask(|reply| Command::Stream { id, index: 0, reply }).await.unwrap();
    gate.open();
    eventually("older seeded again after staying", || h.swarm.is_seed(id)).await;
    assert_eq!(mark(&h, id).as_deref(), Some("on"));
    assert!(h.status().await.iter().any(|job| job.id == id));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_save_while_stopping_a_verifying_seed_keeps_it_done_and_seeds_again() {
    let _guard = serial().await;
    let gate = Gate::holding(|event| matches!(event, EngineEvent::Checked { .. }));
    let h = Harness::with_outside(
        fake::Search::new(vec![]),
        Outside {
            seeding: Some(limits(None, None)),
            seed_retry: Duration::from_millis(25),
            stream_idle: Duration::from_millis(120),
            gate: Some(gate.clone()),
            ..Outside::default()
        },
    );
    let film = torrent(187, "film", &[("film.mkv", GIB)]);
    let id = seeded_job(&h, &film).await;
    place(&h, &film);
    gate.close();
    h.changes(Request::Verify { reference: prefix(&film), repair: false }).await.unwrap();
    gate.until_held(1).await;
    h.swarm.refuse_saves(id, Error::new(ErrorCode::StorageError, "could not save the resume data: disk full"));
    let refused = h.running.ctx.owner.ask(|reply| Command::Restart { reply }).await;
    assert!(refused.is_err());
    eventually("seeded again after the aborted restart", || h.swarm.is_seed(id)).await;
    assert_eq!(mark(&h, id).as_deref(), Some("on"));
    assert_eq!(h.states().await, ["done"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn old_resume_data_after_remove_does_not_touch_the_new_download() {
    let _guard = serial().await;
    let gate = Gate::holding(|event| match event {
        EngineEvent::ResumeData { id, .. } | EngineEvent::Removed { id } => *id == TorrentId::from_bytes([189; 20]),
        _ => false,
    });
    let h = Harness::with_outside(
        fake::Search::new(vec![]),
        Outside { gate: Some(gate.clone()), save_resume_every: Duration::from_secs(60), ..Outside::default() },
    );
    let film = torrent(189, "film.mkv", &[("film.mkv", GIB)]);
    h.swarm.set_rate(GIB / 2);
    let id = h.get(h.torrent_file(&film), &[]).await.unwrap().job.id;
    h.until("partly downloaded", |jobs| jobs[0].progress.verified >= GIB / 4).await;
    h.swarm.set_rate(0);
    gate.close();
    h.changes(Request::Pause { refs: vec![prefix(&film)] }).await.unwrap();
    gate.until_held(1).await;
    h.changes(Request::Remove { refs: vec![prefix(&film)], delete: false }).await.unwrap();
    gate.until_held(2).await;
    let again = h.get(h.torrent_file(&film), &[]).await.unwrap();
    assert_eq!(again.outcome, GetOutcome::Queued);
    assert_eq!(again.job.progress.verified, 0);
    gate.open();
    h.until("new download starts", |jobs| jobs.iter().any(|j| j.id == id && j.status.name() == "downloading")).await;
    let jobs = h.status().await;
    assert_eq!(jobs.iter().find(|j| j.id == id).unwrap().progress.verified, 0);
    let conn = rusqlite::Connection::open(h.dir.path().join("state.db")).unwrap();
    let saved: i64 = conn.query_row("SELECT COUNT(*) FROM resume WHERE job = ?1", [id.to_hex()], |r| r.get(0)).unwrap();
    assert_eq!(saved, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_during_a_seed_verify_finishes_and_keeps_it_done_with_its_mark() {
    let _guard = serial().await;
    let gate = Gate::holding(|event| matches!(event, EngineEvent::Checked { .. } | EngineEvent::ResumeData { .. }));
    let mut h = Harness::with_outside(
        fake::Search::new(vec![]),
        Outside {
            seeding: Some(limits(None, None)),
            seed_retry: Duration::from_millis(25),
            stream_idle: Duration::from_millis(120),
            save_resume_every: Duration::from_secs(60),
            gate: Some(gate.clone()),
            ..Outside::default()
        },
    );
    let film = torrent(190, "film", &[("film.mkv", GIB)]);
    let id = seeded_job(&h, &film).await;
    gate.close();
    h.changes(Request::Verify { reference: prefix(&film), repair: false }).await.unwrap();
    gate.until_held(1).await;
    let ctx = h.running.ctx.clone();
    let restart = tokio::spawn(async move { ctx.owner.ask(|reply| Command::Restart { reply }).await });
    gate.until_held(2).await;
    assert!(!restart.is_finished());
    gate.open();
    let restarted = tokio::time::timeout(Duration::from_secs(2), restart).await.unwrap().unwrap();
    assert!(restarted.is_ok(), "{restarted:?}");
    let ended = tokio::time::timeout(Duration::from_secs(2), &mut h.running.owner).await.unwrap().unwrap();
    assert_eq!(ended, super::super::owner::Ended::Restart);
    assert_eq!(db_row(&h, id), ("done".into(), Some("on".into())));
}
