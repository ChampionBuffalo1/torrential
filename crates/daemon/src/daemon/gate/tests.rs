use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::time::Duration;

use super::*;

const NOW: i64 = 1_800_000_000;
const PHONE: IpAddr = IpAddr::V4(Ipv4Addr::new(192, 168, 1, 40));

fn gate(exposure: Exposure, accounts: bool) -> Arc<Gate> {
    Arc::new(Gate::open(exposure, accounts).unwrap())
}

#[test]
fn only_the_token_the_engine_wrote_is_local() {
    let gate = gate(Exposure::default(), false);
    let token = gate.local_token();
    assert!(gate.is_local(&token));
    assert!(!gate.is_local(&"0".repeat(64)));
    assert!(!gate.is_local("not a token"));
    assert_ne!(Gate::open(Exposure::default(), false).unwrap().local_token(), token, "new each start");
}

#[test]
fn an_address_that_offers_thirty_tokens_that_open_nothing_gets_none_checked_until_the_minute_ends() {
    let gate = gate(Exposure::default(), false);
    let other: IpAddr = "192.168.1.41".parse().unwrap();
    for _ in 0..30 {
        gate.missed(PHONE, NOW);
    }
    assert!(!gate.spent(PHONE, NOW), "thirty are allowed");
    gate.missed(PHONE, NOW);
    assert!(gate.spent(PHONE, NOW));
    assert!(!gate.spent(other, NOW), "another address");
    assert!(!gate.spent(PHONE, NOW - NOW.rem_euclid(60) + 60), "the next minute");
}

#[tokio::test]
async fn the_engine_listens_on_the_network_once_an_account_exists_while_a_tv_plays_a_cast_and_always_on_a_server() {
    let before = gate(Exposure::default(), false);
    let reach = before.reach();
    assert_eq!(*reach.borrow(), Reach::Loopback);
    let grant = before.grant(TorrentId::from_bytes([7; 20]), 0, "Sintel.mkv").unwrap();
    assert_eq!(*reach.borrow(), Reach::Network, "a cast");
    drop(grant);
    assert_eq!(*reach.borrow(), Reach::Loopback, "the cast ended");
    let _probing = before.lend(TorrentId::from_bytes([7; 20]), 0, "Sintel.mkv").unwrap();
    assert_eq!(*reach.borrow(), Reach::Loopback, "ffmpeg reading a video");
    before.set_up();
    assert_eq!(*reach.borrow(), Reach::Network, "the first account");

    assert_eq!(*gate(Exposure::default(), true).reach().borrow(), Reach::Network);
    let server = Exposure { server: true, ..Exposure::default() };
    assert_eq!(*gate(server, false).reach().borrow(), Reach::Network);
}

#[tokio::test]
async fn a_grant_serves_its_one_path_until_it_is_dropped() {
    let gate = gate(Exposure::default(), false);
    let film = TorrentId::from_bytes([7; 20]);
    let grant = gate.grant(film, 2, "Big Buck Bunny.mp4").unwrap();
    let path = grant.path().to_string();
    let token = path.strip_prefix("/cast/").unwrap().split('/').next().unwrap().to_string();
    assert_eq!(path, format!("/cast/{token}/Big%20Buck%20Bunny.mp4"));
    let granted = gate.granted(&path).unwrap();
    assert_eq!((granted.id, granted.index), (film, 2));
    for other in [
        format!("/cast/{token}/other.mp4"),
        format!("/cast/{token}/"),
        format!("/cast/{token}"),
        format!("/cast/{token}/Big%20Buck%20Bunny.mp4/"),
        format!("/cast/{token}/../Big%20Buck%20Bunny.mp4"),
        format!("/cast/{}/Big%20Buck%20Bunny.mp4", token.to_uppercase()),
        format!("/cast/{}{}/Big%20Buck%20Bunny.mp4", &token[..63], if token.ends_with('0') { '1' } else { '0' }),
        format!("/{}/2/Big%20Buck%20Bunny.mp4", film.to_hex()),
    ] {
        assert_eq!(gate.granted(&other), None, "{other}");
    }
    let waiting = tokio::spawn({
        let gate = gate.clone();
        async move { gate.dropped(&granted).await }
    });
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(!waiting.is_finished(), "a live grant keeps its requests");
    drop(grant);
    tokio::time::timeout(Duration::from_secs(1), waiting).await.expect("dropping ends the cast's requests").unwrap();
    assert_eq!(gate.granted(&path), None);
}
