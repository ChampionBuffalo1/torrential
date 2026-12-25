use std::num::NonZeroU32;
use std::time::Duration;

use tempfile::TempDir;
use torrential_engine::{
    AddTorrent, Alert, Config, FileIndex, FileSelection, TorrentFormat, TorrentSource, TorrentState,
};

use crate::support::{Fixture, Node, PIECE, bencode, sha256_file, total_size};

#[test]
fn resume_data_restarts_a_dropped_session_without_a_full_recheck() {
    let fixture = Fixture::new("resume", &[("a.bin", 200_000), ("b.bin", 280_000)], 5);
    let torrent = fixture.torrent(TorrentFormat::V1);
    let total = total_size(&torrent);
    let mut seeder = Node::new(Config::loopback());
    seeder.seed(&torrent, fixture.save_path());
    let download = TempDir::new().unwrap();

    let mut first = Node::new(Config::loopback());
    let mut add = AddTorrent::new(TorrentSource::Metainfo(torrent.clone()), download.path());
    add.peers = vec![seeder.addr()];
    let id = first.add_slowly(add, 256 * 1024);
    first
        .wait_until("some verified pieces", |s| s.status(id).unwrap().progress.verified_selected_bytes() >= 128 * 1024);
    let saved = first.status(id).progress.verified_selected_bytes();
    assert!(saved < total, "saved mid-download at {saved} of {total}");
    first.session.save_resume_data(id).unwrap();
    let Alert::ResumeDataSaved { data, .. } =
        first.wait_for("resume data", |a| matches!(a, Alert::ResumeDataSaved { .. }))
    else {
        unreachable!()
    };
    drop(first);
    let resumed = recorded_bytes(data.as_bytes(), total);
    assert!(resumed > 0, "the resume data records downloaded pieces");

    let mut second = Node::new(Config::loopback());
    let mut add = AddTorrent::new(TorrentSource::Resume(data), download.path());
    add.peers = vec![seeder.addr()];
    assert_eq!(second.add(add), id);
    second.finish(id);

    let states: Vec<(TorrentState, TorrentState)> = second
        .log
        .iter()
        .filter_map(|a| match a {
            Alert::StateChanged { from, to, .. } => Some((*from, *to)),
            _ => None,
        })
        .collect();
    assert_eq!(states.first(), Some(&(TorrentState::CheckingResumeData, TorrentState::Downloading)));
    assert!(!states.iter().any(|&(_, to)| to == TorrentState::CheckingFiles), "no full recheck: {states:?}");
    let downloaded = second.status(id).downloaded_payload;
    assert!(
        downloaded <= total - resumed,
        "the restarted session downloaded {downloaded} bytes, more than the {} it lacked",
        total - resumed
    );
    for file in fixture.files.keys() {
        assert_eq!(
            sha256_file(&fixture.path_in(download.path(), file)),
            Some(fixture.sha256(file)),
            "{file} matches the original"
        );
    }
}

#[test]
fn a_save_if_progressed_skips_a_torrent_with_nothing_new() {
    let fixture = Fixture::new("unchanged", &[("a.bin", 100_000)], 9);
    let torrent = fixture.torrent(TorrentFormat::V1);
    let mut node = Node::new(Config::loopback());
    let id = node.seed(&torrent, fixture.save_path());
    let answer = |node: &mut Node| {
        node.session.save_resume_data_if_progressed(id).unwrap();
        node.wait_for("an answer", |a| matches!(a, Alert::ResumeDataSaved { .. } | Alert::ResumeDataUnchanged { .. }))
    };
    assert!(matches!(answer(&mut node), Alert::ResumeDataSaved { .. }), "checking the files is progress");
    assert_eq!(answer(&mut node), Alert::ResumeDataUnchanged { torrent: torrent.info_hash() });
}

/// Bytes in the pieces the resume data marks as on disk. libtorrent writes
/// `pieces` as a bitfield, most significant bit first. It lists flushed
/// pieces only, so it can trail the verified count in the status.
fn recorded_bytes(resume: &[u8], total: u64) -> u64 {
    let raw = bencode::dict_value(resume, b"pieces").expect("pieces bitfield");
    let bits = bencode::string(raw).unwrap();
    let piece = u64::from(PIECE);
    let count = total.div_ceil(piece);
    (0..count)
        .filter(|&i| bits[(i / 8) as usize] & (0x80 >> (i % 8)) != 0)
        .map(|i| if i == count - 1 { total - i * piece } else { piece })
        .sum()
}

#[test]
fn a_file_selected_after_the_resume_data_was_saved_still_downloads() {
    let fixture = Fixture::new("grown", &[("a.bin", 40_000), ("b.bin", 30_000), ("c.bin", 50_000)], 31);
    let torrent = fixture.torrent(TorrentFormat::V1);
    let mut seeder = Node::new(Config::loopback());
    seeder.seed(&torrent, fixture.save_path());
    let download = TempDir::new().unwrap();
    let only = |files: &[u32]| FileSelection::Only(files.iter().map(|&i| FileIndex::new(i)).collect());

    let mut first = Node::new(Config::loopback());
    let mut add = AddTorrent::new(TorrentSource::Metainfo(torrent.clone()), download.path());
    add.files = only(&[0]);
    add.peers = vec![seeder.addr()];
    let id = first.add(add);
    first.finish(id);
    first.session.save_resume_data(id).unwrap();
    let Alert::ResumeDataSaved { data, .. } =
        first.wait_for("resume data", |a| matches!(a, Alert::ResumeDataSaved { .. }))
    else {
        unreachable!()
    };
    drop(first);

    let mut second = Node::new(Config::loopback());
    let mut add = AddTorrent::new(TorrentSource::Resume(data), download.path());
    add.files = only(&[0, 2]);
    add.peers = vec![seeder.addr()];
    assert_eq!(second.add(add), id);
    second.finish(id);
    assert_eq!(sha256_file(&fixture.path_in(download.path(), "c.bin")), Some(fixture.sha256("c.bin")));
    assert_eq!(second.status(id).progress.verified_selected_bytes(), 90_000);
}

#[test]
fn lifetime_counters_survive_resume_data() {
    let fixture = Fixture::new("counters", &[("a.bin", 200_000)], 37);
    let torrent = fixture.torrent(TorrentFormat::V1);
    let total = total_size(&torrent);

    let mut seeder = Node::new(Config::loopback());
    seeder.seed(&torrent, fixture.save_path());

    let mut first = Node::new(Config::loopback());
    let download = TempDir::new().unwrap();
    let mut add = AddTorrent::new(TorrentSource::Metainfo(torrent.clone()), download.path());
    add.peers = vec![seeder.addr()];
    let id = first.add(add);
    first.wait_for("finished", |a| matches!(a, Alert::TorrentFinished { .. }));
    first.wait_until("counters and finished time", |s| {
        let status = s.status(id).unwrap();
        status.all_time_download >= total && status.finished_for >= Duration::from_secs(1)
    });
    drop(seeder);

    let mut second = Node::new(Config::loopback());
    let second_dir = TempDir::new().unwrap();
    let mut add = AddTorrent::new(TorrentSource::Metainfo(torrent.clone()), second_dir.path());
    add.peers = vec![first.addr()];
    second.add(add);
    second.wait_for("second finished", |a| matches!(a, Alert::TorrentFinished { .. }));
    first.wait_until("upload counted", |s| s.status(id).unwrap().all_time_upload >= total);
    drop(second);

    first.session.pause(id).unwrap();
    first.wait_for("paused", |a| matches!(a, Alert::TorrentPaused { .. }));
    let before = first.status(id);
    assert!(before.all_time_upload >= total);
    assert!(before.all_time_download >= total);
    assert!(before.finished_for >= Duration::from_secs(1));

    first.session.save_resume_data(id).unwrap();
    let Alert::ResumeDataSaved { data, .. } =
        first.wait_for("resume data", |a| matches!(a, Alert::ResumeDataSaved { .. }))
    else {
        unreachable!()
    };
    drop(first);

    let mut reopened = Node::new(Config::loopback());
    let add = AddTorrent::new(TorrentSource::Resume(data), download.path());
    assert_eq!(reopened.add(add), id);
    reopened.wait_until("finished again", |s| {
        let status = s.status(id).unwrap();
        !status.paused && matches!(status.state, TorrentState::Finished | TorrentState::Seeding)
    });
    let after = reopened.status(id);
    assert_eq!(after.all_time_upload, before.all_time_upload);
    assert_eq!(after.all_time_download, before.all_time_download);
    assert!(after.finished_for >= before.finished_for);
}

#[test]
fn max_connections_in_add_torrent_holds_after_resume_data() {
    let fixture = Fixture::new("max_conn", &[("a.bin", 400_000)], 41);
    let torrent = fixture.torrent(TorrentFormat::V1);
    let total = total_size(&torrent);

    let mut first = Node::new(Config::loopback());
    let id = first.seed(&torrent, fixture.save_path());
    first.session.set_max_connections(id, NonZeroU32::new(3)).unwrap();
    first.session.save_resume_data(id).unwrap();
    let Alert::ResumeDataSaved { data, .. } =
        first.wait_for("resume data", |a| matches!(a, Alert::ResumeDataSaved { .. }))
    else {
        unreachable!()
    };
    assert_eq!(bencode::dict_int(data.as_bytes(), b"max_connections"), Some(-1));
    drop(first);

    let mut seeder = Node::new(Config::loopback());
    let mut add = AddTorrent::new(TorrentSource::Resume(data), fixture.save_path());
    add.seed_only = true;
    add.max_connections = NonZeroU32::new(2);
    assert_eq!(seeder.add(add), id);
    seeder.wait_until("ready to seed", |s| {
        let status = s.status(id).unwrap();
        matches!(status.state, TorrentState::Finished | TorrentState::Seeding)
            && status.progress.verified_selected_bytes() == total
    });

    let mut leechers = Vec::new();
    for _ in 0..3 {
        let mut node = Node::new(Config::loopback());
        let dir = TempDir::new().unwrap();
        let mut add = AddTorrent::new(TorrentSource::Metainfo(torrent.clone()), dir.path());
        add.peers = vec![seeder.addr()];
        node.add_slowly(add, 16 * 1024);
        leechers.push((node, dir));
    }
    seeder.wait_until("two leechers", |s| s.status(id).unwrap().peers >= 2);
    seeder.idle(Duration::from_millis(500));
    let peers = seeder.status(id).peers;
    assert!(peers <= 2, "a torrent capped at 2 peers held {peers}");
}
