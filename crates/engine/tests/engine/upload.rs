use std::fs;
use std::time::{Duration, Instant};

use tempfile::TempDir;
use torrential_engine::{
    AddTorrent, Alert, Config, PieceSize, TorrentFormat, TorrentSource, TorrentState, UploadPolicy, create_torrent,
};

use crate::support::{Fixture, Node, PIECE, bencode, rate, sha256_file, total_size, upload};

const FILES: [(&str, usize); 2] = [("a.bin", 60_000), ("b.bin", 40_000)];

struct Served {
    leecher_uploaded: u64,
    leecher_downloaded: u64,
    peer_verified: u64,
    total: u64,
}

fn serve_third_peer(policy: UploadPolicy, name: &str) -> Served {
    let fixture = Fixture::new(name, &FILES, 7);
    let torrent = fixture.torrent(TorrentFormat::V1);
    let total = total_size(&torrent);

    let mut seeder = Node::new(Config::loopback());
    seeder.seed(&torrent, fixture.save_path());

    let mut leecher = Node::new(upload(policy));
    let leecher_dir = TempDir::new().unwrap();
    let mut add = AddTorrent::new(TorrentSource::Metainfo(torrent.clone()), leecher_dir.path());
    add.peers = vec![seeder.addr()];
    let leecher_id = leecher.add(add);
    leecher.wait_for("leecher finish", |a| matches!(a, Alert::TorrentFinished { .. }));
    drop(seeder);

    let mut peer = Node::new(Config::loopback());
    let peer_dir = TempDir::new().unwrap();
    let mut add = AddTorrent::new(TorrentSource::Metainfo(torrent.clone()), peer_dir.path());
    add.peers = vec![leecher.addr()];
    let peer_id = peer.add(add);
    match policy {
        UploadPolicy::Off => {
            peer.wait_until("connected to the leecher", |s| s.status(peer_id).unwrap().seeds == 1);
            peer.idle(Duration::from_secs(1));
            assert_eq!(peer.status(peer_id).seeds, 1, "the leecher stayed connected");
        }
        _ => {
            peer.finish(peer_id);
            for file in fixture.files.keys() {
                assert_eq!(
                    sha256_file(&fixture.path_in(peer_dir.path(), file)),
                    Some(fixture.sha256(file)),
                    "{file} reached the third peer intact"
                );
            }
        }
    }

    let leecher_status = leecher.status(leecher_id);
    Served {
        leecher_uploaded: leecher_status.uploaded_payload,
        leecher_downloaded: leecher_status.downloaded_payload,
        peer_verified: peer.status(peer_id).progress.verified_selected_bytes(),
        total,
    }
}

#[test]
fn upload_off_sends_no_payload_to_a_peer_that_needs_it() {
    let served = serve_third_peer(UploadPolicy::Off, "off");
    assert_eq!(served.leecher_uploaded, 0);
    assert_eq!(served.peer_verified, 0);
    assert_eq!(served.leecher_downloaded, served.total);
}

#[test]
fn upload_normal_serves_the_same_peer() {
    let served = serve_third_peer(UploadPolicy::Normal, "normal");
    assert_eq!(served.peer_verified, served.total);
    assert!(served.leecher_uploaded >= served.total, "uploaded {} of {}", served.leecher_uploaded, served.total);
}

const UPLOAD_LIMIT: u32 = 16 * 1024;

#[test]
fn a_per_torrent_upload_limit_holds_and_does_not_come_back_from_resume_data() {
    let fixture = Fixture::new("upload_limit", &[("a.bin", 600_000)], 17);
    let torrent = fixture.torrent(TorrentFormat::V1);
    let total = total_size(&torrent);

    let mut seeder = Node::new(Config::loopback());
    let id = seeder.seed(&torrent, fixture.save_path());
    seeder.session.set_upload_limit(id, rate(UPLOAD_LIMIT)).unwrap();
    seeder.idle(Duration::from_millis(100));

    let mut leecher = Node::new(Config::loopback());
    let download = TempDir::new().unwrap();
    let mut add = AddTorrent::new(TorrentSource::Metainfo(torrent.clone()), download.path());
    add.peers = vec![seeder.addr()];
    let leecher_id = leecher.add(add);
    leecher.wait_until("connected to the seeder", |s| s.status(leecher_id).unwrap().seeds == 1);
    leecher.idle(Duration::from_millis(1500));
    let received = leecher.status(leecher_id).downloaded_payload;
    assert!(received > 0, "the limited seed uploaded nothing");
    assert!(received <= 6 * u64::from(UPLOAD_LIMIT), "1.5 s at 16 KiB/s delivered {received} bytes");

    seeder.session.save_resume_data(id).unwrap();
    let Alert::ResumeDataSaved { data, .. } =
        seeder.wait_for("resume data", |a| matches!(a, Alert::ResumeDataSaved { .. }))
    else {
        unreachable!()
    };
    assert_eq!(bencode::dict_int(data.as_bytes(), b"upload_rate_limit"), Some(-1));
    drop(leecher);
    drop(seeder);

    let mut resumed = Node::new(Config::loopback());
    let mut add = AddTorrent::new(TorrentSource::Resume(data), fixture.save_path());
    assert_eq!(resumed.add(add.clone()), id);
    resumed.wait_until("seeding again", |s| {
        let status = s.status(id).unwrap();
        matches!(status.state, TorrentState::Finished | TorrentState::Seeding)
            && status.progress.verified_selected_bytes() == total
    });

    let mut second = Node::new(Config::loopback());
    let second_dir = TempDir::new().unwrap();
    add.source = TorrentSource::Metainfo(torrent);
    add.save_path = second_dir.path().to_owned();
    add.peers = vec![resumed.addr()];
    let second_id = second.add(add);
    second.finish(second_id);
    assert_eq!(sha256_file(&fixture.path_in(second_dir.path(), "a.bin")), Some(fixture.sha256("a.bin")));
}

#[test]
fn a_capped_upload_limit_is_one_total_for_the_session() {
    let limit = 64 * 1024;
    let one = Fixture::new("capped_one", &[("a.bin", 512 * 1024)], 21);
    let two = Fixture::new("capped_two", &[("a.bin", 512 * 1024)], 22);
    let one_torrent = one.torrent(TorrentFormat::V1);
    let two_torrent = two.torrent(TorrentFormat::V1);

    let mut seeder = Node::new(upload(UploadPolicy::Capped(rate(limit).unwrap())));
    let id_one = seeder.seed(&one_torrent, one.save_path());
    let id_two = seeder.seed(&two_torrent, two.save_path());

    let mut first = Node::new(Config::loopback());
    let dir_one = TempDir::new().unwrap();
    let mut add = AddTorrent::new(TorrentSource::Metainfo(one_torrent), dir_one.path());
    add.peers = vec![seeder.addr()];
    let first_id = first.add(add);

    let mut second = Node::new(Config::loopback());
    let dir_two = TempDir::new().unwrap();
    let mut add = AddTorrent::new(TorrentSource::Metainfo(two_torrent), dir_two.path());
    add.peers = vec![seeder.addr()];
    let second_id = second.add(add);

    seeder.wait_until("both leechers connected", |s| {
        s.status(id_one).unwrap().peers == 1 && s.status(id_two).unwrap().peers == 1
    });
    let before = first.status(first_id).downloaded_payload + second.status(second_id).downloaded_payload;
    seeder.idle(Duration::from_secs(2));
    let after = first.status(first_id).downloaded_payload + second.status(second_id).downloaded_payload;
    let received = after - before;
    assert!(received > 0, "nothing arrived over the capped session");
    assert!(received <= 6 * u64::from(limit), "two seeds received {received} bytes in 2 s at one 64 KiB/s limit");
}

#[test]
fn a_low_capped_upload_limit_does_not_slow_a_download() {
    const SIZE: usize = 64 * 1024 * 1024;
    let source = TempDir::new().unwrap();
    let folder = source.path().join("big");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("a.bin"), vec![0u8; SIZE]).unwrap();
    let torrent = create_torrent(&folder, PieceSize::new(PIECE).unwrap(), TorrentFormat::V1).unwrap();

    let mut seeder = Node::new(Config::loopback());
    seeder.seed(&torrent, source.path());

    let mut leecher = Node::new(upload(UploadPolicy::Capped(rate(50_000).unwrap())));
    let download = TempDir::new().unwrap();
    let mut add = AddTorrent::new(TorrentSource::Metainfo(torrent), download.path());
    add.peers = vec![seeder.addr()];
    let start = Instant::now();
    let id = leecher.add(add);
    leecher.wait_for("download finish", |a| matches!(a, Alert::TorrentFinished { .. }));
    let elapsed = start.elapsed();
    assert!(
        elapsed < Duration::from_secs(15),
        "64 MiB took {elapsed:?} with a 50 KB/s upload cap; counting headers would take over 30 s"
    );
    leecher.session.pause(id).unwrap();
    leecher.wait_for("paused", |a| matches!(a, Alert::TorrentPaused { .. }));
    assert_eq!(fs::metadata(download.path().join("big").join("a.bin")).unwrap().len(), SIZE as u64);
}

#[test]
fn a_seed_only_torrent_with_missing_data_requests_nothing() {
    let fixture = Fixture::new("seed_only_missing", &[("a.bin", 200_000)], 23);
    let torrent = fixture.torrent(TorrentFormat::V1);
    let total = total_size(&torrent);

    let mut seeder = Node::new(Config::loopback());
    seeder.seed(&torrent, fixture.save_path());

    let mut hidden = Node::new(Config::loopback());
    let download = TempDir::new().unwrap();
    let mut add = AddTorrent::new(TorrentSource::Metainfo(torrent.clone()), download.path());
    add.seed_only = true;
    add.peers = vec![seeder.addr()];
    let id = hidden.add(add);
    hidden.wait_until("connected to the seeder", |s| {
        let status = s.status(id).unwrap();
        status.peers == 1 && status.progress.verified_selected_bytes() == 0
    });
    hidden.idle(Duration::from_millis(500));
    let status = hidden.status(id);
    assert_eq!(status.downloaded_payload, 0);
    assert_eq!(status.all_time_download, 0);
    assert_eq!(status.progress.verified_selected_bytes(), 0);

    hidden.session.save_resume_data(id).unwrap();
    let Alert::ResumeDataSaved { data, .. } =
        hidden.wait_for("resume data", |a| matches!(a, Alert::ResumeDataSaved { .. }))
    else {
        unreachable!()
    };
    assert_eq!(bencode::dict_int(data.as_bytes(), b"upload_mode"), Some(0));
    drop(hidden);

    let mut resumed = Node::new(Config::loopback());
    let mut add = AddTorrent::new(TorrentSource::Resume(data), download.path());
    add.peers = vec![seeder.addr()];
    assert_eq!(resumed.add(add), id);
    resumed.finish(id);
    assert_eq!(resumed.status(id).progress.verified_selected_bytes(), total);
    assert_eq!(sha256_file(&fixture.path_in(download.path(), "a.bin")), Some(fixture.sha256("a.bin")));
}

#[test]
fn a_seed_only_finished_torrent_drops_seed_peers_and_serves_one_that_needs_data() {
    let fixture = Fixture::new("seed_only_finished", &[("a.bin", 200_000)], 29);
    let torrent = fixture.torrent(TorrentFormat::V1);
    let total = total_size(&torrent);

    let mut seeder = Node::new(Config::loopback());
    let mut add = AddTorrent::new(TorrentSource::Metainfo(torrent.clone()), fixture.save_path());
    add.seed_only = true;
    let id = seeder.add(add);
    seeder.wait_until("seed only torrent ready", |s| {
        let status = s.status(id).unwrap();
        matches!(status.state, TorrentState::Finished | TorrentState::Seeding)
            && status.progress.verified_selected_bytes() == total
    });

    let mut other_seed = Node::new(Config { reconnect_wait: None, ..Config::loopback() });
    let add = AddTorrent::new(TorrentSource::Metainfo(torrent.clone()), fixture.save_path());
    let other_id = other_seed.add(add);
    other_seed.wait_until("other seed ready", |s| {
        matches!(s.status(other_id).unwrap().state, TorrentState::Finished | TorrentState::Seeding)
    });
    other_seed.session.connect_peer(other_id, seeder.addr()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while seeder.status(id).peers == 0 {
        assert!(Instant::now() < deadline, "the other seed never connected");
        std::thread::sleep(Duration::from_millis(5));
    }
    seeder.wait_until("the other seed dropped", |s| s.status(id).unwrap().peers == 0);

    let mut leecher = Node::new(Config::loopback());
    let download = TempDir::new().unwrap();
    let mut add = AddTorrent::new(TorrentSource::Metainfo(torrent), download.path());
    add.peers = vec![seeder.addr()];
    let leecher_id = leecher.add(add);
    leecher.finish(leecher_id);
    assert_eq!(sha256_file(&fixture.path_in(download.path(), "a.bin")), Some(fixture.sha256("a.bin")));
}
