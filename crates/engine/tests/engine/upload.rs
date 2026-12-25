use std::fs;
use std::time::{Duration, Instant};

use tempfile::TempDir;
use torrential_engine::{
    AddTorrent, Alert, Config, PieceSize, TorrentFormat, TorrentSource, TorrentState, UploadPolicy, create_torrent,
};

use crate::support::{Fixture, Node, PIECE, bencode, drop_all, rate, sha256_file, total_size, upload};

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

const UPLOAD_LIMIT: u32 = 32 * 1024;
const UPLOAD_WINDOW: Duration = Duration::from_millis(550);

#[test]
fn a_per_torrent_upload_limit_holds_and_does_not_come_back_from_resume_data() {
    let mut leecher = Node::new(Config::loopback());
    let fixture = Fixture::new("upload_limit", &[("a.bin", 256 * 1024)], 17);
    let torrent = fixture.torrent(TorrentFormat::V1);
    let total = total_size(&torrent);

    let mut seeder = Node::new(Config::loopback());
    let id = seeder.seed(&torrent, fixture.save_path());
    seeder.session.set_upload_limit(id, rate(UPLOAD_LIMIT)).unwrap();

    let download = TempDir::new().unwrap();
    let mut add = AddTorrent::new(TorrentSource::Metainfo(torrent.clone()), download.path());
    add.peers = vec![seeder.addr()];
    let leecher_added = Instant::now();
    let leecher_id = leecher.add(add);
    leecher.wait_until("some bytes", |s| s.status(leecher_id).unwrap().downloaded_payload > 0);
    let start = Instant::now();
    leecher.wait_until("rate window", |_| start.elapsed() >= UPLOAD_WINDOW);
    let received = leecher.status(leecher_id).downloaded_payload;
    let elapsed = leecher_added.elapsed();
    let allowed = u64::from(UPLOAD_LIMIT) * (elapsed.as_millis() as u64 + 4000) / 1000;
    assert!(received > 0, "the limited seed uploaded nothing");
    assert!(received <= allowed, "32 KiB/s delivered {received} bytes in {elapsed:?} (limit plus credit: {allowed})");

    seeder.session.save_resume_data(id).unwrap();
    let Alert::ResumeDataSaved { data, .. } =
        seeder.wait_for("resume data", |a| matches!(a, Alert::ResumeDataSaved { .. }))
    else {
        unreachable!()
    };
    assert_eq!(bencode::dict_int(data.as_bytes(), b"upload_rate_limit"), Some(-1));
    leecher.remove_all();
    seeder.remove_all();
    let earlier_drops = [std::thread::spawn(move || drop(leecher)), std::thread::spawn(move || drop(seeder))];

    let mut second = Node::new(Config::loopback());
    let mut resumed = Node::new(Config::loopback());
    let mut add = AddTorrent::new(TorrentSource::Resume(data), fixture.save_path());
    assert_eq!(resumed.add(add.clone()), id);
    resumed.wait_until("seeding again", |s| {
        let status = s.status(id).unwrap();
        matches!(status.state, TorrentState::Finished | TorrentState::Seeding)
            && status.progress.verified_selected_bytes() == total
    });

    let second_dir = TempDir::new().unwrap();
    add.source = TorrentSource::Metainfo(torrent);
    add.save_path = second_dir.path().to_owned();
    add.peers = vec![resumed.addr()];
    let second_id = second.add(add);
    second.finish(second_id);
    assert_eq!(sha256_file(&fixture.path_in(second_dir.path(), "a.bin")), Some(fixture.sha256("a.bin")));
    second.remove_all();
    resumed.remove_all();
    drop_all([second, resumed]);
    for drop in earlier_drops {
        drop.join().unwrap();
    }
}

#[test]
fn a_capped_upload_limit_is_one_total_and_does_not_slow_a_download() {
    let limit: u32 = 50_000;
    let mut first = Node::new(Config::loopback());
    let mut second = Node::new(Config::loopback());

    let one = Fixture::new("capped_one", &[("a.bin", 256 * 1024)], 21);
    let two = Fixture::new("capped_two", &[("a.bin", 256 * 1024)], 22);
    let one_torrent = one.torrent(TorrentFormat::V1);
    let two_torrent = two.torrent(TorrentFormat::V1);

    const SIZE: usize = 16 * 1024 * 1024;
    let source = TempDir::new().unwrap();
    let folder = source.path().join("big");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("a.bin"), vec![0u8; SIZE]).unwrap();
    let big = create_torrent(&folder, PieceSize::new(PIECE).unwrap(), TorrentFormat::V1).unwrap();
    let mut big_seeder = Node::new(Config::loopback());
    let mut capped = Node::new(upload(UploadPolicy::Capped(rate(limit).unwrap())));
    capped.seed(&one_torrent, one.save_path());
    capped.seed(&two_torrent, two.save_path());

    let dir_one = TempDir::new().unwrap();
    let mut add = AddTorrent::new(TorrentSource::Metainfo(one_torrent), dir_one.path());
    add.peers = vec![capped.addr()];
    let leechers_added = Instant::now();
    let first_id = first.add(add);

    let dir_two = TempDir::new().unwrap();
    let mut add = AddTorrent::new(TorrentSource::Metainfo(two_torrent), dir_two.path());
    add.peers = vec![capped.addr()];
    let second_id = second.add(add);

    big_seeder.seed(&big, source.path());
    let download = TempDir::new().unwrap();
    let mut add = AddTorrent::new(TorrentSource::Metainfo(big), download.path());
    add.peers = vec![big_seeder.addr()];
    let big_id = capped.add(add);

    capped.wait_until("big download started", |s| s.status(big_id).unwrap().downloaded_payload > 0);
    let download_start = Instant::now();
    capped.wait_for("big download finish", |a| matches!(a, Alert::TorrentFinished { .. }));
    let elapsed = download_start.elapsed();
    assert!(
        elapsed < Duration::from_millis(4000),
        "16 MiB took {elapsed:?} with a 50 KB/s upload cap; counting headers would take over 6 s"
    );
    capped.session.pause(big_id).unwrap();
    capped.wait_for("paused", |a| matches!(a, Alert::TorrentPaused { .. }));
    assert_eq!(fs::metadata(download.path().join("big").join("a.bin")).unwrap().len(), SIZE as u64);
    big_seeder.remove_all();
    let big_seeder_drop = std::thread::spawn(move || drop(big_seeder));

    first.wait_until("both leechers have data", |s| {
        s.status(first_id).unwrap().downloaded_payload > 0 && second.status(second_id).downloaded_payload > 0
    });
    let start = Instant::now();
    first.wait_until("rate window", |_| start.elapsed() >= UPLOAD_WINDOW);
    let received = first.status(first_id).downloaded_payload + second.status(second_id).downloaded_payload;
    let elapsed = leechers_added.elapsed();
    let allowed = u64::from(limit) * (elapsed.as_millis() as u64 + 4000) / 1000;
    assert!(received > 0, "nothing arrived over the capped session");
    assert!(
        received <= allowed,
        "one 50 KB/s limit delivered {received} bytes in {elapsed:?} (limit plus credit: {allowed})"
    );
    first.remove_all();
    second.remove_all();
    capped.remove_all();
    drop_all([first, second, capped]);
    big_seeder_drop.join().unwrap();
}

#[test]
fn seed_only_torrents_request_nothing_without_data_and_serve_peers_that_need_it() {
    let fixture = Fixture::new("seed_only", &[("a.bin", 128 * 1024)], 29);
    let torrent = fixture.torrent(TorrentFormat::V1);
    let total = total_size(&torrent);

    let mut seeder = Node::new(Config::loopback());
    let mut add = AddTorrent::new(TorrentSource::Metainfo(torrent.clone()), fixture.save_path());
    add.seed_only = true;
    let seeder_id = seeder.add(add);
    seeder.wait_until("seed only torrent ready", |s| {
        let status = s.status(seeder_id).unwrap();
        matches!(status.state, TorrentState::Finished | TorrentState::Seeding)
            && status.progress.verified_selected_bytes() == total
    });

    let mut other_seed = Node::new(Config { reconnect_wait: None, ..Config::loopback() });
    let add = AddTorrent::new(TorrentSource::Metainfo(torrent.clone()), fixture.save_path());
    let other_id = other_seed.add(add);
    other_seed.wait_until("the other seed ready", |s| {
        let status = s.status(other_id).unwrap();
        matches!(status.state, TorrentState::Finished | TorrentState::Seeding)
            && status.progress.verified_selected_bytes() == total
    });
    other_seed.session.connect_peer(other_id, seeder.addr()).unwrap();

    let mut hidden = Node::new(Config::loopback());
    let download = TempDir::new().unwrap();
    let mut add = AddTorrent::new(TorrentSource::Metainfo(torrent.clone()), download.path());
    add.seed_only = true;
    add.peers = vec![other_seed.addr()];
    let hidden_id = hidden.add(add);
    seeder.wait_until("the other seed connected", |s| s.status(seeder_id).unwrap().peers == 1);
    hidden.wait_until("hidden connected to the other seed", |s| {
        let status = s.status(hidden_id).unwrap();
        status.peers == 1 && status.progress.verified_selected_bytes() == 0
    });
    hidden.session.save_resume_data(hidden_id).unwrap();
    let Alert::ResumeDataSaved { data, .. } =
        hidden.wait_for("resume data", |a| matches!(a, Alert::ResumeDataSaved { .. }))
    else {
        unreachable!()
    };
    assert_eq!(bencode::dict_int(data.as_bytes(), b"upload_mode"), Some(0));

    let mut leecher = Node::new(Config::loopback());
    let mut add = AddTorrent::new(TorrentSource::Resume(data), download.path());
    add.peers = vec![seeder.addr()];
    assert_eq!(leecher.add(add), hidden_id);

    seeder.wait_until("the other seed dropped", |s| s.status(seeder_id).unwrap().peers == 0);
    let status = hidden.status(hidden_id);
    assert_eq!(status.downloaded_payload, 0);
    assert_eq!(status.all_time_download, 0);
    assert_eq!(status.progress.verified_selected_bytes(), 0);

    leecher.finish(hidden_id);
    assert_eq!(leecher.status(hidden_id).progress.verified_selected_bytes(), total);
    assert_eq!(sha256_file(&fixture.path_in(download.path(), "a.bin")), Some(fixture.sha256("a.bin")));
    hidden.remove_all();
    leecher.remove_all();
    other_seed.remove_all();
    seeder.remove_all();
    drop_all([hidden, leecher, other_seed, seeder]);
}
