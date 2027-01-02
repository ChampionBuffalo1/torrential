//! The web app's side of the engine's HTTP server: its pages, its API, and what it asks ffmpeg for.
// Some helpers serve only the tests that run shell scripts, which run only on Unix.
#![cfg_attr(windows, allow(dead_code, unused_imports))]

use std::collections::BTreeMap;
use std::net::Ipv4Addr;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
#[cfg(unix)]
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use torrential_core::catalog::CatalogPage;
use torrential_core::{
    ArtKind, Display, Error, Language, Playback, Preferences, Screen, Target, TitleCard, TitleDetails, TitleId,
    VideoRef,
};
use torrential_search::catalog::{BrowseRequest, Picture};
use url::Url;

use super::super::BoxFuture;
use super::super::admission::GIB;
use super::super::downloads::MATROSKA_END;
use super::super::fake;
use super::super::media::hls::ffmpeg_output;
use super::super::search_port::SearchPort;
use super::super::titles::catalog_port::{self, CatalogPort};
use super::{Harness, MIB, Outside, magnet, prefix, titles, torrent, written};
use crate::ffmpeg::fetch::{Build, Fetch, Packing};
use crate::ffmpeg::{INSTALL, Tools};

/// Where a signed-in browser in a test runs.
enum On {
    /// This Mac, over loopback.
    Mac,
    /// A phone or TV, which reaches the engine by this machine's address on the home network.
    Device { ip: Ipv4Addr },
}

impl On {
    /// A phone or TV, once the engine listens on the home network.
    async fn device(h: &Harness) -> Self {
        let ip = super::accounts::lan();
        h.running.ctx.gate.set_up();
        super::accounts::listening(h, ip, true).await;
        Self::Device { ip }
    }

    /// The address the browser reaches the engine by.
    fn ip(&self) -> Ipv4Addr {
        match self {
            Self::Mac => Ipv4Addr::LOCALHOST,
            Self::Device { ip } => *ip,
        }
    }
}

/// One HTTP/1.1 connection from a browser, or from curl, with the cookie it sends, if any.
struct Page(BufReader<TcpStream>, Option<String>);

impl Page {
    async fn open(h: &Harness) -> Self {
        Self::to(h, Ipv4Addr::LOCALHOST).await
    }

    /// A connection from a signed-in browser to the engine at `ip`.
    async fn to(h: &Harness, ip: Ipv4Addr) -> Self {
        Self(BufReader::new(TcpStream::connect((ip, h.running.ctx.http_port)).await.unwrap()), Some(super::cookie()))
    }

    /// A connection to the engine at `ip` from a browser that is not signed in.
    async fn stranger(h: &Harness, ip: Ipv4Addr) -> Self {
        Self(Page::to(h, ip).await.0, None)
    }

    /// Sends a request that names the address the page connected to, as a browser does.
    async fn send(&mut self, method: &str, path: &str, headers: &[&str], body: &str) {
        let host = self.0.get_ref().peer_addr().unwrap();
        let mut request = format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\n");
        for header in headers.iter().copied().chain(self.1.as_deref()) {
            request.push_str(&format!("{header}\r\n"));
        }
        if !body.is_empty() {
            request.push_str(&format!("Content-Length: {}\r\n", body.len()));
        }
        request.push_str("\r\n");
        request.push_str(body);
        self.0.get_mut().write_all(request.as_bytes()).await.unwrap();
    }

    /// The status and the headers, lowercased, sorted, and one per line.
    async fn head(&mut self) -> (u16, String) {
        let mut line = String::new();
        self.0.read_line(&mut line).await.unwrap();
        let status = line.split(' ').nth(1).unwrap_or_else(|| panic!("no status in {line:?}")).parse().unwrap();
        let mut headers = Vec::new();
        loop {
            line.clear();
            self.0.read_line(&mut line).await.unwrap();
            let Some((name, value)) = line.trim_end().split_once(": ") else { break };
            headers.push(format!("{}: {value}\n", name.to_ascii_lowercase()));
        }
        headers.sort();
        (status, headers.concat())
    }

    /// The next chunk of a streamed answer, or `None` at its end.
    async fn chunk(&mut self) -> Option<Vec<u8>> {
        let mut size = String::new();
        self.0.read_line(&mut size).await.unwrap();
        let size = usize::from_str_radix(size.trim(), 16).unwrap_or_else(|_| panic!("the answer was cut short"));
        let mut chunk = vec![0; size + 2];
        self.0.read_exact(&mut chunk).await.unwrap();
        chunk.truncate(size);
        (size > 0).then_some(chunk)
    }

    async fn event(&mut self) -> Value {
        let chunk = tokio::time::timeout(Duration::from_secs(10), self.chunk()).await.expect("an event arrives");
        let chunk = String::from_utf8(chunk.expect("the stream stays open")).unwrap();
        let event = chunk.strip_prefix("data: ").and_then(|c| c.strip_suffix("\n\n")).expect("one event a chunk");
        serde_json::from_str(event).unwrap()
    }

    async fn body(&mut self, headers: &str) -> Vec<u8> {
        let mut body = Vec::new();
        match headers.lines().find_map(|h| h.strip_prefix("content-length: ")) {
            Some(length) => {
                body.resize(length.parse().unwrap(), 0);
                self.0.read_exact(&mut body).await.unwrap();
            }
            None => {
                while let Some(chunk) = self.chunk().await {
                    body.extend(chunk);
                }
            }
        }
        body
    }
}

/// One request on its own connection: the status, the headers, and the whole body.
async fn fetch(h: &Harness, method: &str, path: &str, headers: &[&str], body: &str) -> (u16, String, Vec<u8>) {
    exchange(Page::open(h).await, method, path, headers, body).await
}

/// `fetch`, from a browser `on` this Mac or another device.
async fn fetch_on(
    h: &Harness,
    on: &On,
    method: &str,
    path: &str,
    headers: &[&str],
    body: &str,
) -> (u16, String, Vec<u8>) {
    exchange(Page::to(h, on.ip()).await, method, path, headers, body).await
}

async fn exchange(mut page: Page, method: &str, path: &str, headers: &[&str], body: &str) -> (u16, String, Vec<u8>) {
    page.send(method, path, headers, body).await;
    let (status, headers) = page.head().await;
    let body = if method == "HEAD" || status == 204 { Vec::new() } else { page.body(&headers).await };
    (status, headers, body)
}

pub(super) async fn get(h: &Harness, path: &str) -> (u16, Value) {
    let (status, _, body) = fetch(h, "GET", path, &[], "").await;
    (status, serde_json::from_slice(&body).unwrap_or_else(|_| panic!("not JSON: {}", String::from_utf8_lossy(&body))))
}

pub(super) async fn post(h: &Harness, path: &str, body: Value) -> (u16, Value) {
    let (status, _, body) = fetch(h, "POST", path, &["Content-Type: application/json"], &body.to_string()).await;
    (status, serde_json::from_slice(&body).unwrap_or_else(|_| panic!("not JSON: {}", String::from_utf8_lossy(&body))))
}

/// A search as the web app sends it.
async fn search(h: &Harness, query: Value) -> (u16, String, Vec<u8>) {
    fetch(h, "POST", "/api/search", &["Content-Type: application/json"], &query.to_string()).await
}

/// The error an answer carries, as its status, code, and message.
fn error((status, body): &(u16, Value)) -> (u16, &str, &str) {
    (*status, body["error"]["code"].as_str().unwrap_or_default(), body["error"]["message"].as_str().unwrap_or_default())
}

pub(super) fn magnet_link(torrent: &fake::TorrentFile) -> String {
    let Target::Magnet(link) = magnet(torrent) else { unreachable!() };
    link
}

#[tokio::test(flavor = "multi_thread")]
async fn the_app_answers_for_its_pages_and_not_for_missing_scripts() {
    let h = Harness::new();
    let (status, headers, page) = fetch(&h, "GET", "/", &[], "").await;
    assert_eq!(status, 200);
    assert!(headers.contains("content-type: text/html; charset=utf-8\n"), "{headers}");
    assert!(headers.contains("cache-control: no-cache\n"), "{headers}");
    assert!(page.starts_with(b"<!doctype html>"), "{}", String::from_utf8_lossy(&page));
    assert_eq!(fetch(&h, "GET", "/watch/9b5212?file=2", &[], "").await.2, page);
    let torrent_url = "/watch/https%3A%2F%2Farchive.org%2Fdownload%2FSintel%2FSintel_archive.torrent";
    assert_eq!(fetch(&h, "GET", torrent_url, &[], "").await.2, page);
    assert_eq!(fetch(&h, "GET", "/downloads", &[], "").await.2, page);
    let (status, headers, body) = fetch(&h, "HEAD", "/", &[], "").await;
    assert_eq!((status, body.len()), (200, 0));
    assert!(headers.contains(&format!("content-length: {}\n", page.len())), "{headers}");
    assert_eq!(fetch(&h, "GET", "/assets/index-gone.js", &[], "").await.0, 404);
    assert_eq!(fetch(&h, "GET", "/assets/x.js", &[], "").await.0, 404);
    assert_eq!(fetch(&h, "POST", "/", &["Content-Type: application/json"], "{}").await.0, 405);
}

#[tokio::test(flavor = "multi_thread")]
async fn chat_agents_get_link_previews_and_other_strangers_still_sign_in() {
    let h = Harness::new();
    let bot = "User-Agent: Mozilla/5.0 (compatible; Discordbot/2.0; +https://discordapp.com)";
    let browser =
        "User-Agent: Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0 Safari/537.36";
    let (status, headers, body) =
        exchange(Page::stranger(&h, Ipv4Addr::LOCALHOST).await, "GET", "/play/tt9999901:1:6", &[bot], "").await;
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));
    assert!(headers.contains("content-type: text/html; charset=utf-8\n"), "{headers}");
    let page = String::from_utf8(body).unwrap();
    assert!(page.contains(r#"<meta property="og:title" content="Harbor Lights · S1E6">"#), "{page}");

    let (status, headers, _) =
        exchange(Page::stranger(&h, Ipv4Addr::LOCALHOST).await, "GET", "/play/tt9999901:1:6", &[browser], "").await;
    assert_eq!(status, 303);
    assert!(headers.contains("location: /login?next=%2Fplay%2Ftt9999901%3A1%3A6\n"), "{headers}");

    let (status, _, _) = exchange(Page::stranger(&h, Ipv4Addr::LOCALHOST).await, "GET", "/?q=dune", &[bot], "").await;
    assert_eq!(status, 303);
}

#[tokio::test(flavor = "multi_thread")]
async fn other_websites_cannot_use_the_engine_through_the_browser() {
    let h = Harness::new();
    let port = h.running.ctx.http_port;
    let status = |headers: Vec<String>| {
        let h = &h;
        async move {
            let headers: Vec<&str> = headers.iter().map(String::as_str).collect();
            fetch(h, "GET", "/api/jobs", &headers, "").await.0
        }
    };
    assert_eq!(status(vec![]).await, 200, "curl, or an agent");
    assert_eq!(status(vec!["Sec-Fetch-Site: same-origin".into()]).await, 200);
    assert_eq!(status(vec![format!("Origin: http://localhost:{port}")]).await, 200);
    assert_eq!(status(vec!["Sec-Fetch-Site: cross-site".into()]).await, 403);
    assert_eq!(status(vec!["Origin: https://example.org".into()]).await, 403);
    assert_eq!(status(vec![format!("Origin: http://127.0.0.1:{}", port.wrapping_add(1))]).await, 403);
    assert_eq!(fetch(&h, "GET", "/", &["Sec-Fetch-Site: cross-site"], "").await.0, 403);
    // A link to the web app opened from another app or website.
    let link = ["Sec-Fetch-Site: cross-site", "Sec-Fetch-Mode: navigate", "Sec-Fetch-Dest: document"];
    assert_eq!(fetch(&h, "GET", "/", &link, "").await.0, 200);
    assert_eq!(fetch(&h, "GET", "/api/jobs", &link, "").await.0, 403);
    assert_eq!(fetch(&h, "GET", "/engine", &link, "").await.0, 403);
    assert_eq!(fetch(&h, "GET", &format!("/{}/0/x.mp4", "ab".repeat(20)), &link, "").await.0, 403);
    let framed = ["Sec-Fetch-Site: cross-site", "Sec-Fetch-Mode: navigate", "Sec-Fetch-Dest: iframe"];
    assert_eq!(fetch(&h, "GET", "/", &framed, "").await.0, 403);

    let body = json!({ "refs": ["9b5212"] }).to_string();
    // A form on another website can send a POST, but not one typed as JSON.
    assert_eq!(fetch(&h, "POST", "/api/remove", &["Content-Type: text/plain"], &body).await.0, 415);
    assert_eq!(fetch(&h, "POST", "/api/remove", &[], &body).await.0, 415);
    assert_eq!(fetch(&h, "PUT", "/api/remove", &["Content-Type: application/json"], &body).await.0, 405);
    let long = json!({ "refs": ["a".repeat(70_000)] }).to_string();
    assert_eq!(fetch(&h, "POST", "/api/remove", &["Content-Type: application/json"], &long).await.0, 413);
    assert_eq!(error(&post(&h, "/api/remove", json!({ "refs": [] })).await), (400, "usage", "refs names no download"));
    assert_eq!(error(&get(&h, "/api/nothing").await), (404, "not_found", "the engine has no GET /api/nothing"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_get_starts_no_work_since_a_browser_without_fetch_metadata_sends_one_from_any_website() {
    let h = Harness::new();
    let iso = torrent(63, "debian.iso", &[("debian.iso", GIB)]);
    let url = "https://cdimage.example/debian.iso.torrent";
    h.search.serve_torrent(url, iso.bytes());
    let fetched = "ref=https%3A%2F%2Fcdimage.example%2Fdebian.iso.torrent";
    for route in [
        format!("files?{fetched}"),
        format!("play?{fetched}"),
        format!("get?{fetched}"),
        "title/play?video=tt0063350".into(),
        "pause?refs=all".into(),
        "resume?refs=all".into(),
        "remove?refs=all".into(),
        "watched?video=tt0063350&position=60&duration=5760".into(),
        "library?title=tt0063350&saved=true".into(),
        "login?username=ada&password=x".into(),
        "logout".into(),
        "password?current=x&new=y".into(),
    ] {
        let name = route.split('?').next().unwrap();
        let refused = get(&h, &format!("/api/{route}")).await;
        let expected = format!("the engine has no GET /api/{name}");
        assert_eq!(error(&refused), (404, "not_found", expected.as_str()), "{route}");
    }
    let (status, listing) = post(&h, "/api/files", json!({ "ref": url })).await;
    assert_eq!((status, &listing["files"][0]["path"]), (200, &json!("debian.iso")));
    assert_eq!(get(&h, "/api/jobs").await.1, json!({ "jobs": [] }));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_link_pasted_in_the_web_app_may_lead_only_to_the_public_internet() {
    use torrential_core::protocol::{Request, Response};

    let film = torrent(65, "film", &[("film.mp4", GIB)]);
    let listed = "http://prowlarr.example:9696/1/download?file=film";
    let row = torrential_core::Release {
        id: torrential_core::ReleaseId::Locator(torrential_core::LocatorId::from_bytes([0xcd; 20])),
        name: "film".into(),
        magnet: None,
        torrent_url: Some(listed.into()),
        ..fake::isos().remove(0)
    };
    let h = Harness::with_catalog(vec![row]);
    let pasted = "https://tracker.example/film.torrent";
    for url in [listed, pasted] {
        h.search.serve_torrent(url, film.bytes());
    }
    assert_eq!(search(&h, json!({ "q": "film" })).await.0, 200);

    assert_eq!(post(&h, "/api/files", json!({ "ref": "ucdcd" })).await.0, 200);
    assert_eq!(h.search.public_fetched(), Vec::<String>::new(), "an indexer's link may be on the home network");
    for route in ["files", "get", "play"] {
        let (status, body) = post(&h, &format!("/api/{route}"), json!({ "ref": pasted })).await;
        assert_eq!(status, 200, "{route}: {body}");
    }
    assert_eq!(h.search.public_fetched(), [pasted; 3]);
    let target = Target::TorrentUrl(pasted.into());
    assert!(matches!(h.ask(Request::Files { target, timeout_ms: 1_000 }).await, Response::Files { .. }));
    assert_eq!(h.search.public_fetched(), [pasted; 3], "this user's torrential may open a local link");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_download_from_the_web_app_is_a_play_of_only_the_videos_and_their_subtitles() {
    let h = Harness::new();
    let files = [("film.mkv", GIB), ("film.srt", MIB), ("film.nfo", MIB), ("setup.exe", MIB), ("cover.jpg", MIB)];
    let pack = torrent(64, "film", &files);
    let url = "https://tracker.example/film.torrent";
    h.search.serve_torrent(url, pack.bytes());
    let (status, got) = post(&h, "/api/get", json!({ "ref": url })).await;
    assert_eq!((status, &got["job"]["place"]), (200, &json!("plays")), "{got}");
    let (_, listing) = post(&h, "/api/files", json!({ "ref": got["job"]["id"] })).await;
    let selected: Vec<(&str, bool)> = listing["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| (f["path"].as_str().unwrap(), f["selected"] == true))
        .collect();
    assert_eq!(
        selected,
        [("film.mkv", true), ("film.srt", true), ("film.nfo", false), ("setup.exe", false), ("cover.jpg", false)]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_search_sends_a_line_each_time_a_source_answers() {
    let listed = |hex: &str, name: &str, source: &str| torrential_core::Release {
        id: torrential_core::ReleaseId::Torrent(hex.repeat(20).parse().unwrap()),
        name: name.into(),
        sources: vec![source.into()],
        ..fake::isos().remove(0)
    };
    let catalog = vec![listed("aa", "dead \u{1b}[31mred", "slow"), listed("bb", "dead fast", "quick")];
    let script = vec![fake::Source::answers("quick", 0), fake::Source::answers("slow", 60)];
    let h = Harness::with_search(fake::Search::scripted(catalog, script, Default::default()));
    let (status, headers, body) = search(&h, json!({ "q": "dead", "limit": 5 })).await;
    assert_eq!(status, 200);
    assert!(headers.contains("content-type: application/x-ndjson\n"), "{headers}");
    let lines: Vec<String> = String::from_utf8(body)
        .unwrap()
        .lines()
        .map(|line| {
            let message: Value = serde_json::from_str(line).unwrap();
            let names: Vec<&str> =
                message["result"]["releases"].as_array().unwrap().iter().map(|r| r["name"].as_str().unwrap()).collect();
            format!("{} {names:?} pending {}", message["type"].as_str().unwrap(), message["pending"])
        })
        .collect();
    assert_eq!(lines, [r#"update ["dead fast"] pending ["slow"]"#, r#"done ["dead red", "dead fast"] pending null"#,]);
    assert_eq!(
        error(&post(&h, "/api/search", json!({ "q": " " })).await),
        (400, "usage", "the search has no words: q is empty")
    );
    assert_eq!(
        error(&post(&h, "/api/search", json!({ "q": "dead", "category": "films" })).await),
        (400, "usage", "films is not a category")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_search_takes_a_json_post_so_another_website_cannot_start_one() {
    let source = fake::Search::new(fake::isos());
    let h = Harness::with_search(source.clone());
    assert_eq!(
        error(&get(&h, "/api/search?q=debian&fresh=1").await),
        (404, "not_found", "the engine has no GET /api/search")
    );
    let form = fetch(&h, "POST", "/api/search", &["Content-Type: text/plain"], r#"{"q":"debian"}"#).await;
    assert_eq!((form.0, source.searches()), (415, 0), "a page that navigates here or posts a form searches nothing");
    let (status, _, body) = search(&h, json!({ "q": "debian", "fresh": true })).await;
    assert_eq!((status, &lines(&body).pop().unwrap()["type"], source.searches()), (200, &json!("done"), 1));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_player_reports_its_stream_errors_to_the_log_20_a_minute() {
    let h = Harness::new();
    let report =
        |play: &str| json!({ "play": play, "message": "fatal mediaError fragParsingError: no moof, segment 41" });
    for n in 0..21 {
        let (status, _, body) =
            fetch(&h, "POST", "/api/player/report", &FETCH, &report("3f9a01c2d4e5b6a7").to_string()).await;
        assert_eq!((status, body.len()), (204, 0), "report {n}");
    }
    let late = h.running.ctx.web.reports.line("3f9a01c2d4e5b6a7", "late", Instant::now()).unwrap();
    assert_eq!(late, None, "past 20 lines and the note that the rest are dropped, a report writes nothing");

    assert_eq!(
        error(&post(&h, "/api/player/report", report("not a play")).await),
        (400, "usage", "not a play is not a play ID")
    );
    assert_eq!(error(&post(&h, "/api/player/report", json!({ "play": "3f9a01c2d4e5b6a7" })).await).0, 400);
    let body = report("3f9a01c2").to_string();
    let form = fetch(&h, "POST", "/api/player/report", &["Content-Type: text/plain"], &body).await;
    assert_eq!(form.0, 415, "a form another website can send is refused");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_download_started_unlisted_stays_off_the_list_until_asked_for_in_the_open() {
    let h = Harness::new();
    let film = torrent(65, "film", &[("Film.mkv", GIB)]);
    h.swarm.publish(film.clone());
    let (status, playing) = post(&h, "/api/play", json!({ "ref": magnet_link(&film), "unlisted": true })).await;
    assert_eq!((status, &playing["job"]["unlisted"]), (200, &json!(true)), "{playing}");
    let (_, again) = post(&h, "/api/get", json!({ "ref": prefix(&film), "unlisted": true })).await;
    assert_eq!(again["job"]["unlisted"], json!(true), "{again}");
    assert_eq!(get(&h, "/api/jobs").await.1["jobs"][0]["unlisted"], json!(true));

    let (_, listed) = post(&h, "/api/play", json!({ "ref": prefix(&film) })).await;
    assert_eq!(listed["job"].get("unlisted"), None, "{listed}");
    let (_, still) = post(&h, "/api/get", json!({ "ref": prefix(&film), "unlisted": true })).await;
    assert_eq!(still["job"].get("unlisted"), None, "a listed download stays listed");
}

#[tokio::test(flavor = "multi_thread")]
async fn ending_incognito_deletes_only_what_that_session_started() {
    let h = Harness::new();
    let films = [(70, "mine"), (71, "theirs"), (72, "shared"), (73, "open")].map(|(n, name)| {
        let film = torrent(n, name, &[(&format!("{name}.mkv"), GIB)]);
        h.swarm.publish(film.clone());
        magnet_link(&film)
    });
    let [mine, theirs, shared, open] = &films;
    let play = |link: &str, session: Option<&str>| post(&h, "/api/play", json!({ "ref": link, "incognito": session }));
    let (status, playing) = play(mine, Some("a")).await;
    assert_eq!((status, &playing["job"]["unlisted"]), (200, &json!(true)), "incognito keeps it off the list");
    let mine = playing["job"]["id"].clone();
    play(theirs, Some("b")).await;
    play(shared, Some("a")).await;
    play(shared, Some("b")).await;
    play(open, None).await;
    play(open, Some("a")).await;

    let (status, ended) = post(&h, "/api/incognito/end", json!({ "session": "a" })).await;
    let gone: Vec<&Value> = ended["changes"].as_array().unwrap().iter().map(|change| &change["id"]).collect();
    assert_eq!((status, gone), (200, vec![&mine]), "{ended}");
    let (_, jobs) = get(&h, "/api/jobs").await;
    let mut left: Vec<&str> =
        jobs["jobs"].as_array().unwrap().iter().map(|job| job["name"].as_str().unwrap()).collect();
    left.sort();
    assert_eq!(left, ["open", "shared", "theirs"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn play_picks_the_video_and_its_subtitles_and_says_where_they_are() {
    let h = Harness::new();
    let film =
        torrent(60, "film", &[("Film.mkv", 3 * GIB), ("Film.en.srt", 40_000), ("extras.mkv", GIB), ("notes.txt", 10)]);
    h.swarm.publish(film.clone());
    let id = film.info_hash.id().to_hex();
    let (status, playing) = post(&h, "/api/play", json!({ "ref": magnet_link(&film) })).await;
    assert_eq!(status, 200, "{playing}");
    let selected = |playing: &Value| -> Vec<bool> {
        playing["files"].as_array().unwrap().iter().map(|f| f["selected"].as_bool().unwrap()).collect()
    };
    assert_eq!(
        json!([playing["id"], playing["name"], playing["total_size"], playing["job"]["id"], playing["job"]["name"]]),
        json!([id, "film", 4 * GIB + 40_010, id, "film"])
    );
    assert_eq!(
        playing["video"],
        json!({ "index": 0, "path": "Film.mkv", "size": 3 * GIB, "url": format!("/{id}/0/Film.mkv"), "offset": 0 })
    );
    assert_eq!(
        playing["subtitles"],
        json!([{ "index": 1, "path": "Film.en.srt", "size": 40_000, "url": format!("/{id}/1/Film.en.srt"), "offset": 3 * GIB }])
    );
    assert_eq!(selected(&playing), [true, true, false, false]);

    let (_, chosen) = post(&h, "/api/play", json!({ "ref": prefix(&film), "file": 2 })).await;
    assert_eq!(json!([chosen["video"]["index"], chosen["video"]["offset"]]), json!([2, 3 * GIB + 40_000]));
    assert_eq!(selected(&chosen), [true, true, true, false]);
    assert_eq!(h.status().await.len(), 1, "both plays are one download");
    let tail = MATROSKA_END;
    let wanted = [(0, 3 * GIB - tail, tail), (2, GIB - tail, tail)];
    let deadline = Instant::now() + Duration::from_secs(10);
    while h.swarm.wanted(film.info_hash.id()).len() < 2 && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(h.swarm.wanted(film.info_hash.id()), wanted, "each play fetches the end of its video first");

    let papers = torrent(61, "papers", &[("a.pdf", 1000), ("b.pdf", 1000)]);
    h.swarm.publish(papers.clone());
    let file = h.dir.path().join("film.torrent").display().to_string();
    let refused = [
        post(&h, "/api/play", json!({ "ref": prefix(&film), "file": 9 })).await,
        post(&h, "/api/play", json!({ "ref": magnet_link(&papers) })).await,
        post(&h, "/api/play", json!({ "ref": "c0ffee" })).await,
        post(&h, "/api/play", json!({ "ref": file })).await,
        post(&h, "/api/play", json!({ "file": 1 })).await,
    ];
    let refused: Vec<(u16, &str)> = refused.iter().map(error).map(|(status, code, _)| (status, code)).collect();
    assert_eq!(
        refused,
        [(400, "usage"), (404, "no_selection"), (404, "not_found"), (404, "invalid_ref"), (400, "usage")]
    );
    assert_eq!(h.status().await.len(), 1, "a torrent with nothing to play starts no download");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_page_follows_and_changes_downloads() {
    let h = Harness::new();
    assert_eq!(get(&h, "/api/jobs").await, (200, json!({ "jobs": [] })));
    let mut events = Page::open(&h).await;
    events.send("GET", "/api/events", &[], "").await;
    let (status, headers) = events.head().await;
    assert_eq!(status, 200);
    assert!(headers.contains("content-type: text/event-stream\n"), "{headers}");
    assert_eq!(events.event().await, json!({ "event": "snapshot", "jobs": [] }));

    let film = torrent(62, "film", &[("film.mkv", GIB), ("film.srt", 40_000)]);
    h.swarm.publish(film.clone());
    let id = film.info_hash.id().to_hex();
    post(&h, "/api/play", json!({ "ref": magnet_link(&film) })).await;
    let event = events.event().await;
    assert_eq!(json!([event["event"], event["job"]["id"]]), json!(["job", id]));
    let (_, listing) = post(&h, "/api/files", json!({ "ref": prefix(&film) })).await;
    assert_eq!(
        json!([listing["id"], listing["files"][1]["path"], listing["files"][1]["selected"]]),
        json!([id, "film.srt", true])
    );
    assert_eq!(get(&h, "/api/jobs").await.1["jobs"][0]["id"], json!(id));

    let change = |body: (u16, Value)| json!([body.0, body.1["changes"][0]["id"], body.1["changes"][0]["result"]]);
    let refs = json!({ "refs": [prefix(&film)] });
    assert_eq!(change(post(&h, "/api/pause", refs.clone()).await), json!([200, id, "paused"]));
    assert_eq!(change(post(&h, "/api/resume", refs.clone()).await), json!([200, id, "resumed"]));
    assert_eq!(change(post(&h, "/api/remove", refs.clone()).await), json!([200, id, "removed"]));
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let event = events.event().await;
        if event == json!({ "event": "removed", "id": id }) {
            break;
        }
        assert!(Instant::now() < deadline, "the page never heard the download was removed");
    }
    assert_eq!(error(&post(&h, "/api/pause", refs).await).0, 404);
}

#[tokio::test(flavor = "multi_thread")]
async fn without_ffmpeg_a_file_goes_by_its_name_and_its_header() {
    let h = Harness::new();
    h.swarm.set_rate(100 * GIB);
    let clip = include_bytes!("../../../tests/fixtures/media/faststart.mp4");
    let film = torrent(63, "film", &[("film.mp4", clip.len() as u64), ("film.mkv", 5_000)]);
    h.swarm.publish(film.clone());
    let id = film.info_hash.id().to_hex();
    post(&h, "/api/play", json!({ "ref": magnet_link(&film), "file": 0 })).await;
    std::fs::create_dir_all(h.play_folder(&film).join("film")).unwrap();
    std::fs::write(h.play_folder(&film).join("film/film.mp4"), clip).unwrap();
    written(&h.play_folder(&film).join("film/film.mkv"), 5_000);
    post(&h, "/api/play", json!({ "ref": prefix(&film), "file": 1 })).await;
    let (status, media) = get(&h, &format!("/api/media?id={id}&file=0")).await;
    assert_eq!(status, 200, "{media}");
    assert_eq!(
        media,
        json!({
            "duration": 7.0, "container": "mp4", "video": null, "audio": [], "subtitles": [],
            "direct": "video/mp4", "ffmpeg": "missing", "chapters": [],
        })
    );
    let (_, media) = get(&h, &format!("/api/media?id={id}&file=1")).await;
    assert_eq!(json!([media["duration"], media["container"], media["direct"]]), json!([null, "matroska", null]));

    let needs_ffmpeg = [
        get(&h, &format!("/api/stream/{id}/0/copy/{PLAY}/index.m3u8")).await,
        get(&h, &format!("/api/subtitles?id={id}&file=0&stream=2&t=0")).await,
    ];
    for answer in &needs_ffmpeg {
        assert_eq!(error(answer), (404, "not_found", "ffmpeg is not installed, and this needs it"));
    }
    let fetch = post(&h, "/api/ffmpeg", json!({})).await;
    assert_eq!(error(&fetch), (404, "not_found", "ffmpeg is not installed, and this needs it"));
    let not_playing = [
        get(&h, &format!("/api/media?id={id}&file=7")).await,
        get(&h, &format!("/api/media?id={}&file=0", "ab".repeat(20))).await,
        get(&h, "/api/media?id=film&file=0").await,
        get(&h, &format!("/api/media?id={id}")).await,
    ];
    let codes: Vec<(u16, &str)> = not_playing.iter().map(error).map(|(status, code, _)| (status, code)).collect();
    assert_eq!(codes, [(404, "not_found"), (404, "not_found"), (404, "invalid_ref"), (400, "usage")]);
}

/// Programs that stand in for ffmpeg and ffprobe. The stand-in ffprobe prints `probe`, and each
/// appends its arguments to `calls`. They are shell scripts, so they run only on Unix.
#[cfg(unix)]
struct StandIns {
    dir: PathBuf,
}

#[cfg(unix)]
impl StandIns {
    fn install(h: &Harness, probe: &str, ffmpeg: &str) -> Self {
        let dir = h.dir.path().join("tools");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("probe.json"), probe).unwrap();
        let script = |name: &str, body: &str| {
            let path = dir.join(name);
            let calls = dir.join("calls").display().to_string();
            std::fs::write(&path, format!("#!/bin/sh\necho \"{name} $*\" >> '{calls}'\n{body}\n")).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            path
        };
        let tools = Tools {
            ffprobe: Some(script("ffprobe", &format!("cat '{}'", dir.join("probe.json").display()))),
            ffmpeg: Some(script("ffmpeg", ffmpeg)),
        };
        *h.outside.tools.lock().unwrap() = tools;
        Self { dir }
    }

    /// Each call, with the token of the grant it read the file through left out.
    fn calls(&self) -> Vec<String> {
        let calls = std::fs::read_to_string(self.dir.join("calls")).unwrap_or_default();
        calls
            .lines()
            .map(|call| match call.split_once("/cast/") {
                Some((head, tail)) => format!("{head}/cast/[grant]{}", &tail[tail.find('/').unwrap()..]),
                None => call.to_string(),
            })
            .collect()
    }
}

/// The ID a player gives its play of a file.
const PLAY: &str = "play-0001";

/// The HLS of file 0 of download `id` with its picture encoded, and `part` of it. A test file is no
/// real video, so the engine could not copy its picture anyway.
fn hls(id: &str, play: &str, part: &str) -> String {
    format!("/api/stream/{id}/0/h264/{play}/{part}")
}

/// Bytes of media in each segment the ffmpeg stand-in writes.
#[cfg(unix)]
const SEGMENT_BYTES: usize = 4000;

/// Where `FILM`'s segments start with its picture encoded: every 4 seconds of its 5400.
#[cfg(unix)]
fn every_four() -> Vec<f64> {
    (0..1350).map(|n| f64::from(n) * 4.0).collect()
}

/// The body of an ffmpeg stand-in that writes `FILM`'s picture or audio track to its pipe as ffmpeg
/// does, from the start whatever it is asked: the engine drops what comes before the segment it
/// wants. `before` and `after` go around the `cat` that writes it.
#[cfg(unix)]
fn writes_hls(h: &Harness, before: &str, after: &str) -> String {
    let dir = h.dir.path().join("tools");
    std::fs::create_dir_all(&dir).unwrap();
    for (name, entry) in [("video", b"avc1"), ("audio", b"mp4a")] {
        let written = ffmpeg_output(entry, &every_four(), 5400.0, SEGMENT_BYTES);
        std::fs::write(dir.join(format!("{name}.mp4")), written).unwrap();
    }
    let dir = dir.display();
    format!(
        r#"case "$*" in *-movflags*)
  case "$*" in *" -an "*) f=video;; *) f=audio;; esac
  {before}cat "{dir}/$f.mp4"{after};;
esac"#
    )
}

const FILM: &str = r#"{"streams":[
    {"index":0,"codec_name":"hevc","profile":"Main 10","codec_type":"video","width":1920,"height":1080,
     "pix_fmt":"yuv420p10le","level":120,"avg_frame_rate":"24/1"},
    {"index":1,"codec_name":"eac3","codec_type":"audio","channels":6,"disposition":{"default":1}},
    {"index":2,"codec_name":"aac","codec_type":"audio","channels":2,"extradata_size":5},
    {"index":3,"codec_name":"subrip","codec_type":"subtitle"},
    {"index":4,"codec_name":"hdmv_pgs_subtitle","codec_type":"subtitle"}
  ],"format":{"format_name":"matroska,webm","duration":"5400.0"}}"#;

async fn playing(h: &Harness, n: u8) -> String {
    let film = torrent(n, "film", &[("Film (2024).mkv", GIB), ("Film.srt", 40_000)]);
    h.swarm.publish(film.clone());
    let (status, playing) = post(h, "/api/play", json!({ "ref": magnet_link(&film) })).await;
    assert_eq!(status, 200, "{playing}");
    film.info_hash.id().to_hex()
}

// Its ffmpeg and ffprobe stand-ins are shell scripts.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn the_player_gets_a_files_tracks_once_and_a_stream_of_what_ffmpeg_writes() {
    let h = Harness::new();
    let tools = StandIns::install(&h, FILM, &writes_hls(&h, "", ""));
    // It asks for the file at the URL it is given, as ffprobe does, and fails when that is refused.
    let calls = tools.dir.join("calls").display().to_string();
    let probe = tools.dir.join("probe.json").display().to_string();
    let reads = format!(
        "#!/bin/sh\necho \"ffprobe $*\" >> '{calls}'\nfor url; do :; done\ncurl -sfI -o /dev/null \"$url\" || exit 1\ncat '{probe}'\n"
    );
    std::fs::write(tools.dir.join("ffprobe"), reads).unwrap();
    let id = playing(&h, 64).await;
    let port = h.running.ctx.http_port;
    let url = format!("http://127.0.0.1:{port}/cast/[grant]/Film%20%282024%29.mkv");
    let (status, media) = get(&h, &format!("/api/media?id={id}&file=0")).await;
    assert_eq!(status, 200, "{media}");
    assert_eq!(
        json!([
            media["duration"],
            media["container"],
            media["video"]["mime"],
            media["audio"][0]["codec"],
            media["ffmpeg"]
        ]),
        json!([5400.0, "matroska", "hvc1.2.4.L120.B0", "eac3", "ready"])
    );
    assert_eq!(get(&h, &format!("/api/media?id={id}&file=0")).await.1, media);
    assert_eq!(get(&h, &format!("/api/media?id={id}&file=0&ends=1")).await.1, media);
    assert_eq!(
        tools.calls(),
        [format!("ffprobe -seekable 0 -v error -print_format json -show_format -show_streams -show_chapters {url}")],
        "it does not wait for the end of the file, and the second answer is remembered"
    );

    let base = format!("/api/stream/{id}/0/h264/{PLAY}");
    let (status, headers, main) = fetch(&h, "GET", &format!("{base}/index.m3u8?t=3000.5&audio=2"), &[], "").await;
    let main = String::from_utf8(main).unwrap();
    assert_eq!(status, 200, "{main}");
    assert!(headers.contains("content-type: application/vnd.apple.mpegurl\n"), "{headers}");
    assert!(headers.contains("cache-control: no-store\n"), "{headers}");
    let track = |n: u32, default: &str| {
        format!(
            "#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"audio\",NAME=\"Track {n}\",DEFAULT={default},AUTOSELECT=YES,\
             CHANNELS=\"2\",URI=\"audio/{n}.m3u8\"\n"
        )
    };
    assert_eq!(
        main,
        format!(
            "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-INDEPENDENT-SEGMENTS\n#EXT-X-START:TIME-OFFSET=3000.500,PRECISE=YES\n\
             {}{}#EXT-X-STREAM-INF:BANDWIDTH=8000000,CODECS=\"avc1.640028,mp4a.40.2\",AUDIO=\"audio\"\nvideo.m3u8\n",
            track(1, "NO"),
            track(2, "YES")
        ),
        "the player's track is the default, and the 5.1 E-AC-3 track is sent as stereo AAC"
    );
    let (status, _, video) = fetch(&h, "GET", &format!("{base}/video.m3u8"), &[], "").await;
    let video = String::from_utf8(video).unwrap();
    assert_eq!(status, 200, "{video}");
    assert!(
        video.starts_with(
            "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-PLAYLIST-TYPE:VOD\n#EXT-X-TARGETDURATION:4\n\
             #EXT-X-INDEPENDENT-SEGMENTS\n#EXT-X-MAP:URI=\"video/init.mp4\"\n#EXTINF:4.000,\nvideo/0.m4s\n"
        ),
        "{video}"
    );
    assert!(video.ends_with("#EXTINF:4.000,\nvideo/1349.m4s\n#EXT-X-ENDLIST\n"), "{video}");
    let (status, headers, init) = fetch(&h, "GET", &format!("{base}/video/init.mp4"), &[], "").await;
    assert_eq!((status, &init[4..8]), (200, &b"ftyp"[..]));
    assert!(headers.contains("content-type: video/mp4\n"), "{headers}");
    let (status, _, segment) = fetch(&h, "GET", &format!("{base}/video/750.m4s"), &[], "").await;
    assert_eq!((status, &segment[4..8]), (200, &b"moof"[..]), "the segment the player began in");
    assert_eq!(tools.calls()[1], "ffmpeg -version", "whether this ffmpeg paces its reading is asked once");
    let run = &tools.calls()[2];
    assert!(run.starts_with("ffmpeg -v error -nostdin -ss 2999.500 "), "{run}");
    assert!(run.contains(&format!(" -copyts -i {url} -map 0:0 -an -sn -dn -vf ")), "{run}");
    assert!(run.contains(" -force_key_frames 3000.000,3004.000,3008.000,"), "{run}");
    assert!(run.contains(",5396.000 -c:v libx264 "), "a keyframe at each start to the end: {run}");
    assert!(
        run.ends_with(
            " -map_chapters -1 -map_metadata -1 -avoid_negative_ts disabled -f mp4 \
             -movflags +frag_keyframe+negative_cts_offsets+empty_moov+default_base_moof+frag_discont pipe:1"
        ),
        "{run}"
    );

    let (status, _, audio) = fetch(&h, "GET", &format!("{base}/audio/2.m3u8"), &[], "").await;
    let audio = String::from_utf8(audio).unwrap();
    assert_eq!(status, 200, "{audio}");
    assert!(audio.contains("#EXT-X-MAP:URI=\"2/init.mp4\"\n#EXTINF:4.000,\n2/0.m4s\n"), "{audio}");
    let (status, _, segment) = fetch(&h, "GET", &format!("{base}/audio/2/750.m4s"), &[], "").await;
    assert_eq!((status, &segment[4..8]), (200, &b"moof"[..]));
    let tail = "-bsf:a noise=drop=lt(pts\\,0) -map_chapters -1 -map_metadata -1 -avoid_negative_ts disabled -f mp4 \
                -movflags +frag_every_frame+empty_moov+default_base_moof+frag_discont pipe:1";
    assert_eq!(
        tools.calls()[3],
        format!("ffmpeg -v error -nostdin -ss 2999.500000 -copyts -i {url} -map 0:2 -vn -sn -dn -c:a copy {tail}"),
        "AAC is copied, and the picture's ffmpeg goes on alone"
    );
    let (status, _, segment) = fetch(&h, "GET", &format!("{base}/audio/1/751.m4s"), &[], "").await;
    assert_eq!((status, &segment[4..8]), (200, &b"moof"[..]));
    assert_eq!(
        tools.calls()[4],
        format!(
            "ffmpeg -v error -nostdin -ss 3003.500000 -copyts -i {url} -map 0:1 -vn -sn -dn -c:a aac -ac 2 -b:a 192k {tail}"
        ),
        "another track is another rendition, and the picture goes on"
    );
    let (status, headers, _) = fetch(&h, "GET", &format!("/api/subtitles?id={id}&file=0&stream=3&t=60"), &[], "").await;
    assert_eq!(status, 200);
    assert!(headers.contains("content-type: text/vtt; charset=utf-8\n"), "{headers}");
    assert_eq!(
        tools.calls()[5],
        format!(
            "ffmpeg -v error -nostdin -ss 60.000 -copyts -i {url} -map 0:3 -c:s webvtt -avoid_negative_ts disabled \
             -flush_packets 1 -f webvtt pipe:1"
        )
    );

    let refused = [
        get(&h, &format!("{base}/audio/3.m3u8")).await,
        get(&h, &format!("/api/stream/{id}/0/vp9/play-0003/index.m3u8")).await,
        get(&h, &format!("{base}/index.m3u8?t=soon")).await,
        get(&h, &format!("{base}/index.m3u8?audio=all")).await,
        get(&h, &format!("/api/stream/{id}/0/copy/{PLAY}/index.m3u8")).await,
        get(&h, &format!("{base}/video/1350.m4s")).await,
        get(&h, &format!("/api/subtitles?id={id}&file=0&stream=4")).await,
        get(&h, &format!("/api/subtitles?id={id}&file=0&stream=9")).await,
    ];
    let refused: Vec<(u16, &str, &str)> = refused.iter().map(error).collect();
    assert_eq!(
        refused,
        [
            (404, "not_found", "Film (2024).mkv has no audio track at stream 3"),
            (400, "usage", "video vp9 is not copy or h264"),
            (400, "usage", "t=soon is not a number this route takes"),
            (400, "usage", "audio=all is not a number this route takes"),
            (400, "usage", "play play-0001 streams another file or picture"),
            (404, "not_found", "Film (2024).mkv has no segment 1350 of 1350"),
            (400, "usage", "stream 4 of Film (2024).mkv holds pictures, not text"),
            (404, "not_found", "Film (2024).mkv has no subtitle track at stream 9"),
        ]
    );
    assert_eq!(tools.calls().len(), 6, "a refused request runs nothing");
}

/// The version of the stand-in build, which names the folder it unpacks into.
const VERSION: &str = "8.1-test";
/// Where the stand-in build's archive keeps its programs, as BtbN's Linux builds do.
const BIN: &str = "ffmpeg-8.1-test/bin";

/// A .tar.xz holding stand-ins for ffmpeg and ffprobe in `BIN`, as a pinned build does. The
/// stand-in ffprobe prints `probe`, and each appends its arguments to `calls`.
#[cfg(unix)]
fn archive(calls: &Path, probe: &str, ffmpeg: &str) -> Vec<u8> {
    let script = |name: &str, body: &str| format!("#!/bin/sh\necho \"{name} $*\" >> '{}'\n{body}\n", calls.display());
    let mut tar = tar::Builder::new(Vec::new());
    for (name, body) in
        [("ffmpeg", script("ffmpeg", ffmpeg)), ("ffprobe", script("ffprobe", &format!("cat <<'END'\n{probe}\nEND")))]
    {
        let mut header = tar::Header::new_gnu();
        header.set_size(body.len() as u64);
        header.set_mode(0o755);
        tar.append_data(&mut header, format!("{BIN}/{name}"), body.as_bytes()).unwrap();
    }
    let mut xz = lzma_rust2::XzWriter::new(Vec::new(), lzma_rust2::XzOptions::default()).unwrap();
    std::io::Write::write_all(&mut xz, &tar.into_inner().unwrap()).unwrap();
    xz.finish().unwrap()
}

/// Serves `body` to every request, in two halves half a second apart, and counts the requests.
async fn serve(body: Vec<u8>) -> (String, Arc<AtomicUsize>) {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let url = format!("http://{}/ffmpeg.tar.xz", listener.local_addr().unwrap());
    let asked = Arc::new(AtomicUsize::new(0));
    let counted = asked.clone();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            counted.fetch_add(1, Ordering::SeqCst);
            let body = body.clone();
            tokio::spawn(async move {
                let mut head = Vec::new();
                while !head.ends_with(b"\r\n\r\n") {
                    let mut byte = [0];
                    if socket.read_exact(&mut byte).await.is_err() {
                        return;
                    }
                    head.push(byte[0]);
                }
                let (first, second) = body.split_at(body.len() / 2);
                let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = socket.write_all(head.as_bytes()).await;
                let _ = socket.write_all(first).await;
                tokio::time::sleep(Duration::from_millis(500)).await;
                let _ = socket.write_all(second).await;
            });
        }
    });
    (url, asked)
}

fn build(url: String, archive: &[u8]) -> Build {
    use sha2::Digest;
    Build {
        version: VERSION.into(),
        url,
        bin: BIN.into(),
        sha256: format!("{:x}", sha2::Sha256::digest(archive)),
        size: archive.len() as u64,
        packing: Packing::TarXz,
    }
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[cfg(unix)]
fn mode(path: &Path) -> u32 {
    std::fs::symlink_metadata(path).unwrap().permissions().mode() & 0o7777
}

const FETCH: [&str; 1] = ["Content-Type: application/json"];

// Its ffmpeg and ffprobe stand-ins are shell scripts.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn the_first_file_to_convert_fetches_ffmpeg_once_for_everyone_who_asks() {
    let calls = tempfile::tempdir().unwrap();
    let archive = archive(&calls.path().join("calls"), FILM, "");
    let (url, asked) = serve(archive.clone()).await;
    let outside = Outside { fetch: Fetch::Build(build(url, &archive)), ..Outside::default() };
    let h = Harness::with_outside(fake::Search::new(fake::isos()), outside);
    // Without ffprobe the engine reads the file's header and its end for the duration.
    h.swarm.set_rate(100 * GIB);
    let id = playing(&h, 65).await;
    let (media_path, stream) = (format!("/api/media?id={id}&file=0"), hls(&id, PLAY, "index.m3u8"));
    let (_, media) = get(&h, &media_path).await;
    assert_eq!(json!([media["container"], media["ffmpeg"]]), json!(["matroska", "fetch"]));
    let early = get(&h, &stream).await;
    assert_eq!(error(&early), (404, "not_found", "torrential has not fetched ffmpeg yet, and this needs it"));

    let mut first = Page::open(&h).await;
    first.send("POST", "/api/ffmpeg", &FETCH, "{}").await;
    let (status, headers) = first.head().await;
    assert_eq!(status, 200);
    assert!(headers.contains("content-type: application/x-ndjson\n"), "{headers}");
    let size = archive.len();
    assert_eq!(first.line().await, Some(json!({ "type": "progress", "done": 0, "size": size })));
    let (_, _, second) = fetch(&h, "POST", "/api/ffmpeg", &FETCH, "{}").await;
    let mut seen = Vec::new();
    while let Some(line) = first.line().await {
        seen.push(line);
    }
    for seen in [seen, lines(&second)] {
        let (last, before) = seen.split_last().unwrap();
        assert_eq!(last, &json!({ "type": "ready" }));
        assert!(before.iter().all(|line| line["type"] == "progress" && line["size"] == size), "{before:?}");
    }
    assert_eq!(asked.load(Ordering::SeqCst), 1, "both requests followed one download");
    let folder = h.dir.path().join("ffmpeg");
    assert_eq!(
        (names(&folder), names(&folder.join(VERSION))),
        (vec![VERSION.to_string()], vec!["ffmpeg".into(), "ffprobe".into(), "manifest.json".into()])
    );
    let fetched = folder.join(VERSION);
    assert_eq!(
        [&folder, &fetched, &fetched.join("ffmpeg"), &fetched.join("ffprobe"), &fetched.join("manifest.json")]
            .map(|path| mode(path)),
        [0o700, 0o700, 0o700, 0o700, 0o600],
        "only this user can change what the engine runs"
    );

    let (_, media) = get(&h, &media_path).await;
    assert_eq!(json!([media["video"]["mime"], media["ffmpeg"]]), json!(["hvc1.2.4.L120.B0", "ready"]));
    let (status, _, body) = fetch(&h, "GET", &stream, &[], "").await;
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));
    assert!(body.starts_with(b"#EXTM3U\n"));
    let (_, _, again) = fetch(&h, "POST", "/api/ffmpeg", &FETCH, "{}").await;
    assert_eq!(lines(&again), [json!({ "type": "ready" })]);
    assert_eq!(asked.load(Ordering::SeqCst), 1, "a fetched ffmpeg is not fetched again");
}

// Its ffmpeg and ffprobe stand-ins are shell scripts.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_title_whose_file_the_browser_cannot_read_starts_the_ffmpeg_fetch_as_it_starts() {
    let calls = tempfile::tempdir().unwrap();
    let archive = archive(&calls.path().join("calls"), FILM, "true");
    let (url, asked) = serve(archive.clone()).await;
    let film = torrent(0xb1, "Night.of.the.Living.Dead.1968.1080p.BluRay.x264", &[("Night.1968.1080p.mkv", 2 * GIB)]);
    let listed = vec![titles::listed(&film, "knaben", Some(40))];
    let search = fake::Search::scripted(listed, vec![fake::Source::answers("knaben", 0)], BTreeMap::new());
    let h = Harness::with_outside(search, Outside { fetch: Fetch::Build(build(url, &archive)), ..Outside::default() });
    h.swarm.publish(film.clone());
    h.swarm.set_rate(GIB);
    let (_, _, body) = fetch(&h, "POST", "/api/title/play", &FETCH, r#"{"video":"tt0063350"}"#).await;
    let steps: Vec<String> = lines(&body).iter().map(titles::step).collect();
    assert_eq!(steps.last().map(String::as_str), Some("playing tt0063350 b1b1b1 file 0 at null"), "{steps:?}");
    let deadline = Instant::now() + Duration::from_secs(5);
    while asked.load(Ordering::SeqCst) == 0 {
        assert!(Instant::now() < deadline, "the play never began the fetch");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let (_, _, followed) = fetch(&h, "POST", "/api/ffmpeg", &FETCH, "{}").await;
    assert_eq!(lines(&followed).last(), Some(&json!({ "type": "ready" })));
    assert_eq!(asked.load(Ordering::SeqCst), 1, "the player follows the fetch the play began");
}

// Its ffmpeg and ffprobe stand-ins are shell scripts.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_signed_in_device_may_fetch_ffmpeg_and_a_stranger_may_not() {
    let calls = tempfile::tempdir().unwrap();
    let archive = archive(&calls.path().join("calls"), FILM, "true");
    let (url, asked) = serve(archive.clone()).await;
    let h = Harness::with_outside(
        fake::Search::new(fake::isos()),
        Outside { fetch: Fetch::Build(build(url, &archive)), ..Outside::default() },
    );
    let phone = On::device(&h).await;
    let (status, _, body) = exchange(Page::stranger(&h, phone.ip()).await, "POST", "/api/ffmpeg", &FETCH, "{}").await;
    let code = serde_json::from_slice::<Value>(&body).unwrap()["error"]["code"].clone();
    assert_eq!((status, code), (401, json!("not_signed_in")));
    let (status, _, _) = fetch(&h, "POST", "/api/ffmpeg", &["Content-Type: text/plain"], "{}").await;
    assert_eq!(status, 415, "a form another website can send is refused");
    assert_eq!(asked.load(Ordering::SeqCst), 0, "neither starts a download");

    let (status, _, body) = fetch_on(&h, &phone, "POST", "/api/ffmpeg", &FETCH, "{}").await;
    assert_eq!((status, lines(&body).pop()), (200, Some(json!({ "type": "ready" }))));
    assert_eq!(asked.load(Ordering::SeqCst), 1);
}

// Its ffmpeg and ffprobe stand-ins are shell scripts.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_download_that_is_not_the_pinned_build_leaves_nothing_behind() {
    let calls = tempfile::tempdir().unwrap();
    let archive = archive(&calls.path().join("calls"), FILM, "true");
    let (url, asked) = serve(archive.clone()).await;
    let pinned = Build { sha256: "0".repeat(64), ..build(url, &archive) };
    let h = Harness::with_outside(
        fake::Search::new(fake::isos()),
        Outside { fetch: Fetch::Build(pinned.clone()), ..Outside::default() },
    );
    for tries in 1..=2 {
        let (status, _, body) = fetch(&h, "POST", "/api/ffmpeg", &FETCH, "{}").await;
        let last = lines(&body).pop().unwrap();
        assert_eq!(
            (status, last),
            (
                200,
                json!({
                    "type": "error",
                    "error": {
                        "code": "verification_failed",
                        "message": "the ffmpeg download is not the build torrential pins, so it was deleted",
                        "hint": format!("try again later, or {INSTALL}"),
                    },
                })
            )
        );
        assert!(!h.dir.path().join("ffmpeg").exists(), "nothing is left after try {tries}");
        assert_eq!(asked.load(Ordering::SeqCst), tries, "each try downloads again");
    }

    let off = Harness::with_outside(
        fake::Search::new(fake::isos()),
        Outside { fetch: Fetch::Off(pinned), ..Outside::default() },
    );
    let refused = post(&off, "/api/ffmpeg", json!({})).await;
    assert_eq!(error(&refused), (404, "not_found", "ffmpeg is not installed, and config.yaml turns off fetching it"));
}

/// The last line of `POST /api/ffmpeg`.
async fn fetch_ffmpeg(h: &Harness) -> Value {
    let (_, _, body) = fetch(h, "POST", "/api/ffmpeg", &FETCH, "{}").await;
    lines(&body).pop().unwrap()
}

// Its ffmpeg and ffprobe stand-ins are shell scripts.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_fetched_ffmpeg_that_changed_on_disk_is_fetched_again() {
    let calls = tempfile::tempdir().unwrap();
    let archive = archive(&calls.path().join("calls"), FILM, "true");
    let (url, asked) = serve(archive.clone()).await;
    let mut h = Harness::with_outside(
        fake::Search::new(fake::isos()),
        Outside { fetch: Fetch::Build(build(url, &archive)), ..Outside::default() },
    );
    let fetched = h.dir.path().join("ffmpeg").join(VERSION);
    assert_eq!(fetch_ffmpeg(&h).await, json!({ "type": "ready" }));
    let ffprobe = std::fs::read(fetched.join("ffprobe")).unwrap();

    std::fs::write(fetched.join("ffprobe"), "#!/bin/sh\necho changed\n").unwrap();
    h = h.crash_and_restart().await;
    assert_eq!(fetch_ffmpeg(&h).await, json!({ "type": "ready" }));
    assert_eq!(asked.load(Ordering::SeqCst), 2, "a changed ffprobe is fetched again");
    assert_eq!(std::fs::read(fetched.join("ffprobe")).unwrap(), ffprobe);

    let copy = h.dir.path().join("ffmpeg-copy");
    std::fs::copy(fetched.join("ffmpeg"), &copy).unwrap();
    std::fs::remove_file(fetched.join("ffmpeg")).unwrap();
    std::os::unix::fs::symlink(&copy, fetched.join("ffmpeg")).unwrap();
    h = h.crash_and_restart().await;
    assert_eq!(fetch_ffmpeg(&h).await, json!({ "type": "ready" }));
    assert_eq!(asked.load(Ordering::SeqCst), 3, "a link to the same ffmpeg is fetched again");

    h = h.crash_and_restart().await;
    assert_eq!(fetch_ffmpeg(&h).await, json!({ "type": "ready" }));
    assert_eq!(asked.load(Ordering::SeqCst), 3, "an ffmpeg as it was fetched is used again");
}

// Its ffmpeg and ffprobe stand-ins are shell scripts.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_build_that_does_not_run_here_is_fetched_once_for_each_engine_run() {
    let calls = tempfile::tempdir().unwrap();
    let ffmpeg = "echo 'error while loading shared libraries: libmvec.so.1' >&2; exit 127";
    let archive = archive(&calls.path().join("calls"), FILM, ffmpeg);
    let (url, asked) = serve(archive.clone()).await;
    let mut h = Harness::with_outside(
        fake::Search::new(fake::isos()),
        Outside { fetch: Fetch::Build(build(url, &archive)), ..Outside::default() },
    );
    let message = "the ffmpeg torrential fetched does not run on this machine: error while loading shared libraries: libmvec.so.1";
    let refused = json!({
        "type": "error",
        "error": { "code": "fetch_failed", "message": message, "hint": format!("{INSTALL}, then try again") },
    });
    assert_eq!(fetch_ffmpeg(&h).await, refused);
    let (status, _, body) = fetch(&h, "POST", "/api/ffmpeg", &FETCH, "{}").await;
    assert_eq!(asked.load(Ordering::SeqCst), 1, "the engine does not download it again");
    assert_eq!(error(&(status, serde_json::from_slice(&body).unwrap())), (502, "fetch_failed", message));
    assert!(!h.dir.path().join("ffmpeg").exists(), "nothing is kept");

    h = h.crash_and_restart().await;
    assert_eq!(fetch_ffmpeg(&h).await, refused);
    assert_eq!(asked.load(Ordering::SeqCst), 2, "a new engine run tries once more");
}

// Its ffmpeg and ffprobe stand-ins are shell scripts.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn ffmpeg_is_not_fetched_into_a_folder_other_users_can_change() {
    let calls = tempfile::tempdir().unwrap();
    let archive = archive(&calls.path().join("calls"), FILM, "true");
    let (url, asked) = serve(archive.clone()).await;
    let h = Harness::with_outside(
        fake::Search::new(fake::isos()),
        Outside { fetch: Fetch::Build(build(url, &archive)), ..Outside::default() },
    );
    let refused = |folder: &Path, why: &str, hint: String| {
        json!({
            "type": "error",
            "error": {
                "code": "storage_error",
                "message": format!("torrential will not keep ffmpeg in {}: {why}", folder.display()),
                "hint": hint,
            },
        })
    };
    let state = h.dir.path();
    std::fs::set_permissions(state, std::fs::Permissions::from_mode(0o775)).unwrap();
    let (_, _, body) = fetch(&h, "POST", "/api/ffmpeg", &FETCH, "{}").await;
    let hint = format!("run chmod go-w {}, then try again", state.display());
    assert_eq!(lines(&body).pop(), Some(refused(state, "other users can write to it", hint)));

    std::fs::set_permissions(state, std::fs::Permissions::from_mode(0o700)).unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(elsewhere.path(), state.join("ffmpeg")).unwrap();
    let (_, _, body) = fetch(&h, "POST", "/api/ffmpeg", &FETCH, "{}").await;
    let hint = "make it a real folder, not a link, then try again".to_string();
    assert_eq!(lines(&body).pop(), Some(refused(&state.join("ffmpeg"), "it is a symbolic link", hint)));
    assert_eq!(asked.load(Ordering::SeqCst), 0, "nothing is downloaded");
    assert!(names(elsewhere.path()).is_empty(), "nothing is written through the link");
}

/// Whether process `pid` runs, and is not a zombie waiting to be reaped.
#[cfg(target_os = "linux")]
fn running(pid: i32) -> bool {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
    stat.rfind(')').and_then(|end| stat[end + 2..].chars().next()).is_some_and(|state| state != 'Z')
}

/// The HLS runs of ffmpeg so far.
#[cfg(unix)]
fn runs(tools: &StandIns) -> Vec<String> {
    tools.calls().into_iter().filter(|call| call.contains("-movflags")).collect()
}

/// Asks for `part` of `play`, which must be a segment, and gives up after 10 seconds.
#[cfg(unix)]
async fn segment(h: &Harness, id: &str, play: &str, part: &str) -> (u16, Vec<u8>) {
    let path = hls(id, play, part);
    let asked = fetch(h, "GET", &path, &[], "");
    let (status, _, body) = tokio::time::timeout(Duration::from_secs(10), asked).await.expect("it comes in time");
    assert_eq!(status, 200, "{part}: {}", String::from_utf8_lossy(&body));
    assert_eq!(&body[4..8], b"moof", "{part}");
    (status, body)
}

// Its ffmpeg and ffprobe stand-ins are shell scripts, and it reads whether ffmpeg runs in /proc.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn a_seek_starts_one_ffmpeg_where_the_player_went_and_stops_the_last() {
    let h = Harness::new();
    let pids = h.dir.path().join("pids");
    let tools = StandIns::install(&h, FILM, &writes_hls(&h, &format!("echo $$ >> '{}'; exec ", pids.display()), ""));
    let id = playing(&h, 65).await;
    segment(&h, &id, PLAY, "video/0.m4s").await;
    let pid = |n: usize| -> i32 { std::fs::read_to_string(&pids).unwrap().lines().nth(n).unwrap().parse().unwrap() };
    let first = pid(0);
    assert!(running(first), "ffmpeg waits on its pipe until the player needs more");

    segment(&h, &id, PLAY, "video/200.m4s").await;
    assert!(runs(&tools)[1].contains(" -ss 799.500 "), "{:?}", runs(&tools));
    let deadline = Instant::now() + Duration::from_secs(10);
    while running(first) {
        assert!(Instant::now() < deadline, "the first ffmpeg (pid {first}) outlived the seek");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(running(pid(1)));

    // Nothing is kept from before: a seek back runs ffmpeg again from there.
    segment(&h, &id, PLAY, "video/2.m4s").await;
    let runs = runs(&tools);
    assert_eq!(runs.len(), 3, "{runs:?}");
    assert!(runs[2].contains(" -ss 7.500 "), "{}", runs[2]);
}

// Its ffmpeg and ffprobe stand-ins are shell scripts.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn ffmpeg_is_read_only_as_far_ahead_as_the_player_needs() {
    let h = Harness::new();
    let wrote_all = h.dir.path().join("wrote-all");
    let tools = StandIns::install(&h, FILM, &writes_hls(&h, "", &format!("; touch '{}'", wrote_all.display())));
    let id = playing(&h, 70).await;
    segment(&h, &id, PLAY, "video/0.m4s").await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(!wrote_all.exists(), "ffmpeg waits on its pipe rather than write the whole film");
    // Held at 30 s ahead of segment 0, then let go to 30 s ahead of segment 7.
    segment(&h, &id, PLAY, "video/7.m4s").await;
    segment(&h, &id, PLAY, "video/10.m4s").await;
    assert_eq!(runs(&tools).len(), 1, "the same ffmpeg goes on, and no other starts");
}

// Its ffmpeg and ffprobe stand-ins are shell scripts.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_new_play_never_takes_the_place_of_one_in_use() {
    let h = Harness::new();
    StandIns::install(&h, FILM, &writes_hls(&h, "", ""));
    let id = playing(&h, 69).await;
    for n in 0..8 {
        let (status, _, body) = fetch(&h, "GET", &hls(&id, &format!("play-{n:04}"), "index.m3u8"), &[], "").await;
        assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));
    }
    let refused = get(&h, &hls(&id, "play-0008", "index.m3u8")).await;
    assert_eq!(error(&refused), (503, "interrupted", "the engine is streaming 8 videos already"));
    segment(&h, &id, "play-0000", "video/0.m4s").await;
}

// Its ffmpeg and ffprobe stand-ins are shell scripts.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_file_ffmpeg_cannot_read_is_an_error_and_not_an_empty_video() {
    let h = Harness::new();
    let complaint = "echo '[matroska,webm @ 0x7a310a4300] EBML header parsing failed' >&2; exit 1";
    StandIns::install(&h, FILM, complaint);
    let id = playing(&h, 66).await;
    let answer = get(&h, &hls(&id, PLAY, "video/init.mp4")).await;
    assert_eq!(
        error(&answer),
        (
            500,
            "internal",
            "cannot stream the init segment of the video of Film (2024).mkv: ffmpeg cannot convert this file: \
             EBML header parsing failed"
        )
    );

    // ffmpeg failing after it wrote some video fails the segments it did not write, once a second
    // ffmpeg fails there too.
    let partial = h.dir.path().join("partial.mp4");
    std::fs::write(&partial, ffmpeg_output(b"avc1", &every_four()[..3], 12.0, SEGMENT_BYTES)).unwrap();
    let failing = format!("cat '{}'; echo 'Invalid data found when processing input' >&2; exit 1", partial.display());
    let tools = StandIns::install(&h, FILM, &failing);
    let before = runs(&tools).len();
    segment(&h, &id, "play-0002", "video/0.m4s").await;
    let answer = get(&h, &hls(&id, "play-0002", "video/2.m4s")).await;
    assert_eq!(
        error(&answer),
        (
            500,
            "internal",
            "cannot stream segment 2 (8.000 s) of the video of Film (2024).mkv: ffmpeg cannot convert this file: \
             Invalid data found when processing input"
        )
    );
    assert_eq!(runs(&tools).len() - before, 2, "one more try, and no third");
}

/// When each fragment of each track in a fragmented MP4 starts, in seconds.
fn fragments(mp4: &[u8]) -> Vec<Vec<f64>> {
    let find = |name: &[u8], from: usize| mp4[from..].windows(4).position(|w| w == name).map(|at| at + from);
    let uint = |bytes: &[u8]| bytes.iter().fold(0u64, |n, &b| n << 8 | u64::from(b));
    let mut scales = Vec::new();
    let mut at = 0;
    while let Some(mdhd) = find(b"mdhd", at) {
        let scale = if mp4[mdhd + 4] == 0 { &mp4[mdhd + 16..mdhd + 20] } else { &mp4[mdhd + 24..mdhd + 28] };
        scales.push(uint(scale) as f64);
        at = mdhd + 4;
    }
    let mut starts = vec![Vec::new(); scales.len()];
    let mut at = 0;
    while let Some(tfhd) = find(b"tfhd", at) {
        let track = uint(&mp4[tfhd + 8..tfhd + 12]) as usize - 1;
        let tfdt = find(b"tfdt", tfhd).expect("each fragment says when it starts");
        let time = if mp4[tfdt + 4] == 1 { uint(&mp4[tfdt + 8..tfdt + 16]) } else { uint(&mp4[tfdt + 8..tfdt + 12]) };
        starts[track].push(time as f64 / scales[track]);
        at = tfhd + 4;
    }
    starts
}

/// A 12-second film made with ffmpeg: H.264 with a keyframe each second, silent AC-3, and a
/// subtitle track with a line at 1 and at 9 seconds, and two chapters. `None` when this machine's ffmpeg cannot make it.
fn film(dir: &Path, tools: &Tools) -> Option<Vec<u8>> {
    let srt = "1\n00:00:01,000 --> 00:00:02,000\nfirst\n\n2\n00:00:09,000 --> 00:00:10,000\nninth\n";
    std::fs::write(dir.join("lines.srt"), srt).unwrap();
    let chapter =
        |start: u32, end: u32, title: &str| format!("[CHAPTER]\nTIMEBASE=1/1\nSTART={start}\nEND={end}\n{title}");
    let chapters = [chapter(0, 4, "title=Opening\n"), chapter(4, 12, "")].concat();
    std::fs::write(dir.join("chapters.txt"), format!(";FFMETADATA1\n{chapters}")).unwrap();
    let made = std::process::Command::new(tools.ffmpeg.as_ref()?)
        .current_dir(dir)
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=size=160x90:rate=24:duration=12"])
        .args(["-f", "lavfi", "-i", "anullsrc=r=48000:cl=stereo", "-i", "lines.srt"])
        .args(["-f", "ffmetadata", "-i", "chapters.txt", "-map_chapters", "3", "-t", "12"])
        .args(["-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p", "-g", "24"])
        .args(["-c:a", "ac3", "-b:a", "96k", "-c:s", "srt", "-metadata:s:a:0", "language=eng", "made.mkv"])
        .status()
        .is_ok_and(|status| status.success());
    made.then(|| std::fs::read(dir.join("made.mkv")).unwrap())
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs an ffmpeg on the PATH that encodes H.264 and AC-3; run it with --ignored"]
async fn a_matroska_film_plays_from_any_second_with_its_own_timestamps() {
    let h = Harness::new();
    let tools = Tools::find(&crate::env::Env::from_process());
    let made =
        tools.both().and_then(|_| film(h.dir.path(), &tools)).expect("this machine's ffmpeg makes the test film");
    *h.outside.tools.lock().unwrap() = tools;
    h.swarm.set_rate(100 * GIB);
    // "déjà vu" in Windows-1252, as old subtitle files are.
    let lines = b"1\n00:00:03,000 --> 00:00:04,000\nd\xE9j\xE0 vu\n";
    let film = torrent(67, "film", &[("film.mkv", made.len() as u64), ("film.fr.srt", lines.len() as u64)]);
    h.swarm.publish(film.clone());
    let id = film.info_hash.id().to_hex();
    let (status, playing) = post(&h, "/api/play", json!({ "ref": magnet_link(&film) })).await;
    assert_eq!((status, &playing["subtitles"][0]["index"]), (200, &json!(1)), "{playing}");
    std::fs::create_dir_all(h.play_folder(&film).join("film")).unwrap();
    std::fs::write(h.play_folder(&film).join("film/film.mkv"), &made).unwrap();
    std::fs::write(h.play_folder(&film).join("film/film.fr.srt"), lines).unwrap();

    let (status, media) = get(&h, &format!("/api/media?id={id}&file=0")).await;
    assert_eq!(status, 200, "{media}");
    assert_eq!(
        json!([
            media["duration"],
            media["container"],
            media["direct"],
            media["ffmpeg"],
            media["video"]["codec"],
            media["video"]["width"],
            media["video"]["fps"],
            media["audio"][0]["codec"],
            media["audio"][0]["language"],
            media["subtitles"][0]["codec"],
            media["subtitles"][0]["text"],
        ]),
        json!([12.0, "matroska", null, "ready", "h264", 160, 24.0, "ac3", "eng", "subrip", true])
    );
    assert!(media["video"]["mime"].as_str().unwrap().starts_with("avc1."), "{media}");
    assert_eq!(
        media["chapters"],
        json!([{ "start": 0.0, "end": 4.0, "title": "Opening" }, { "start": 4.0, "end": 12.0, "title": null }])
    );
    let subtitle = media["subtitles"][0]["stream"].as_u64().unwrap();

    h.until("done", |jobs| jobs[0].status.name() == "done").await;
    let (status, headers, jpeg) = fetch(&h, "GET", &format!("/api/thumbnail?id={id}&file=0&t=10"), &[], "").await;
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&jpeg));
    assert!(headers.contains("content-type: image/jpeg\n"), "{headers}");
    assert!(headers.contains("cache-control: private, max-age=3600\n"), "{headers}");
    assert_eq!(jpeg[..3], [0xff, 0xd8, 0xff], "a JPEG");
    assert_eq!(fetch(&h, "GET", &format!("/api/thumbnail?id={id}&file=0&t=10"), &[], "").await.2, jpeg);
    let within = fetch(&h, "GET", &format!("/api/thumbnail?id={id}&file=0&t=11.5"), &[], "").await.2;
    assert_eq!(within, jpeg, "a time in the same ten seconds shares the picture");
    let past_the_end = get(&h, &format!("/api/thumbnail?id={id}&file=0&t=12")).await;
    assert_eq!(
        error(&past_the_end),
        (404, "not_found", "no picture of film.mkv at 12 s: the video has no frame there")
    );

    let base = format!("/api/stream/{id}/0/copy/{PLAY}");
    let (status, _, main) = fetch(&h, "GET", &format!("{base}/index.m3u8?t=6.5"), &[], "").await;
    let main = String::from_utf8(main).unwrap();
    assert_eq!(status, 200, "{main}");
    assert!(main.contains("#EXT-X-START:TIME-OFFSET=6.500,PRECISE=YES\n"), "{main}");
    assert!(main.contains(",CODECS=\"avc1."), "the picture is copied: {main}");
    let (status, _, video) = fetch(&h, "GET", &format!("{base}/video.m3u8"), &[], "").await;
    let video = String::from_utf8(video).unwrap();
    assert_eq!(status, 200, "{video}");
    assert!(
        video.contains(
            "#EXTINF:4.000,\nvideo/0.m4s\n#EXTINF:4.000,\nvideo/1.m4s\n#EXTINF:4.000,\nvideo/2.m4s\n#EXT-X-ENDLIST"
        ),
        "a segment at the first keyframe 4 s on from the last: {video}"
    );
    let (status, _, init) = fetch(&h, "GET", &format!("{base}/video/init.mp4"), &[], "").await;
    assert_eq!((status, &init[4..8]), (200, &b"ftyp"[..]));
    let starts = |init: &[u8], segment: Vec<u8>| fragments(&[init, &segment].concat());
    let [video] = starts(&init, fetch(&h, "GET", &format!("{base}/video/2.m4s"), &[], "").await.2).try_into().unwrap();
    assert_eq!(video[0], 8.0, "at its keyframe, on the file's own clock");
    let [video] = starts(&init, fetch(&h, "GET", &format!("{base}/video/1.m4s"), &[], "").await.2).try_into().unwrap();
    assert_eq!(video[0], 4.0, "a seek back gets the same segment as playing through");
    let (status, _, audio_init) = fetch(&h, "GET", &format!("{base}/audio/1/init.mp4"), &[], "").await;
    assert_eq!((status, &audio_init[4..8]), (200, &b"ftyp"[..]));
    let audio = fetch(&h, "GET", &format!("{base}/audio/1/1.m4s"), &[], "").await.2;
    let [audio] = starts(&audio_init, audio).try_into().unwrap();
    assert!((audio[0] - 4.0).abs() < 0.1, "audio starts at {} s, not 4", audio[0]);

    let text = |path: String| {
        let h = &h;
        async move {
            let (status, _, body) = fetch(h, "GET", &path, &[], "").await;
            (status, String::from_utf8(body).unwrap().replace("\r\n", "\n").trim_end().to_string())
        }
    };
    assert_eq!(
        text(format!("/api/subtitles?id={id}&file=0&stream={subtitle}&t=6")).await,
        (200, "WEBVTT\n\n00:09.000 --> 00:10.000\nninth".to_string())
    );
    assert_eq!(
        text(format!("/api/subtitles?id={id}&file=1")).await,
        (200, "WEBVTT\n\n00:03.000 --> 00:04.000\ndéjà vu".to_string())
    );
}

#[cfg(unix)]
const NO_INDEX: &str = r#"{"streams":[
    {"index":0,"codec_name":"h264","profile":"High","codec_type":"video","width":1728,"height":720,
     "pix_fmt":"yuv420p","level":40,"avg_frame_rate":"24/1","extradata_size":37},
    {"index":1,"codec_name":"aac","codec_type":"audio","channels":2,"sample_rate":"48000"}
  ],"format":{"format_name":"mpegts","start_time":"1.500000","duration":"5400.0"}}"#;

#[cfg(unix)]
fn without_index(h: &Harness, packets: &str) -> StandIns {
    let tools = StandIns::install(h, NO_INDEX, &writes_hls(h, "", ""));
    std::fs::write(tools.dir.join("packets.csv"), packets).unwrap();
    let dir = tools.dir.display();
    let script = format!(
        "#!/bin/sh\necho \"ffprobe $*\" >> '{dir}/calls'\n\
         case \"$*\" in *packet=*) nice > '{dir}/nice'; cat '{dir}/packets.csv';; *) cat '{dir}/probe.json';; esac\n"
    );
    std::fs::write(tools.dir.join("ffprobe"), script).unwrap();
    tools
}

#[cfg(unix)]
async fn playing_blank(h: &Harness, n: u8, size: u64) -> String {
    let film = torrent(n, "film", &[("film.ts", size)]);
    h.swarm.publish(film.clone());
    let (status, playing) = post(h, "/api/play", json!({ "ref": magnet_link(&film) })).await;
    assert_eq!(status, 200, "{playing}");
    let folder = h.play_folder(&film).join("film");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::File::create(folder.join("film.ts")).unwrap().set_len(size).unwrap();
    film.info_hash.id().to_hex()
}

#[cfg(unix)]
fn scans(tools: &StandIns) -> Vec<String> {
    tools.calls().into_iter().filter(|call| call.contains("packet=")).collect()
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_file_without_an_index_is_scanned_once_and_its_picture_copied() {
    let h = Harness::new();
    let packets: String = every_four().iter().map(|t| format!("{t:.6},K__\n{:.6},___\n", t + 0.04)).collect();
    let tools = without_index(&h, &packets);
    h.swarm.set_rate(100 * GIB);
    let id = playing_blank(&h, 71, 4_000_000).await;
    h.until("done", |jobs| jobs[0].status.name() == "done").await;

    let base = format!("/api/stream/{id}/0/copy/{PLAY}");
    let (status, _, main) = fetch(&h, "GET", &format!("{base}/index.m3u8?t=3000.5"), &[], "").await;
    let main = String::from_utf8(main).unwrap();
    assert_eq!(status, 200, "{main}");
    assert!(main.contains(",CODECS=\"avc1.640028,"), "{main}");
    let (status, _, segment) = fetch(&h, "GET", &format!("{base}/video/750.m4s"), &[], "").await;
    assert_eq!((status, &segment[4..8]), (200, &b"moof"[..]), "{}", String::from_utf8_lossy(&segment));
    let run = &runs(&tools)[0];
    assert!(run.contains(" -c:v copy "), "{run}");
    assert!(run.contains(" -ss 2998.000 "), "ffmpeg adds the file's start of 1.5 s to a seek: {run}");
    let scan = scans(&tools);
    assert_eq!(scan.len(), 1, "{scan:?}");
    assert!(
        scan[0]
            .starts_with("ffprobe -v error -select_streams 0 -show_entries packet=pts_time,flags -of csv=p=0 file:/"),
        "{scan:?}"
    );

    assert_eq!(std::fs::read_to_string(tools.dir.join("nice")).unwrap().trim(), "19");

    let h = h.crash_and_restart().await;
    let again = format!("/api/stream/{id}/0/copy/play-0002/index.m3u8");
    let (status, _, main) = fetch(&h, "GET", &again, &[], "").await;
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&main));
    assert_eq!(scans(&tools).len(), 1, "a restarted engine remembers the scan");
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_file_whose_keyframe_times_go_back_is_encoded() {
    let h = Harness::new();
    let tools = without_index(&h, "0.0,K__\n4.0,K__\n0.0,K__\n");
    h.swarm.set_rate(100 * GIB);
    let id = playing_blank(&h, 72, 4_000_000).await;
    h.until("done", |jobs| jobs[0].status.name() == "done").await;
    let (status, _, segment) = fetch(&h, "GET", &format!("/api/stream/{id}/0/copy/{PLAY}/video/0.m4s"), &[], "").await;
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&segment));
    assert!(runs(&tools)[0].contains(" -force_key_frames "), "{:?}", runs(&tools));
    assert_eq!(scans(&tools).len(), 1);
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_file_without_an_index_waits_for_its_download() {
    let h = Harness::new();
    let tools = without_index(&h, "0.0,K__\n");
    h.swarm.set_rate(GIB / 20);
    let id = playing_blank(&h, 73, 4 * GIB).await;
    // All but one piece, so the file can be read and the download is not done.
    h.swarm.withhold(torrent(73, "film", &[("film.ts", 4 * GIB)]).info_hash.id(), 1);
    h.swarm.set_rate(100 * GIB);
    let refused = get(&h, &format!("/api/stream/{id}/0/copy/{PLAY}/index.m3u8")).await;
    assert_eq!(
        error(&refused),
        (
            503,
            "interrupted",
            "film.ts is not ready to play yet: it has no keyframe index, so it must download whole first"
        )
    );
    assert_eq!((scans(&tools).len(), runs(&tools).len()), (0, 0));
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn the_end_of_a_film_is_read_once_it_is_here_and_the_rest_is_not() {
    let h = Harness::new();
    let tools = StandIns::install(&h, FILM, "exit 1");
    let id = playing(&h, 89).await;
    let media = format!("/api/media?id={id}&file=0");
    get(&h, &media).await;
    get(&h, &format!("{media}&ends=1")).await;
    assert_eq!(tools.calls().len(), 1, "nothing is here yet: {:?}", tools.calls());

    // All but one piece, so the end is here and the download is not done.
    h.swarm.withhold(id.parse().unwrap(), 1);
    h.swarm.set_rate(100 * GIB);
    let deadline = Instant::now() + Duration::from_secs(5);
    while tools.calls().len() < 2 {
        assert!(Instant::now() < deadline, "the end was never read");
        tokio::time::sleep(Duration::from_millis(20)).await;
        get(&h, &format!("{media}&ends=1")).await;
    }
    assert!(!tools.calls()[1].contains("-seekable"), "{:?}", tools.calls());
    assert_ne!(h.states().await, ["done"]);
    get(&h, &format!("{media}&ends=1")).await;
    assert_eq!(tools.calls().len(), 2, "it is read once");
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_file_whose_index_is_late_is_not_encoded() {
    use torrential_core::protocol::Request;

    let h = Harness::new();
    let tools = StandIns::install(&h, FILM, &writes_hls(&h, "", ""));
    let film = torrent(75, "film", &[("Film (2024).mkv", GIB)]);
    h.swarm.publish(film.clone());
    h.swarm.withhold(film.info_hash.id(), u32::MAX);
    let (status, playing) = post(&h, "/api/play", json!({ "ref": magnet_link(&film) })).await;
    assert_eq!(status, 200, "{playing}");
    let id = film.info_hash.id().to_hex();
    h.changes(Request::Pause { refs: vec![prefix(&film)] }).await.unwrap();
    let refused = get(&h, &format!("/api/stream/{id}/0/copy/{PLAY}/index.m3u8")).await;
    let (status, code, _) = error(&refused);
    assert_eq!((status, code), (503, "no_source"));
    assert!(runs(&tools).is_empty(), "{:?}", runs(&tools));
    assert_ne!(h.states().await, ["paused"], "waiting for the index resumes the download");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs an ffmpeg on the PATH that encodes H.264; run it with --ignored"]
async fn a_transport_stream_named_mp4_is_copied_and_resumes_at_its_keyframes() {
    let h = Harness::new();
    let tools = Tools::find(&crate::env::Env::from_process());
    let made = std::process::Command::new(tools.ffmpeg.as_ref().unwrap())
        .current_dir(h.dir.path())
        .args(["-v", "error", "-f", "lavfi", "-i", "testsrc2=size=160x90:rate=24:duration=60"])
        .args(["-f", "lavfi", "-i", "sine=r=48000:d=60", "-c:v", "libx264", "-preset", "ultrafast", "-bf", "2"])
        .args(["-pix_fmt", "yuv420p", "-g", "72", "-sc_threshold", "0", "-c:a", "aac", "-f", "mpegts", "made.ts"])
        .status()
        .unwrap();
    assert!(made.success());
    let bytes = std::fs::read(h.dir.path().join("made.ts")).unwrap();
    *h.outside.tools.lock().unwrap() = tools;
    h.swarm.set_rate(100 * GIB);
    let film = torrent(74, "film", &[("film.mp4", bytes.len() as u64)]);
    h.swarm.publish(film.clone());
    post(&h, "/api/play", json!({ "ref": magnet_link(&film) })).await;
    let folder = h.play_folder(&film).join("film");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("film.mp4"), &bytes).unwrap();
    h.until("done", |jobs| jobs[0].status.name() == "done").await;

    let base = format!("/api/stream/{}/0/copy/{PLAY}", film.info_hash.id().to_hex());
    let (status, _, main) = fetch(&h, "GET", &format!("{base}/index.m3u8?t=32"), &[], "").await;
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&main));
    for rendition in ["video", "audio/1"] {
        let (status, _, init) = fetch(&h, "GET", &format!("{base}/{rendition}/init.mp4"), &[], "").await;
        assert_eq!(status, 200, "{}", String::from_utf8_lossy(&init));
        for n in [5, 2, 0] {
            let (status, _, segment) = fetch(&h, "GET", &format!("{base}/{rendition}/{n}.m4s"), &[], "").await;
            assert_eq!(status, 200, "{rendition} {n}: {}", String::from_utf8_lossy(&segment));
            assert_eq!(&segment[4..8], b"moof");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_video_without_subtitles_gets_them_from_online_sources() {
    use torrential_core::title::Title;
    use torrential_search::subtitles::FileHash;
    let h = Harness::new();
    let size = 300_000;
    let film = torrent(68, "Sintel (2010) [1080p]", &[("Sintel.2010.1080p.mkv", size), ("poster.jpg", 9_000)]);
    h.swarm.publish(film.clone());
    let id = film.info_hash.id().to_hex();
    post(&h, "/api/play", json!({ "ref": magnet_link(&film) })).await;
    let bytes = written(&h.play_folder(&film).join("Sintel (2010) [1080p]/Sintel.2010.1080p.mkv"), size);
    let online = format!("/api/subtitles/online?id={id}&file=0");

    // The sources are down. That is not an answer to keep.
    h.outside.subtitles.silence(true);
    assert_eq!(get(&h, &online).await, (200, json!({ "title": null, "subtitles": [], "hashed": false })));
    h.outside.subtitles.silence(false);
    let (status, found) = get(&h, &online).await;
    assert_eq!(status, 200, "{found}");
    assert_eq!(found["title"], json!({ "name": "Sintel", "year": 2010, "season": null, "episode": null }));
    let named = |id: &str, language: &str, name: &str| json!({ "id": id, "language": language, "name": name, "exact": false, "source": "fake" });
    assert_eq!(
        found["subtitles"],
        json!([
            named("fake-eng-1", "eng", "Sintel.2010.1080p.en.srt"),
            named("fake-eng-2", "eng", "Another.Release.en.srt"),
            named("fake-spa-1", "spa", "Sintel.2010.1080p.es.srt"),
        ])
    );
    assert_eq!(found["hashed"], json!(false));
    assert_eq!(get(&h, &online).await.1, found);
    let asked = h.outside.subtitles.asked();
    assert_eq!(asked.len(), 2, "the answer is remembered, and the silence was not");
    let sintel = Title { name: "Sintel".into(), year: Some(2010), episode: None };
    assert_eq!((asked[1].titles.first(), asked[1].file_name.as_str()), (Some(&sintel), "Sintel.2010.1080p.mkv"));
    assert_eq!(asked[1].hash, None, "nothing has downloaded, and subtitles do not fetch the file's ends");

    let text = |path: String| {
        let h = &h;
        async move {
            let (status, headers, body) = fetch(h, "GET", &path, &[], "").await;
            (status, headers, String::from_utf8(body).unwrap())
        }
    };
    let (status, headers, vtt) = text(format!("/api/subtitles/online/fetch?id={id}&file=0&subtitle=fake-spa-1")).await;
    assert_eq!(status, 200, "{vtt}");
    assert!(headers.contains("content-type: text/vtt; charset=utf-8\n"), "{headers}");
    assert!(headers.contains("cache-control: private, max-age=3600\n"), "{headers}");
    assert!(
        vtt.starts_with(
            "WEBVTT\n\n00:00:01.000 --> 00:00:03.500\nSubtítulo de prueba a los 00:00:01\n\n\
             00:00:05.000 --> 00:00:07.500\nSubtítulo de prueba a los 00:00:05\n"
        ),
        "{vtt}"
    );
    assert_eq!(text(format!("/api/subtitles/online/fetch?id={id}&file=0&subtitle=fake-spa-1")).await.2, vtt);
    assert_eq!(h.outside.subtitles.fetched(), ["fake-spa-1"], "the converted subtitle is remembered");
    // The page names a subtitle by its ID. It cannot make the engine download an address.
    let refused = [
        get(&h, &format!("/api/subtitles/online/fetch?id={id}&file=0&subtitle=https%3A%2F%2Fexample.org%2Fa.srt"))
            .await,
        get(&h, &format!("/api/subtitles/online/fetch?id={id}&file=0")).await,
        get(&h, &format!("/api/subtitles/online?id={id}&file=1")).await,
    ];
    let refused: Vec<(u16, &str)> = refused.iter().map(error).map(|(status, code, _)| (status, code)).collect();
    assert_eq!(refused, [(404, "not_found"), (400, "usage"), (404, "not_found")]);

    // Once the file's ends are on disk, the kept answer gives way to a search with its hash, for
    // subtitles timed for this exact file. That answer is the last.
    h.swarm.set_rate(100 * GIB);
    h.until("done", |jobs| jobs[0].status.name() == "done").await;
    let (_, found) = get(&h, &online).await;
    assert_eq!((&found["subtitles"][0]["id"], &found["subtitles"][0]["exact"]), (&json!("fake-eng-1"), &json!(true)));
    assert_eq!(found["hashed"], json!(true));
    let (head, tail) = (&bytes[..65_536], &bytes[bytes.len() - 65_536..]);
    let asked = h.outside.subtitles.asked();
    let hashes: Vec<Option<FileHash>> = asked.iter().map(|video| video.hash).collect();
    assert_eq!(hashes[1..], [None, Some(FileHash::of(size, head, tail))], "asked again once, with the hash");
    assert_eq!(get(&h, &online).await.1, found);
    assert_eq!(h.outside.subtitles.asked().len(), 3);
}

#[cfg(unix)]
async fn sync_once_heard(h: &Harness, path: &str) -> Value {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let (status, body) = get(h, path).await;
        assert_eq!(status, 200, "{body}");
        if body["state"] != "listening" {
            return body;
        }
        assert!(Instant::now() < deadline, "sound never stopped being heard: {body}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[cfg(unix)]
fn sound_calls(tools: &StandIns, second: &str) -> usize {
    tools
        .calls()
        .into_iter()
        .filter(|call| call.contains("-f s16le") && call.contains(&format!("-ss {second}")))
        .count()
}

// Its ffmpeg and ffprobe stand-ins are shell scripts.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn sound_that_ffmpeg_cannot_read_once_is_read_again() {
    let h = Harness::new();
    let film = torrent(80, "film", &[("Film (2024).mkv", 4 * super::MIB)]);
    h.swarm.publish(film.clone());
    let flag = h.dir.path().join("failed-once");
    let ffmpeg = format!(
        r#"case "$*" in
  *"-f s16le"*)
    if [ ! -e "{flag}" ]; then
      touch "{flag}"
      exit 1
    fi
    head -c 960000 /dev/zero;;
esac"#,
        flag = flag.display()
    );
    let tools = StandIns::install(&h, &FILM.replace("5400.0", "60.0"), &ffmpeg);
    let id = film.info_hash.id().to_hex();
    h.swarm.set_rate(100 * GIB);
    post(&h, "/api/play", json!({ "ref": magnet_link(&film) })).await;
    written(&h.play_folder(&film).join("film/Film (2024).mkv"), 4 * super::MIB);
    h.until("done", |jobs| jobs[0].status.name() == "done").await;

    let path = format!("/api/subtitles/sync?id={id}&file=0&at=0&online=fake-spa-1");
    let answer = sync_once_heard(&h, &path).await;
    assert_ne!(answer["state"], "unreadable", "{answer}");
    assert_eq!(sound_calls(&tools, "0.000"), 2, "{:#?}", tools.calls());
    assert_eq!(sound_calls(&tools, "30.000"), 1, "{:#?}", tools.calls());
}

// Its ffmpeg and ffprobe stand-ins are shell scripts.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_request_that_is_cut_off_keeps_what_was_heard() {
    let h = Harness::new();
    let film = torrent(81, "film", &[("Film (2024).mkv", 4 * super::MIB)]);
    h.swarm.publish(film.clone());
    let ffmpeg = r#"case "$*" in
  *"-f s16le"*)
    sleep 0.4
    head -c 960000 /dev/zero;;
esac"#;
    let tools = StandIns::install(&h, &FILM.replace("5400.0", "60.0"), ffmpeg);
    let id = film.info_hash.id().to_hex();
    h.swarm.set_rate(100 * GIB);
    post(&h, "/api/play", json!({ "ref": magnet_link(&film) })).await;
    written(&h.play_folder(&film).join("film/Film (2024).mkv"), 4 * super::MIB);
    h.until("done", |jobs| jobs[0].status.name() == "done").await;

    let path = format!("/api/subtitles/sync?id={id}&file=0&at=0&online=fake-spa-1");
    let port = h.running.ctx.http_port;
    let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let request = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{}\r\n\r\n", super::cookie());
    stream.write_all(request.as_bytes()).await.unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !tools.calls().iter().any(|call| call.contains("-f s16le")) {
        assert!(Instant::now() < deadline, "no sound call was made");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    drop(stream);

    let _ = sync_once_heard(&h, &path).await;
    assert_eq!(sound_calls(&tools, "0.000"), 1, "{:#?}", tools.calls());
    assert_eq!(sound_calls(&tools, "30.000"), 1, "{:#?}", tools.calls());
}

// Its ffmpeg and ffprobe stand-ins are shell scripts.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn two_viewers_of_one_film_hear_each_piece_once() {
    let h = Harness::new();
    let film = torrent(83, "film", &[("Film (2024).mkv", 4 * super::MIB)]);
    h.swarm.publish(film.clone());
    let ffmpeg = r#"case "$*" in
  *"-f s16le"*)
    sleep 0.2
    head -c 960000 /dev/zero;;
esac"#;
    let tools = StandIns::install(&h, &FILM.replace("5400.0", "60.0"), ffmpeg);
    let id = film.info_hash.id().to_hex();
    h.swarm.set_rate(100 * GIB);
    post(&h, "/api/play", json!({ "ref": magnet_link(&film) })).await;
    written(&h.play_folder(&film).join("film/Film (2024).mkv"), 4 * super::MIB);
    h.until("done", |jobs| jobs[0].status.name() == "done").await;

    let first = format!("/api/subtitles/sync?id={id}&file=0&at=0&online=fake-spa-1");
    let second = format!("/api/subtitles/sync?id={id}&file=0&at=0&online=fake-eng-1");
    let (a, b) = tokio::join!(get(&h, &first), get(&h, &second));
    assert_eq!((a.0, b.0), (200, 200), "{a:?} {b:?}");
    let _ = sync_once_heard(&h, &first).await;
    let _ = sync_once_heard(&h, &second).await;
    assert_eq!(sound_calls(&tools, "0.000"), 1, "{:#?}", tools.calls());
    assert_eq!(sound_calls(&tools, "30.000"), 1, "{:#?}", tools.calls());
}

/// Lines at random places in a film of `length` seconds, when they start and end.
#[cfg(unix)]
fn written_lines(seed: u8, length: f64) -> Vec<(f64, f64)> {
    let mut state = u64::from(seed);
    let mut rand = || {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((state >> 33) as f64) / ((1u64 << 31) as f64)
    };
    let mut lines = Vec::new();
    let mut t = 2.0;
    while lines.len() < 300 && t < length {
        let len = 1.0 + rand() * 3.0;
        if t + len > length {
            break;
        }
        lines.push((t, t + len));
        t += len + 1.5 + rand() * 5.5;
    }
    lines
}

#[cfg(unix)]
fn subrip(lines: &[(f64, f64)]) -> String {
    let stamp = |s: f64| {
        let ms = (s * 1000.0).round() as u64;
        format!("{:02}:{:02}:{:02},{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
    };
    lines.iter().enumerate().map(|(i, &(a, b))| format!("{}\n{} --> {}\nLine\n\n", i + 1, stamp(a), stamp(b))).collect()
}

#[cfg(unix)]
async fn film_with_lines(seed: u8, length: f64, spoken: impl Fn(f64) -> Option<f64>) -> (Harness, String, StandIns) {
    let h = Harness::new();
    let film = torrent(seed, "film", &[("Film (2024).mkv", 4 * super::MIB), ("Film.srt", 20_000)]);
    h.swarm.publish(film.clone());
    let tools = StandIns::install(&h, &FILM.replace("5400.0", &format!("{length:.1}")), "exit 1");
    let id = film.info_hash.id().to_hex();
    h.swarm.set_rate(100 * GIB);
    post(&h, "/api/play", json!({ "ref": magnet_link(&film) })).await;
    written(&h.play_folder(&film).join("film/Film (2024).mkv"), 4 * super::MIB);
    h.until("done", |jobs| jobs[0].status.name() == "done").await;

    let lines = written_lines(seed, length);
    let srt = subrip(&lines);
    std::fs::write(h.play_folder(&film).join("film/Film.srt"), srt).unwrap();

    let spoken: Vec<(f64, f64)> = lines.iter().filter_map(|&(a, b)| spoken(a).map(|by| (a + by, b + by))).collect();
    for piece in 0..(length / 30.0).ceil() as u32 {
        let start = f64::from(piece) * 30.0;
        let mut scores = vec![Some(10u8); 1875];
        for &(a, b) in &spoken {
            if b <= start || a >= start + 30.0 {
                continue;
            }
            let frame = |s: f64| (((s - start) / 0.016).round() as i64).clamp(0, 1875) as usize;
            let (lo, hi) = (frame(a.max(start)), frame(b.min(start + 30.0)));
            for score in &mut scores[lo..hi] {
                *score = Some(240);
            }
        }
        super::super::media::sync::keep_heard(&h.running.ctx, film.info_hash.id(), 0, 1, piece, scores);
    }
    (h, id, tools)
}

// Its ffmpeg and ffprobe stand-ins are shell scripts.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn each_place_in_a_video_gets_its_own_timing() {
    let (h, id, tools) = film_with_lines(84, 1800.0, |a| Some(if a < 900.0 { 2.0 } else { 5.0 })).await;

    let path = |at: &str, synced: bool| {
        format!("/api/subtitles/sync?id={id}&file=0&at={at}&track=1{}", if synced { "&synced=1" } else { "" })
    };
    let holding = |answer: &Value, at: f64| {
        answer["parts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|part| part["from"].as_f64().unwrap() <= at && at <= part["to"].as_f64().unwrap())
            .unwrap_or_else(|| panic!("no part at {at}: {answer}"))
            .clone()
    };
    let shift = |part: &Value| part["shift"].as_f64().unwrap();

    let (status, answer) = get(&h, &path("400", false)).await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["state"], "synced", "{answer}");
    assert_eq!(answer["more"], true, "{answer}");
    let here = holding(&answer, 400.0);
    assert!((shift(&here) - 2.0).abs() < 0.15, "{here}");

    let (status, answer) = get(&h, &path("400", true)).await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["state"], "synced", "{answer}");
    assert_eq!(answer["more"], false, "{answer}");
    assert_eq!(answer["heard_from"].as_f64(), Some(100.0), "{answer}");
    assert_eq!(answer["heard_to"].as_f64(), Some(1000.0), "{answer}");
    assert!(answer["parts"].as_array().unwrap().iter().any(|part| (shift(part) - 5.0).abs() < 0.15), "{answer}");

    let (status, answer) = get(&h, &path("1500", false)).await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["state"], "synced", "{answer}");
    let here = holding(&answer, 1500.0);
    assert!((shift(&here) - 5.0).abs() < 0.15, "{here}");
    assert!(!answer["parts"].as_array().unwrap().iter().any(|part| (shift(part) - 2.0).abs() < 0.15), "{answer}");
    assert!(!tools.calls().iter().any(|call| call.contains("-f s16le")), "{:?}", tools.calls());
}

// Its ffmpeg and ffprobe stand-ins are shell scripts.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_subtitle_that_keeps_drifting_is_followed_and_a_steady_one_is_found() {
    let moved = |a: f64| a * -0.033;
    let (h, id, _tools) = film_with_lines(89, 1500.0, move |a| Some(moved(a))).await;
    let lines = written_lines(89, 1500.0);
    let spoken: Vec<_> = lines.iter().map(|&(a, b)| (a + moved(a), b + moved(a))).collect();

    let (status, answer) = get(&h, &format!("/api/subtitles/sync?id={id}&file=0&at=600&track=1&synced=1")).await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!((&answer["state"], &answer["drifts"]), (&json!("synced"), &json!(true)), "{answer}");
    for (&(a, _), &(at, _)) in lines.iter().zip(&spoken).filter(|(_, (at, _))| (500.0..900.0).contains(at)) {
        let holds = |part: &&Value| part["from"].as_f64().unwrap() <= at && at <= part["to"].as_f64().unwrap();
        let part = answer["parts"].as_array().unwrap().iter().find(holds).unwrap_or_else(|| panic!("none at {at}"));
        assert!((a + part["shift"].as_f64().unwrap() - at).abs() <= 0.5, "the line at {at}: {part}");
    }

    h.outside.subtitles.serve("fake-spa-1", None);
    h.outside.subtitles.serve("fake-eng-1", Some(subrip(&lines)));
    h.outside.subtitles.serve("fake-eng-2", Some(subrip(&spoken)));
    let path = |among: &str| format!("/api/subtitles/sync/better?id={id}&file=0&at=600&among={among}");
    let (status, answer) = get(&h, &path("fake-spa-1,fake-eng-1,fake-eng-2")).await;
    assert_eq!((status, &answer["subtitle"]), (200, &json!("fake-eng-2")), "{answer}");
    let (status, answer) = get(&h, &path("fake-eng-1")).await;
    assert_eq!((status, &answer["subtitle"]), (200, &json!(null)), "{answer}");
}

// Its ffmpeg and ffprobe stand-ins are shell scripts.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_timing_from_close_by_is_used_until_the_place_itself_is_sure() {
    let (h, id, _tools) = film_with_lines(85, 1800.0, |a| (a >= 300.0).then_some(2.0)).await;

    let (status, answer) = get(&h, &format!("/api/subtitles/sync?id={id}&file=0&at=0&track=1")).await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["state"], "nearby", "{answer}");
    assert_eq!(answer["more"], false, "{answer}");
    let parts = answer["parts"].as_array().unwrap();
    assert!(parts.len() >= 2, "{answer}");
    let last = parts.last().unwrap();
    assert!(last["from"].as_f64().unwrap() <= 0.0, "{answer}");
    assert!((last["shift"].as_f64().unwrap() - 2.0).abs() < 0.15, "{answer}");

    let (status, answer) = get(&h, &format!("/api/subtitles/sync?id={id}&file=0&at=0&track=1&synced=1")).await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["state"], "nearby", "{answer}");
    let parts = answer["parts"].as_array().unwrap();
    assert!(parts.len() >= 2, "{answer}");
    let last = parts.last().unwrap();
    assert!(last["from"].as_f64().unwrap() <= 0.0, "{answer}");
    assert!((last["shift"].as_f64().unwrap() - 2.0).abs() < 0.15, "{answer}");

    let (status, answer) = get(&h, &format!("/api/subtitles/sync?id={id}&file=0&at=400&track=1")).await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["state"], "synced", "{answer}");
}

// Its ffmpeg and ffprobe stand-ins are shell scripts.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_short_video_uses_a_timing_from_close_by_too() {
    let (h, id, _tools) = film_with_lines(86, 540.0, |a| (a >= 300.0).then_some(2.0)).await;

    let (status, answer) = get(&h, &format!("/api/subtitles/sync?id={id}&file=0&at=0&track=1")).await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["state"], "nearby", "{answer}");
    let parts = answer["parts"].as_array().unwrap();
    assert!(parts.len() >= 2, "{answer}");
    let last = parts.last().unwrap();
    assert!(last["from"].as_f64().unwrap() <= 0.0, "{answer}");
    assert!((last["shift"].as_f64().unwrap() - 2.0).abs() < 0.15, "{answer}");
}

// Its ffmpeg and ffprobe stand-ins are shell scripts.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_subtitle_of_another_video_gets_no_timing_from_close_by() {
    let (h, id, _tools) = film_with_lines(87, 1800.0, |a| Some(2.0 + ((a * 7.31) % 5.35))).await;

    for at in [0, 300, 600, 900, 1200] {
        let (status, answer) = get(&h, &format!("/api/subtitles/sync?id={id}&file=0&at={at}&track=1")).await;
        assert_eq!(status, 200, "{answer}");
        assert_ne!(answer["state"], "nearby", "{answer}");
        assert_ne!(answer["state"], "synced", "{answer}");
        assert_eq!(answer["parts"].as_array().unwrap().len(), 0, "{answer}");
    }
}

// Its ffmpeg and ffprobe stand-ins are shell scripts.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_subtitle_file_still_downloading_waits_and_asks_peers_for_nothing() {
    let h = Harness::new();
    let sound = r#"case "$*" in
  *"-f s16le"*) head -c 960000 /dev/zero;;
esac"#;
    let tools = StandIns::install(&h, &FILM.replace("5400.0", "60.0"), sound);
    let film = torrent(82, "film", &[("Film (2024).mkv", 4 * super::MIB), ("Film.srt", 1_000)]);
    h.swarm.publish(film.clone());
    let id = film.info_hash.id().to_hex();
    post(&h, "/api/play", json!({ "ref": magnet_link(&film) })).await;
    let (status, media) = get(&h, &format!("/api/media?id={id}&file=0")).await;
    assert_eq!(status, 200, "{media}");

    let torrent_id = film.info_hash.id();
    // Earlier requests may still reach the swarm, so wait for its wanted and ahead parts to settle.
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut before = (h.swarm.wanted(torrent_id), h.swarm.ahead(torrent_id));
    let mut stable = Instant::now();
    loop {
        tokio::time::sleep(Duration::from_millis(20)).await;
        let now = (h.swarm.wanted(torrent_id), h.swarm.ahead(torrent_id));
        if now != before {
            before = now;
            stable = Instant::now();
        } else if stable.elapsed() >= Duration::from_millis(200) {
            break;
        }
        assert!(Instant::now() < deadline, "the swarm never settled");
    }
    let path = format!("/api/subtitles/sync?id={id}&file=0&at=0&track=1");
    for _ in 0..3 {
        let (status, answer) = get(&h, &path).await;
        assert_eq!(status, 200, "{answer}");
        assert_eq!(
            answer,
            json!({
                "state": "waiting",
                "parts": [],
                "heard_from": 0.0,
                "heard_to": 0.0,
                "more": false,
                "drifts": null
            })
        );
    }
    let after = (h.swarm.wanted(torrent_id), h.swarm.ahead(torrent_id));
    assert_eq!(after, before, "the question asks peers for nothing");
    assert!(!tools.calls().iter().any(|call| call.contains("-f s16le")), "it hears no sound yet");
}

// Its ffmpeg and ffprobe stand-ins are shell scripts.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn an_embedded_subtitle_is_timed_from_the_sound_on_disk() {
    let h = Harness::new();
    let film = torrent(88, "film", &[("Film (2024).mkv", 4 * super::MIB)]);
    h.swarm.publish(film.clone());
    let length = 630.0;
    let mut state = 88u64;
    let mut rand = || {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((state >> 33) as f64) / ((1u64 << 31) as f64)
    };
    let mut lines = Vec::new();
    let mut t = 2.0;
    while lines.len() < 300 && t < length {
        let len = 1.0 + rand() * 3.0;
        if t + len > length {
            break;
        }
        lines.push((t, t + len));
        t += len + 1.5 + rand() * 5.5;
    }
    let listed: String = lines.iter().map(|&(a, b)| format!("{a:.6} {b:.6}\n")).collect();
    let cues = h.dir.path().join("cues.txt");
    std::fs::write(&cues, listed).unwrap();
    let ffmpeg = format!(
        r#"case "$*" in
  *"-f s16le"*)
    head -c 960000 /dev/zero;;
  *"-map 0:"[56]" "*"-f webvtt"*)
    cat > /dev/null
    echo "WEBVTT";;
  *"-f webvtt"*)
    list=$(cat)
    echo "$list" >> "$(dirname "$0")/parts"
    t=$(echo "$list" | sed -n 's/^inpoint //p')
    to=$(echo "$list" | sed -n 's/^outpoint //p')
    awk -v t="$t" -v to="$to" -v file="{}" '
      function stamp(s, ms, h, m, sec) {{
        ms = int(s * 1000 + 0.5)
        h = int(ms / 3600000); ms = ms - h * 3600000
        m = int(ms / 60000); ms = ms - m * 60000
        sec = int(ms / 1000); ms = ms - sec * 1000
        return sprintf("%02d:%02d:%02d.%03d", h, m, sec, ms)
      }}
      BEGIN {{
        print "WEBVTT"
        while ((getline l < file) > 0) {{
          split(l, x, " ")
          a = x[1] + 0
          b = x[2] + 0
          if (a < t - 0.0005 || a >= to - 0.0005) continue
          r = a - t
          printf "\n%s --> %s\nLine\n", stamp(r), stamp(b - t)
        }}
      }}';;
esac"#,
        cues.display()
    );
    let empty = r#"{"index":5,"codec_name":"subrip","codec_type":"subtitle"},
        {"index":6,"codec_name":"subrip","codec_type":"subtitle","tags":{"NUMBER_OF_FRAMES":"900"}},{"index":4,"#;
    let probed = FILM.replace("5400.0", &format!("{length:.1}")).replace(r#"{"index":4,"#, empty);
    let tools = StandIns::install(&h, &probed, &ffmpeg);
    let id = film.info_hash.id().to_hex();
    h.swarm.set_rate(100 * GIB);
    post(&h, "/api/play", json!({ "ref": magnet_link(&film) })).await;
    written(&h.play_folder(&film).join("film/Film (2024).mkv"), 4 * super::MIB);
    h.until("done", |jobs| jobs[0].status.name() == "done").await;

    for piece in 0..(length / 30.0).ceil() as u32 {
        let start = f64::from(piece) * 30.0;
        let mut scores = vec![Some(10u8); 1875];
        let frame = |s: f64| (((s - start) / 0.016).round() as i64).clamp(0, 1875) as usize;
        for &(a, b) in &lines {
            let (lo_s, hi_s) = (a + 2.0, b + 2.0);
            if hi_s <= start || lo_s >= start + 30.0 {
                continue;
            }
            let (lo, hi) = (frame(lo_s.max(start)), frame(hi_s.min(start + 30.0)));
            for score in &mut scores[lo..hi] {
                *score = Some(240);
            }
        }
        super::super::media::sync::keep_heard(&h.running.ctx, film.info_hash.id(), 0, 1, piece, scores);
    }

    let path = format!("/api/subtitles/sync?id={id}&file=0&at=300&stream=3");
    let answer = sync_once_heard(&h, &path).await;
    assert_eq!(answer["state"], "synced", "{answer}");
    let part = answer["parts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|part| part["from"].as_f64().unwrap() <= 300.0 && 300.0 <= part["to"].as_f64().unwrap())
        .unwrap_or_else(|| panic!("no part at 300: {answer}"));
    assert!((part["shift"].as_f64().unwrap() - 2.0).abs() < 0.15, "{part}");

    let on_disk = h.play_folder(&film).join("film/Film (2024).mkv").display().to_string();
    let parts = std::fs::read_to_string(tools.dir.join("parts")).unwrap();
    let files: Vec<&str> = parts.lines().filter(|line| line.starts_with("file ")).collect();
    assert!(!files.is_empty() && files.iter().all(|file| *file == format!("file 'file:{on_disk}'")), "{parts}");

    let before = tools.calls().len();
    let (status, again) = get(&h, &path).await;
    assert_eq!(status, 200, "{again}");
    assert_eq!(again["state"], "synced", "{again}");
    assert_eq!(tools.calls().len(), before, "the lines are kept, not read again");

    let empty = sync_once_heard(&h, &format!("/api/subtitles/sync?id={id}&file=0&at=300&stream=5")).await;
    assert_eq!(empty["state"], "nomatch", "a track without lines cannot be timed: {empty}");
    let quiet = sync_once_heard(&h, &format!("/api/subtitles/sync?id={id}&file=0&at=300&stream=6")).await;
    assert_eq!(quiet["state"], "unsure", "its lines come later: {quiet}");

    let picture = get(&h, &format!("/api/subtitles/sync?id={id}&file=0&at=300&stream=4")).await;
    assert_eq!(error(&picture), (400, "usage", "stream 4 of Film (2024).mkv holds pictures, not text"), "{picture:?}");
    let unknown = get(&h, &format!("/api/subtitles/sync?id={id}&file=0&at=300&stream=9")).await;
    assert_eq!(error(&unknown), (404, "not_found", "Film (2024).mkv has no subtitle track at stream 9"), "{unknown:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sync_question_needs_a_place_and_one_subtitle() {
    let h = Harness::new();
    let id = "ab".repeat(20);
    let path = |query: &str| format!("/api/subtitles/sync?id={id}&file=0{query}");
    let asked = [
        path("&online=fake-spa-1"),
        path("&at=-1&online=fake-spa-1"),
        path("&at=NaN&online=fake-spa-1"),
        path("&at=0"),
        path("&at=0&online=fake-spa-1&track=1"),
        path("&at=0&stream=3&track=1"),
        path("&at=0&online=fake-spa-1&stream=3"),
        path("&at=0&online=fake-spa-1&track=1&stream=3"),
    ];
    for query in &asked {
        let (status, body) = get(&h, query).await;
        assert_eq!((status, body["error"]["code"].as_str()), (400, Some("usage")), "GET {query}");
    }
    let missing = get(&h, &path("&at=0")).await;
    assert_eq!(error(&missing).2, "give online, track or stream, naming the subtitle");
    let both = get(&h, &path("&at=0&online=fake-spa-1&track=1")).await;
    assert_eq!(error(&both).2, "give only one of online, track and stream");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_videos_recap_intro_and_credits_are_asked_for_once() {
    let h = Harness::new();
    let span = |start: f64, end: f64| json!({ "start": start, "end": end });
    let segments = json!({ "recap": span(0.0, 30.0), "intro": span(60.0, 120.0), "credits": span(540.0, 600.0) });
    assert_eq!(get(&h, "/api/segments?video=tt0903747:1:1").await, (200, segments.clone()));
    assert_eq!(get(&h, "/api/segments?video=tt0903747:1:1").await, (200, segments));
    get(&h, "/api/segments?video=tt1727587").await;
    let asked: Vec<String> = h.outside.segments.asked().iter().map(ToString::to_string).collect();
    assert_eq!(asked, ["tt0903747:1:1", "tt1727587"], "an answer is kept");

    let refused = [get(&h, "/api/segments").await, get(&h, "/api/segments?video=breaking-bad").await];
    let refused: Vec<(u16, &str)> = refused.iter().map(error).map(|(status, code, _)| (status, code)).collect();
    assert_eq!(refused, [(400, "usage"), (404, "invalid_ref")]);
}

/// What has arrived of file 1 of a download.
async fn pieces(h: &Harness, id: &str) -> String {
    let (status, body) = get(h, &format!("/api/pieces?id={id}&file=1")).await;
    assert_eq!(status, 200, "{body}");
    body["pieces"].as_str().unwrap().to_string()
}

/// The answer to asking for a picture of file 1 of a download at `second`.
async fn thumbnail(h: &Harness, id: &str, second: u32) -> (u16, Value) {
    get(h, &format!("/api/thumbnail?id={id}&file=1&t={second}")).await
}

/// The index of a character of a 200-run piece string as a second of a 5400-second film.
fn second_of(run: usize) -> u32 {
    (run * 5400 / 200) as u32
}

// Its ffmpeg and ffprobe stand-ins are shell scripts.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn the_player_sees_which_parts_of_a_file_have_arrived_and_gets_pictures_only_of_those() {
    let h = Harness::new();
    let tools = StandIns::install(&h, FILM, "printf 'a jpeg'");
    // A film large enough that the bytes around one second are a small part of it.
    // The fake swarm lands pieces in an order its ID decides. With this one, the pieces withheld
    // below are all in the film's first third, so both of its ends arrive.
    let film = torrent(99, "film", &[("extras.mkv", GIB), ("film.mkv", 20 * GIB)]);
    h.swarm.publish(film.clone());
    let id = film.info_hash.id().to_hex();
    post(&h, "/api/play", json!({ "ref": magnet_link(&film), "file": 1 })).await;
    assert_eq!(pieces(&h, &id).await, "0".repeat(200), "nothing has arrived");
    let not_read = thumbnail(&h, &id, 60).await;
    assert_eq!(error(&not_read).2, "no picture of film.mkv at 60 s: its tracks have not been read yet");

    // Some pieces never arrive, so the download stops partly done.
    h.swarm.withhold(film.info_hash.id(), 24);
    h.swarm.set_rate(1000 * GIB);
    h.until("all but the withheld pieces arrived", |jobs| jobs[0].progress.verified > 19 * GIB).await;
    get(&h, &format!("/api/media?id={id}&file=1")).await;
    let map = pieces(&h, &id).await;
    assert_eq!(map.len(), 200);
    assert!(map.bytes().all(|b| (b'0'..=b'8').contains(&b)), "{map}");
    let (arrived, missing): (Vec<usize>, Vec<usize>) = (0..200).partition(|&run| map.as_bytes()[run] == b'8');
    assert!(arrived.len() > 150 && !missing.is_empty(), "{map}");
    assert!(map.starts_with('8') && map.ends_with('8'), "{map}");
    let (_, body) = get(&h, &format!("/api/pieces?id={id}&file=1")).await;
    let verified = body["verified"].as_u64().unwrap();
    assert!(verified > 0 && verified < 20 * GIB, "part of the film has arrived, not all of it: {body}");

    // A picture needs the bytes around its second, with room for a bitrate that varies.
    let whole_around =
        (10..190).find(|&run| map[run - 10..run + 10].bytes().all(|b| b == b'8')).expect("a long whole stretch");
    let (status, headers, jpeg) =
        fetch(&h, "GET", &format!("/api/thumbnail?id={id}&file=1&t={}", second_of(whole_around)), &[], "").await;
    assert_eq!((status, jpeg.as_slice()), (200, &b"a jpeg"[..]), "{map}");
    assert!(headers.contains("content-type: image/jpeg\n"), "{headers}");
    let on_disk = h.play_folder(&film).join("film/film.mkv").display().to_string();
    assert_eq!(
        tools.calls().last().unwrap(),
        &format!(
            "ffmpeg -v error -nostdin -ss {}.000 -i file:{on_disk} -frames:v 1 -an -sn -dn -vf scale=240:-2 -q:v 5 \
             -f mjpeg pipe:1",
            second_of(whole_around)
        ),
        "ffmpeg reads the file on disk, which cannot fetch a piece"
    );
    let made = tools.calls().len();
    let in_a_gap = thumbnail(&h, &id, second_of(missing[0])).await;
    assert_eq!(
        error(&in_a_gap),
        (
            404,
            "not_found",
            &*format!("no picture of film.mkv at {} s: that part has not downloaded yet", second_of(missing[0]))
        )
    );
    let again =
        fetch(&h, "GET", &format!("/api/thumbnail?id={id}&file=1&t={}", second_of(whole_around)), &[], "").await;
    assert_eq!(again.2, jpeg);
    assert_eq!(tools.calls().len(), made, "a gap runs nothing, and a picture made once is kept");
    let refused = [
        thumbnail(&h, &id, 5400).await,
        get(&h, &format!("/api/thumbnail?id={id}&file=1")).await,
        get(&h, &format!("/api/pieces?id={id}&file=0")).await,
    ];
    let refused: Vec<(u16, &str)> = refused.iter().map(error).map(|(status, code, _)| (status, code)).collect();
    assert_eq!(refused, [(404, "not_found"), (400, "usage"), (404, "not_found")]);

    // ffmpeg can draw a frame from damaged bytes and only complain. That is no picture.
    StandIns::install(&h, FILM, "printf 'a jpeg'; echo 'error while decoding MB 4 11' >&2");
    let other = (10..190).rev().find(|&run| map[run - 10..run + 10].bytes().all(|b| b == b'8')).unwrap();
    assert_ne!(other, whole_around);
    assert_eq!(thumbnail(&h, &id, second_of(other)).await.0, 404);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_finished_file_has_every_part_without_asking_the_engine() {
    let h = Harness::new();
    h.swarm.set_rate(100 * GIB);
    let film = torrent(70, "film", &[("film.mkv", 4 * super::MIB)]);
    h.swarm.publish(film.clone());
    let id = film.info_hash.id().to_hex();
    post(&h, "/api/play", json!({ "ref": magnet_link(&film) })).await;
    written(&h.play_folder(&film).join("film/film.mkv"), 4 * super::MIB);
    h.until("done", |jobs| jobs[0].status.name() == "done").await;
    assert_eq!(
        get(&h, &format!("/api/pieces?id={id}&file=0")).await,
        (200, json!({ "pieces": "8".repeat(200), "verified": 4 * super::MIB }))
    );
}

fn lines(body: &[u8]) -> Vec<Value> {
    String::from_utf8(body.to_vec()).unwrap().lines().map(|line| serde_json::from_str(line).unwrap()).collect()
}

impl Page {
    /// The next line of an NDJSON answer, one to a chunk.
    async fn line(&mut self) -> Option<Value> {
        let chunk = tokio::time::timeout(Duration::from_secs(10), self.chunk()).await.expect("a line arrives")?;
        Some(serde_json::from_slice(&chunk).unwrap())
    }
}

async fn gone_from_the_engine(h: &Harness, ids: &[torrential_core::TorrentId]) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let mut held = Vec::new();
        for id in ids {
            let id = *id;
            held.push(h.running.ctx.engine.ask(move |e| e.file_progress(id)).await.is_ok());
        }
        if !held.contains(&true) {
            return true;
        }
        if Instant::now() > deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn write(path: &Path) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, b"payload").unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_title_plays_from_the_first_of_its_sources_that_starts_and_cleans_up_the_rest() {
    let (h, night) = titles::night();
    let mut page = Page::open(&h).await;
    page.send("POST", "/api/title/play", &["Content-Type: application/json"], r#"{"video":"tt0063350"}"#).await;
    let (status, headers) = page.head().await;
    assert_eq!(status, 200);
    assert!(headers.contains("content-type: application/x-ndjson\n"), "{headers}");
    let mut steps = Vec::new();
    let mut playing = Value::Null;
    while let Some(line) = page.line().await {
        steps.push(titles::step(&line));
        if line["type"] == "playing" {
            playing = line;
        }
    }
    assert_eq!(
        steps,
        [
            "resolved tt0063350 Night of the Living Dead",
            "searched 4",
            "trying 1 of 4 Night.of.the.Living.Dead.1968.1080p.WEB.x264",
            "check file_list",
            "check start",
            "check first_bytes",
            r#"skipped a3a3a3 {"reason":"no_data","waited_s":1,"text":"no data arrived in 1s"}"#,
            "trying 2 of 4 night_of_the_living_dead",
            "check file_list",
            "check start",
            "check first_bytes",
            "playing tt0063350 a4a4a4 file 0 at null",
        ]
    );
    let id = night[3].info_hash.id().to_hex();
    let keys = |v: &Value| v.as_object().unwrap().keys().cloned().collect::<std::collections::BTreeSet<String>>();
    assert_eq!(keys(&playing), ["hears", "play", "release", "resume_at", "type", "video"].map(String::from).into());
    let play_keys: Vec<String> = keys(&playing["play"]).into_iter().collect();
    assert_eq!(
        play_keys,
        ["files", "id", "job", "name", "subtitles", "total_size", "video"],
        "the shape POST /api/play answers"
    );
    assert_eq!(
        json!([playing["release"]["span"], playing["play"]["video"], playing["play"]["subtitles"][0]["path"]]),
        json!([
            "film",
            { "index": 0, "path": "night_of_the_living_dead.mp4", "size": 700 << 20,
              "url": format!("/{id}/0/night_of_the_living_dead.mp4"), "offset": 0 },
            "night_of_the_living_dead.srt"
        ])
    );

    let tried: Vec<_> = night[..3].iter().map(|t| t.info_hash.id()).collect();
    assert!(gone_from_the_engine(&h, &tried).await, "no file list probe or trial is left in the engine");
    let (_, jobs) = get(&h, "/api/jobs").await;
    let listed: Vec<Value> = jobs["jobs"].as_array().unwrap().iter().map(|j| json!([j["id"], j["title"]])).collect();
    assert_eq!(listed, [json!([id, { "title": "tt0063350", "span": "film", "release": id }])]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_title_play_whose_download_goes_before_its_video_is_served_fails_with_the_sources_it_tried() {
    use super::super::owner::plays::Destination;
    use super::super::titles::attempt::{self, PlayTitle};
    use torrential_core::Player;
    use torrential_core::protocol::Request;
    let (h, night) = titles::night();
    let ask = PlayTitle {
        video: "tt0063350".parse().unwrap(),
        pin: None,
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
    let outcome = attempt::run(&h.running.ctx, ask, |_| {}).await;
    h.changes(Request::Remove { refs: vec![prefix(&night[3])], delete: false }).await.unwrap();
    let line = super::super::web::titles::last(&h.running.ctx, outcome).await;
    let tried: Vec<Value> = line["tried"].as_array().unwrap().iter().map(|t| t["reason"]["reason"].clone()).collect();
    assert_eq!(json!([line["type"], tried]), json!(["failed", ["no_data"]]));
}

#[tokio::test(flavor = "multi_thread")]
async fn closing_the_connection_while_a_source_sends_nothing_pauses_its_download_and_keeps_what_it_wrote() {
    let (h, night) = titles::night();
    let third = h.play_folder(&night[2]).join("Night.of.the.Living.Dead.1968.1080p.WEB.x264");
    let body = json!({ "video": "tt0063350", "source": night[2].info_hash.id().to_hex() }).to_string();
    let mut page = Page::open(&h).await;
    page.send("POST", "/api/title/play", &["Content-Type: application/json"], &body).await;
    assert_eq!(page.head().await.0, 200);
    while let Some(line) = page.line().await {
        if line == json!({ "type": "check", "check": "first_bytes" }) {
            break;
        }
    }
    write(&third.join("Night.1968.1080p.mp4"));
    assert_eq!(h.status().await.len(), 1, "the trial's download runs");
    drop(page);
    h.until("the trial is paused", |jobs| jobs[0].status.name() == "paused").await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(h.states().await, ["paused"]);
    assert_eq!(std::fs::read(third.join("Night.1968.1080p.mp4")).unwrap(), b"payload");
}

#[tokio::test(flavor = "multi_thread")]
async fn where_a_person_stopped_shows_on_every_connection_and_decides_what_comes_next() {
    use torrential_core::protocol::{Request, Response};
    let h = Harness::new();
    let watch = |video: &str, position: f64, duration: f64| json!({ "video": video, "position": position, "duration": duration });
    let (status, saved) = post(&h, "/api/watched", watch("tt9999901:1:1", 2630.0, 2640.0)).await;
    assert_eq!(status, 200);
    let entry = &saved["watched"];
    assert_eq!(
        json!([entry["video"], entry["position"], entry["duration"], entry["finished"], entry["at"].is_i64()]),
        json!(["tt9999901:1:1", 2630.0, 2640.0, true, true])
    );
    post(&h, "/api/watched", watch("tt0063350", 1834.2, 5760.0)).await;

    let undertow = json!({ "season": 1, "episode": 2, "name": "Undertow", "aired": 1_557_273_600, "has_aired": true, "overview": null, "thumbnail": true });
    let harbor = json!({ "id": "tt9999901", "kind": "series", "name": "Harbor Lights", "year": 2019, "rating": 8.1 });
    let night =
        json!({ "id": "tt0063350", "kind": "film", "name": "Night of the Living Dead", "year": 1968, "rating": 7.8 });
    let (_, home) = get(&h, "/api/home").await;
    assert_eq!(
        home,
        json!({
            "continue": [
                { "title": night, "video": "tt0063350", "episode": null, "resume_at": 1834.2, "duration": 5760.0 },
                { "title": harbor, "video": "tt9999901:1:2", "episode": undertow, "resume_at": null, "duration": null },
            ],
            "saved": [],
        })
    );
    let Response::Home { home: socket } = h.ask(Request::Home).await else { panic!("the socket answers home") };
    assert_eq!(serde_json::to_value(socket).unwrap(), home, "the terminal UI reads the home the web app reads");
    let (_, page) = get(&h, "/api/title?id=tt9999901").await;
    assert_eq!(
        json!([
            page["name"],
            page["saved"],
            page["watched"][0]["video"],
            page["watched"][0]["finished"],
            page["next"],
            page["downloads"]
        ]),
        json!(["Harbor Lights", false, "tt9999901:1:1", true, { "video": "tt9999901:1:2", "resume_at": null }, []])
    );

    assert_eq!(post(&h, "/api/watched/forget", json!({ "video": "tt0063350" })).await, (200, json!({})));
    post(&h, "/api/watched", watch("tt9999901:2:1", 600.0, 2640.0)).await;
    assert_eq!(
        post(&h, "/api/watched/forget", json!({ "video": "tt9999901:2:1", "series": true })).await,
        (200, json!({}))
    );
    let (_, page) = get(&h, "/api/title?id=tt9999901").await;
    assert_eq!(page["watched"], json!([]), "forgetting an episode with its series forgets every season");
    post(&h, "/api/watched", watch("tt9999901:1:1", 2630.0, 2640.0)).await;
    let (status, saved) = post(&h, "/api/watched", watch("tt0063350", 4.0, 5760.0)).await;
    assert_eq!((status, &saved["kept"]), (200, &json!(true)));
    let (_, page) = get(&h, "/api/title?id=tt0063350").await;
    assert_eq!(
        json!([page["watched"], page["next"]]),
        json!([[], { "video": "tt0063350", "resume_at": null }]),
        "a forgotten film starts over, and a place in its first seconds is not kept"
    );
    post(&h, "/api/watched", watch("tt0063350", 1834.2, 5760.0)).await;

    post(&h, "/api/watched", watch("tt9999901:2:1", 2639.0, 2640.0)).await;
    let (_, page) = get(&h, "/api/title?id=tt9999901").await;
    assert_eq!(page["next"], Value::Null, "2x2 has not aired, so nothing comes after 2x1");
    post(&h, "/api/watched", watch("tt0063350", 5750.0, 5760.0)).await;
    assert_eq!(
        get(&h, "/api/home").await.1["continue"],
        json!([]),
        "a finished film and a caught up series are left out"
    );

    assert_eq!(
        post(&h, "/api/library", json!({ "title": "tt0063350", "saved": true })).await,
        (200, json!({ "saved": true }))
    );
    assert_eq!(get(&h, "/api/home").await.1["saved"], json!([night]));
    assert_eq!(get(&h, "/api/title?id=tt0063350").await.1["saved"], json!(true));
    assert_eq!(
        post(&h, "/api/library", json!({ "title": "tt0063350", "saved": false })).await,
        (200, json!({ "saved": false }))
    );
    assert_eq!(get(&h, "/api/home").await.1["saved"], json!([]));

    let refused = [
        post(&h, "/api/watched", json!({ "video": "tt0063350", "position": -1.0, "duration": null })).await,
        post(&h, "/api/watched", json!({ "video": "night", "position": 1.0, "duration": null })).await,
    ];
    assert_eq!(refused.iter().map(|r| error(r).0).collect::<Vec<_>>(), [400, 400]);
}

/// Signs bo in as a viewer, and answers the cookie their browser sends.
fn viewer(h: &Harness) -> String {
    use sha2::Digest;
    let conn = rusqlite::Connection::open(h.dir.path().join("state.db")).unwrap();
    let hash: [u8; 32] = sha2::Sha256::digest([0xb0; 32]).into();
    conn.execute_batch(
        "INSERT INTO users (id, name, password, role, added_at, password_at) VALUES ('bo', 'bo', '', 'viewer', 1, 1)",
    )
    .unwrap();
    conn.execute(
        "INSERT INTO sessions (id, user, token_hash, remember, added_at, seen_at) VALUES ('bo', 'bo', ?1, 1, ?2, ?2)",
        rusqlite::params![hash.as_slice(), torrential_core::time::now()],
    )
    .unwrap();
    format!("Cookie: torrential_session={}", "b0".repeat(32))
}

/// A request from the browser that sends `cookie`.
async fn send_as(h: &Harness, cookie: &str, method: &str, path: &str, body: Option<Value>) -> Value {
    let page = Page(Page::stranger(h, Ipv4Addr::LOCALHOST).await.0, Some(cookie.to_string()));
    let body = body.map(|body| body.to_string()).unwrap_or_default();
    let (status, _, body) = exchange(page, method, path, &["Content-Type: application/json"], &body).await;
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));
    serde_json::from_slice(&body).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn two_people_on_one_film_keep_their_own_places_and_a_viewer_sees_only_their_downloads() {
    let h = Harness::new();
    let bo = viewer(&h);
    let (film, other) = (torrent(76, "night", &[("Night.mkv", GIB)]), torrent(77, "other", &[("Other.mkv", GIB)]));
    h.swarm.publish(film.clone());
    h.swarm.publish(other.clone());
    let (_, played) = post(&h, "/api/play", json!({ "ref": magnet_link(&film) })).await;
    post(&h, "/api/play", json!({ "ref": magnet_link(&other) })).await;
    let joined = send_as(&h, &bo, "POST", "/api/play", Some(json!({ "ref": prefix(&film) }))).await;
    let id = played["job"]["id"].clone();
    assert_eq!(joined["job"]["id"], id, "both play one download");

    let at = |position: f64| json!({ "video": "tt0063350", "position": position, "duration": 5760.0, "starts": true });
    assert_eq!(post(&h, "/api/watched", at(600.0)).await.1["kept"], json!(true));
    assert_eq!(send_as(&h, &bo, "POST", "/api/watched", Some(at(1800.0))).await["kept"], json!(true));
    let resume = |home: Value| home["continue"].as_array().unwrap().iter().map(|c| c["resume_at"].clone()).collect();
    let ada_home = || async { resume(get(&h, "/api/home").await.1) };
    let bo_home = || async { resume(send_as(&h, &bo, "GET", "/api/home", None).await) };
    assert_eq!((ada_home().await, bo_home().await), (vec![json!(600.0)], vec![json!(1800.0)]));

    let conn = rusqlite::Connection::open(h.dir.path().join("state.db")).unwrap();
    let mut players = conn.prepare("SELECT user, first FROM job_users WHERE job = ?1 ORDER BY user").unwrap();
    let players: Vec<(String, bool)> = players
        .query_map([id.as_str().unwrap()], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(players, [("ada".into(), true), ("bo".into(), false)]);

    let ids = |jobs: &Value| jobs.as_array().unwrap().iter().map(|job| job["id"].clone()).collect::<Vec<_>>();
    assert_eq!(ids(&get(&h, "/api/jobs").await.1["jobs"]).len(), 2, "the admin sees every download");
    assert_eq!(ids(&send_as(&h, &bo, "GET", "/api/jobs", None).await["jobs"]), std::slice::from_ref(&id));
    let mut events = Page(Page::stranger(&h, Ipv4Addr::LOCALHOST).await.0, Some(bo.clone()));
    events.send("GET", "/api/events", &[], "").await;
    assert_eq!(events.head().await.0, 200);
    assert_eq!(ids(&events.event().await["jobs"]), [id], "the viewer's events start with their downloads");

    assert_eq!(send_as(&h, &bo, "POST", "/api/history/clear", Some(json!({}))).await, json!({}));
    assert_eq!((ada_home().await, bo_home().await), (vec![json!(600.0)], vec![]));
    assert_eq!(ids(&send_as(&h, &bo, "GET", "/api/jobs", None).await["jobs"]), Vec::<Value>::new());
    assert_eq!(h.status().await.len(), 2, "clearing history deletes no download");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_viewer_is_refused_every_admin_route_and_no_one_else_sees_their_incognito_play() {
    let h = Harness::new();
    let bo = viewer(&h);
    let (film, hidden) = (torrent(78, "night", &[("Night.mkv", GIB)]), torrent(79, "hidden", &[("Hidden.mkv", GIB)]));
    h.swarm.publish(film.clone());
    h.swarm.publish(hidden.clone());
    let (_, played) = post(&h, "/api/play", json!({ "ref": magnet_link(&film) })).await;
    let incognito = json!({ "ref": magnet_link(&hidden), "incognito": "b1" });
    let theirs = send_as(&h, &bo, "POST", "/api/play", Some(incognito)).await;
    let (film, hidden) = (played["job"]["id"].clone(), theirs["job"]["id"].clone());

    let ids = |jobs: &Value| jobs.as_array().unwrap().iter().map(|job| job["id"].clone()).collect::<Vec<_>>();
    assert_eq!(ids(&send_as(&h, &bo, "GET", "/api/jobs", None).await["jobs"]), std::slice::from_ref(&hidden));
    assert_eq!(ids(&get(&h, "/api/jobs").await.1["jobs"]), std::slice::from_ref(&film));
    let (status, storage) = get(&h, "/api/storage").await;
    let names: Vec<&Value> = storage["by_user"].as_array().unwrap().iter().map(|share| &share["name"]).collect();
    assert_eq!((status, names), (200, vec![&json!("ada"), &json!("bo")]));
    assert_eq!(
        storage["played_by"],
        json!({ film.as_str().unwrap(): ["ada"] }),
        "no one learns who plays in incognito"
    );

    let refs = json!({ "refs": [film] }).to_string();
    let routes = [
        ("GET", "/api/admin/users", String::new()),
        (
            "POST",
            "/api/admin/users/add",
            json!({ "name": "cy", "password": "battery staple horse", "role": "admin" }).to_string(),
        ),
        ("POST", "/api/admin/users/password", json!({ "name": "ada", "password": "battery staple horse" }).to_string()),
        ("POST", "/api/admin/users/remove", json!({ "name": "ada" }).to_string()),
        ("POST", "/api/get", json!({ "ref": magnet_link(&torrent(80, "more", &[("More.mkv", GIB)])) }).to_string()),
        ("GET", "/api/storage", String::new()),
        ("POST", "/api/pause", refs.clone()),
        ("POST", "/api/resume", refs.clone()),
        ("POST", "/api/remove", refs),
        ("GET", "/api/admin/live", String::new()),
        ("GET", "/api/admin/plays", String::new()),
        ("POST", "/api/admin/plays/delete", json!({ "id": "1" }).to_string()),
        ("GET", "/api/admin/watching", String::new()),
        ("GET", "/api/admin/alerts", String::new()),
        ("POST", "/api/admin/alerts/dismiss", json!({ "id": "ada" }).to_string()),
    ];
    for (method, path, body) in routes {
        let page = Page(Page::stranger(&h, Ipv4Addr::LOCALHOST).await.0, Some(bo.clone()));
        let (status, _, body) = exchange(page, method, path, &["Content-Type: application/json"], &body).await;
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(error(&(status, body)), (403, "admin_only", "only an admin can do this"), "{method} {path}");
    }
    assert_eq!(h.status().await.len(), 2, "nothing a viewer asked of an admin route happened");
}

/// A signed-in admin's browser reports a film playing, buffering and closed: the admin's live list
/// follows each beat, and the play log answers one finished play with its stall and looked-up name.
#[tokio::test(flavor = "multi_thread")]
async fn a_play_reported_through_playing_buffering_and_closed_shows_live_and_in_the_log() {
    let h = Harness::new();
    async fn announce(h: &Harness, state: &str, position: f64) {
        let headers = [
            "Content-Type: application/json",
            "User-Agent: Mozilla/5.0 (X11; Linux x86_64; rv:133.0) Gecko/20100101 Firefox/133.0",
        ];
        let body = json!({
            "video": "tt0063350",
            "tab": "a1",
            "state": state,
            "position": position,
            "duration": 5760.0,
            "incognito": null,
        })
        .to_string();
        let (status, _, body) = fetch(h, "POST", "/api/playing", &headers, &body).await;
        assert_eq!((status, serde_json::from_slice::<Value>(&body).unwrap()), (200, json!({})));
    }

    announce(&h, "playing", 0.0).await;
    let (status, live) = get(&h, "/api/admin/live").await;
    assert_eq!(status, 200);
    let streams = live["streams"].as_array().unwrap();
    assert_eq!(streams.len(), 1);
    let playing = streams[0].clone();
    assert_eq!(playing["person"], json!("ada"));
    assert_eq!(playing["screen"], json!("Firefox on Linux"));
    assert_eq!(playing["what"], json!({ "title": "tt0063350", "name": "Night of the Living Dead", "detail": "1968" }));
    assert_eq!(playing["state"], json!("playing"));
    assert_eq!((&playing["position"], &playing["duration"]), (&json!(0.0), &json!(5760.0)));
    let since = playing["since"].as_i64().unwrap();
    assert!(since > 0);
    assert!(!playing["id"].as_str().unwrap().is_empty());

    // Enough real time playing for the play to count as watched, so a flush keeps it.
    tokio::time::sleep(Duration::from_millis(5_500)).await;
    announce(&h, "playing", 5.0).await;
    announce(&h, "buffering", 5.0).await;
    let (_, live) = get(&h, "/api/admin/live").await;
    let streams = live["streams"].as_array().unwrap();
    assert_eq!(streams.len(), 1);
    let buffering = &streams[0];
    assert_eq!(buffering["id"], playing["id"]);
    assert_eq!(buffering["state"], json!("buffering"));
    assert_eq!(buffering["position"], json!(5.0));
    assert!(buffering["since"].as_i64().unwrap() > since, "the state's start moved with the beat");

    announce(&h, "closed", 5.0).await;
    assert_eq!(get(&h, "/api/admin/live").await, (200, json!({ "streams": [] })));

    let (status, plays) = get(&h, "/api/admin/plays").await;
    assert_eq!(status, 200);
    let rows = plays["plays"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row["person"], json!("ada"));
    assert_eq!(row["what"], json!({ "title": "tt0063350", "name": "Night of the Living Dead", "detail": "1968" }));
    assert_eq!(row["screen"], json!("Firefox on Linux"));
    assert_eq!((&row["position"], &row["duration"]), (&json!(5.0), &json!(5760.0)));
    assert_eq!(row["stalls"], json!(1));
    assert_eq!(row["end"], json!({ "how": "stopped" }));
    let watched = row["watched"].as_f64().unwrap();
    assert!((5.0..8.0).contains(&watched), "watched {watched}");
    assert_eq!(plays["next"], Value::Null);
    assert_eq!(plays["totals"]["plays"], json!(1));
    assert_eq!(plays["totals"]["people"], json!(1));
    assert_eq!(plays["totals"]["days"].as_array().unwrap().len(), 1);

    assert_eq!(post(&h, "/api/admin/plays/delete", json!({ "id": "x" })).await.0, 400);
    assert_eq!(post(&h, "/api/admin/plays/delete", json!({ "id": row["id"] })).await, (200, json!({})));
    assert_eq!(get(&h, "/api/admin/plays").await.1["plays"], json!([]));
}

/// A link play is named by its download in both admin live and the play log, and search finds it
/// by that name.
#[tokio::test(flavor = "multi_thread")]
async fn a_link_play_takes_its_downloads_name_and_is_searchable_by_it() {
    let h = Harness::new();
    let film = torrent(84, "Film.mp4", &[("Film.mp4", GIB)]);
    h.swarm.publish(film.clone());
    let (status, played) = post(&h, "/api/play", json!({ "ref": magnet_link(&film) })).await;
    assert_eq!((status, &played["job"]["name"]), (200, &json!("Film.mp4")), "{played}");

    let headers = [
        "Content-Type: application/json",
        "User-Agent: Mozilla/5.0 (X11; Linux x86_64; rv:133.0) Gecko/20100101 Firefox/133.0",
    ];
    let beat = |state: &str, position: f64| {
        json!({
            "video": film.info_hash.id().to_hex(),
            "tab": "link",
            "state": state,
            "position": position,
            "duration": 1000.0,
            "incognito": null,
        })
        .to_string()
    };
    let (status, _, body) = fetch(&h, "POST", "/api/playing", &headers, &beat("playing", 0.0)).await;
    assert_eq!((status, serde_json::from_slice::<Value>(&body).unwrap()), (200, json!({})));

    let (status, live) = get(&h, "/api/admin/live").await;
    assert_eq!(status, 200);
    assert_eq!(
        live["streams"][0]["what"],
        json!({ "title": null, "name": "Film.mp4", "detail": null }),
        "admin/live names the link play by its download"
    );
    let (_, open) = get(&h, "/api/admin/plays").await;
    assert_eq!(open["plays"], json!([]), "a play still open is listed only under admin/live");

    // Enough real time playing for the play to count as watched, so the flush keeps it.
    tokio::time::sleep(Duration::from_millis(5_500)).await;
    for (state, position) in [("playing", 5.0), ("closed", 5.0)] {
        let (status, _, _) = fetch(&h, "POST", "/api/playing", &headers, &beat(state, position)).await;
        assert_eq!(status, 200);
    }

    let (status, found) = get(&h, "/api/admin/plays?q=Film.mp4").await;
    assert_eq!(status, 200);
    let rows = found["plays"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "the play is found by its download's name");
    assert_eq!(rows[0]["what"], json!({ "title": null, "name": "Film.mp4", "detail": null }));
    assert_eq!(found["totals"]["plays"], json!(1));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "fills 200 streams; run with --ignored to time admin/live"]
async fn a_live_list_of_200_streams_answers_within_10_ms() {
    use super::super::accounts::UserId;
    use super::super::titles::play_log::{Heard, State, What};
    use super::super::titles::watching::Screen;
    let h = Harness::new();
    let user = UserId::from("ada");
    for i in 0..200 {
        let video: VideoRef = format!("tt{:07}", 6_335_000 + i % 10).parse().unwrap();
        h.running.ctx.titles.play_log.hear(
            &user,
            &Screen::Tab(format!("tab{i}")),
            Some("Firefox on Linux"),
            Heard { what: What::Title(video), state: State::Playing, position: i as f64, duration: Some(5760.0) },
        );
    }
    let mut timings = Vec::new();
    for _ in 0..5 {
        let started = Instant::now();
        let (status, live) = get(&h, "/api/admin/live").await;
        let elapsed = started.elapsed();
        assert_eq!(status, 200);
        assert_eq!(live["streams"].as_array().unwrap().len(), 200);
        timings.push(elapsed);
    }
    timings.sort();
    let median = timings[timings.len() / 2];
    eprintln!(
        "admin/live with 200 streams: min {:?}, median {:?}, max {:?}",
        timings[0],
        median,
        timings[timings.len() - 1]
    );
    assert!(median < Duration::from_millis(10), "median {median:?} over {:?}", timings);
}

/// The fake catalog's titles kept on this machine, behind a network that drops every packet: no
/// lookup ever answers.
struct Unanswered(catalog_port::Fake);

impl CatalogPort for Unanswered {
    fn online(&self) -> bool {
        true
    }

    fn search<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<Vec<TitleCard>, Error>> {
        Box::pin(std::future::pending())
    }

    fn title<'a>(&'a self, _: &'a TitleId) -> BoxFuture<'a, Result<TitleDetails, Error>> {
        Box::pin(std::future::pending())
    }

    fn kept<'a>(&'a self, id: &'a TitleId) -> BoxFuture<'a, Option<TitleDetails>> {
        self.0.kept(id)
    }

    fn namesakes<'a>(&'a self, _: &'a TitleCard) -> BoxFuture<'a, Result<Vec<TitleCard>, Error>> {
        Box::pin(std::future::pending())
    }

    fn by_person<'a>(&'a self, _: &'a str, _: &'a TitleId) -> BoxFuture<'a, Result<Vec<TitleCard>, Error>> {
        Box::pin(std::future::pending())
    }

    fn anime<'a>(&'a self, _: &'a TitleDetails) -> BoxFuture<'a, Option<Vec<String>>> {
        Box::pin(std::future::pending())
    }

    fn languages<'a>(&'a self, _: &'a TitleDetails, within: Duration) -> BoxFuture<'a, Vec<Language>> {
        Box::pin(async move {
            tokio::time::sleep(within).await;
            Vec::new()
        })
    }

    fn art<'a>(&'a self, _: &'a TitleId, _: ArtKind) -> BoxFuture<'a, Result<Picture, Error>> {
        Box::pin(std::future::pending())
    }

    fn picture_address<'a>(&'a self, id: &'a TitleId, kind: ArtKind) -> BoxFuture<'a, Result<Option<Url>, Error>> {
        self.0.picture_address(id, kind)
    }

    fn browse<'a>(&'a self, _: &'a BrowseRequest) -> BoxFuture<'a, Result<CatalogPage, Error>> {
        Box::pin(std::future::pending())
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn home_answers_at_once_from_the_details_kept_here_when_the_catalog_never_does() {
    use super::super::owner::{Command, Shelving};
    use torrential_core::protocol::{Request, Response};
    use torrential_core::{Kind, Watched};
    let h = Harness::with_titles(std::sync::Arc::new(Unanswered(Default::default())));
    let shelf = &h.running.ctx.titles.shelf;
    let watched = |video: &str, position, at| Watched {
        video: video.parse().unwrap(),
        position,
        duration: Some(5760.0),
        release: None,
        at,
    };
    let ada = "ada".into();
    shelf.watch(&ada, &watched("tt0063350", 1834.2, 30)).unwrap();
    shelf.watch(&ada, &watched("tt1727587", 60.0, 20)).unwrap();
    shelf.watch(&ada, &watched("tt9999901:1:1", 5760.0, 10)).unwrap();
    let sintel = TitleCard {
        id: "tt1727587".parse().unwrap(),
        kind: Kind::Film,
        name: "Sintel".into(),
        year: Some(2010),
        rating: Some(7.4),
    };
    let shelving = Shelving::Save(sintel);
    h.running.ctx.owner.ask(|reply| Command::Library { user: ada, shelving, reply }).await.unwrap();

    let started = Instant::now();
    let home = tokio::time::timeout(Duration::from_secs(10), get(&h, "/api/home")).await.expect("home answers");
    let took = started.elapsed();
    let harbor = json!({ "id": "tt9999901", "kind": "series", "name": "Harbor Lights", "year": 2019, "rating": 8.1 });
    let night =
        json!({ "id": "tt0063350", "kind": "film", "name": "Night of the Living Dead", "year": 1968, "rating": 7.8 });
    let undertow = json!({ "season": 1, "episode": 2, "name": "Undertow", "aired": 1_557_273_600, "has_aired": true, "overview": null, "thumbnail": true });
    assert_eq!(
        home,
        (
            200,
            json!({
                "continue": [
                    { "title": night, "video": "tt0063350", "episode": null, "resume_at": 1834.2, "duration": 5760.0 },
                    { "title": harbor, "video": "tt9999901:1:2", "episode": undertow, "resume_at": null, "duration": null },
                ],
                "saved": [{ "id": "tt1727587", "kind": "film", "name": "Sintel", "year": 2010, "rating": 7.4 }],
            })
        ),
        "Sintel's details are kept nowhere, so it is not listed to go on with"
    );
    assert!(took < Duration::from_secs(2), "home took {took:?}");
    let socket = tokio::time::timeout(Duration::from_secs(10), h.ask(Request::Home)).await.expect("home answers");
    let Response::Home { home: socket } = socket else { panic!("the socket answers home") };
    assert_eq!(serde_json::to_value(socket).unwrap(), home.1);
}

#[tokio::test(flavor = "multi_thread")]
async fn names_come_from_the_copy_kept_here_when_the_catalog_never_answers_or_else_the_imdb_id() {
    let h = Harness::with_titles(std::sync::Arc::new(Unanswered(Default::default())));
    let videos: Vec<VideoRef> = ["tt0063350", "tt9999901:1:2", "tt1727587", "tt1727587:2:3"]
        .iter()
        .map(|video| video.parse().unwrap())
        .collect();
    let started = Instant::now();
    let names = tokio::time::timeout(Duration::from_secs(10), h.running.ctx.titles.names(videos.clone()))
        .await
        .expect("names answer");
    assert!(started.elapsed() < Duration::from_secs(2), "took {:?}", started.elapsed());
    assert_eq!(
        videos.iter().map(|video| names[video].as_str()).collect::<Vec<_>>(),
        ["Night of the Living Dead (1968)", "Harbor Lights S01E02", "tt1727587", "tt1727587 S02E03"]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_position_or_duration_no_video_can_have_is_refused_and_nothing_is_saved() {
    let h = Harness::new();
    let watch = |position: f64, duration: Value| {
        let body = json!({ "video": "tt0063350", "position": position, "duration": duration });
        let h = &h;
        async move {
            let answer = post(h, "/api/watched", body).await;
            let (status, code, message) = error(&answer);
            (status, code.to_string(), message.to_string())
        }
    };
    let usage = |message: &str| (400, "usage".to_string(), message.to_string());
    let refused = [
        watch(-1.0, json!(null)).await,
        watch(3_600_001.0, json!(null)).await,
        watch(1e30, json!(null)).await,
        watch(60.0, json!(-5.0)).await,
        watch(60.0, json!(0.0)).await,
        watch(60.0, json!(3_600_001.0)).await,
        watch(60.0, json!(1e30)).await,
        watch(700.5, json!(600.0)).await,
    ];
    assert_eq!(
        refused,
        [
            usage("position -1 is not a time in a video"),
            usage("position 3600001 is not a time in a video"),
            usage("position 1000000000000000000000000000000 is not a time in a video"),
            usage("duration -5 is not the length of a video"),
            usage("duration 0 is not the length of a video"),
            usage("duration 3600001 is not the length of a video"),
            usage("duration 1000000000000000000000000000000 is not the length of a video"),
            usage("position 700.5 is past the end of a video 600 seconds long"),
        ]
    );
    assert_eq!(get(&h, "/api/title?id=tt0063350").await.1["watched"], json!([]));

    assert_eq!(watch(3_600_000.0, json!(3_600_000.0)).await.0, 200, "1,000 hours is the longest");
    assert_eq!(watch(600.0, json!(600.0)).await.0, 200);
    assert_eq!(watch(0.0, json!(null)).await.0, 200);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_position_is_saved_only_for_a_film_or_an_aired_episode_the_catalog_lists() {
    let h = Harness::new();
    let mut answers = Vec::new();
    for video in ["tt9999901:2:2", "tt9999901:2:3", "tt9999901:9:1", "tt9999901", "tt0063350:1:1"] {
        let answer = post(&h, "/api/watched", json!({ "video": video, "position": 300.0, "duration": 2640.0 })).await;
        let (status, code, message) = error(&answer);
        answers.push((status, code.to_string(), message.to_string()));
    }
    let usage = |message: &str| (400, "usage".to_string(), message.to_string());
    let not_found = |message: &str| (404, "not_found".to_string(), message.to_string());
    assert_eq!(
        answers,
        [
            usage("Harbor Lights S02E02 has not aired: it airs on 2100-01-01"),
            usage("Harbor Lights S02E03 has not aired, and has no air date yet"),
            not_found("S09E01 is not an episode of Harbor Lights"),
            usage("Harbor Lights is a series, so name one of its episodes"),
            not_found("Night of the Living Dead is a film, so it has no S01E01"),
        ],
        "a title play and a saved place check a video the same way"
    );
    let (_, page) = get(&h, "/api/title?id=tt9999901").await;
    assert_eq!(
        (&page["watched"], &page["next"]),
        (&json!([]), &json!({ "video": "tt9999901:1:1", "resume_at": null }))
    );
    assert_eq!(post(&h, "/api/watched", json!({ "video": "tt9999901:2:1", "position": 300.0 })).await.0, 200);
}

#[tokio::test(flavor = "multi_thread")]
async fn titles_their_pictures_and_their_sources_come_from_the_catalog_and_the_search() {
    let (h, _) = titles::night();
    let (_, found) = get(&h, "/api/titles?q=night%20of%20the%20living%20dead").await;
    let cards: Vec<Value> = found["titles"].as_array().unwrap().iter().map(|c| json!([c["id"], c["year"]])).collect();
    assert_eq!(cards, [json!(["tt0063350", 1968]), json!(["tt0100258", 1990])]);
    assert_eq!(get(&h, "/api/titles?q=zzzz").await, (200, json!({ "titles": [] })), "nothing matches");

    let (status, headers, poster) = fetch(&h, "GET", "/api/title/art?id=tt0063350&kind=poster", &[], "").await;
    assert_eq!((status, poster.len()), (200, 67));
    assert!(
        headers.contains("content-type: image/png\n") && headers.contains("cache-control: private, max-age=2592000\n"),
        "{headers}"
    );
    assert_eq!(fetch(&h, "GET", "/api/title/art?id=tt9999901&kind=thumbnail&season=1&episode=1", &[], "").await.0, 200);
    let (status, headers, missing) = fetch(&h, "GET", "/api/title/art?id=tt0100258&kind=poster", &[], "").await;
    assert_eq!((status, missing.len()), (204, 0));
    assert!(!headers.contains("content-length"), "{headers}");
    assert_eq!(fetch(&h, "GET", "/api/title/art?id=tt0063350&kind=trailer", &[], "").await.0, 204);
    assert_eq!(error(&get(&h, "/api/title/art?id=tt0063350&kind=banner").await).0, 400);

    assert_eq!(get(&h, "/api/titles/by?name=someone&not=tt0063350").await, (200, json!({ "titles": [] })));
    assert_eq!(
        error(&get(&h, "/api/titles/by?name=someone").await),
        (400, "usage", "the request has no not parameter")
    );
    assert_eq!(
        error(&get(&h, "/api/titles/by?name=someone&not=bad").await),
        (404, "invalid_ref", "\"bad\" is not a title ID")
    );

    let listing = "/api/title/sources?video=tt0063350&width=1170&height=2532&scale=3&playback=hevc";
    let (status, headers, body) = fetch(&h, "GET", listing, &[], "").await;
    assert_eq!(status, 200);
    assert!(headers.contains("content-type: application/x-ndjson\n"), "{headers}");
    let done = lines(&body).pop().unwrap();
    let sources: Vec<Value> = done["result"]["releases"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| json!([r["name"], r["span"], r["swarm"]]))
        .collect();
    assert_eq!(
        sources,
        [
            json!(["Night.of.the.Living.Dead.1968.720p.BluRay.x264", "film", "strong"]),
            json!(["Night.of.the.Living.Dead.1968.DVD9", "film", "strong"]),
            json!(["Night.of.the.Living.Dead.1968.1080p.WEB.x264", "film", "strong"]),
            json!(["night_of_the_living_dead", "film", "strong"]),
        ]
    );
    let profile = &done["result"]["query"]["profile"];
    assert_eq!(
        (&profile["screen"], &profile["playback"], &profile["player"]),
        (
            &json!({ "value": "720p", "source": "viewer" }),
            &json!({ "value": "hevc", "source": "viewer" }),
            &json!({ "kind": "browser", "playback": "hevc", "measured": "720p" })
        ),
        "a browser on a machine that detected no display ranks for the screen it measured"
    );
    assert_eq!(error(&get(&h, "/api/title/sources?video=tt9999901:2:2").await).0, 400, "it has not aired");

    let (_, _, raw) = search(&h, json!({ "q": "night" })).await;
    let raw = lines(&raw).pop().unwrap();
    let raw = &raw["result"]["releases"][0];
    assert!(raw.get("span").is_none() && raw.get("swarm").is_none(), "a torrent search names no span or swarm");
    assert_eq!(
        error(&post(&h, "/api/play", json!({ "ref": "tt0063350" })).await),
        (404, "invalid_ref", "tt0063350 is a film or a series, not a torrent")
    );
    let (_, refused) = post(&h, "/api/play", json!({ "ref": "tt0063350" })).await;
    assert_eq!(refused["error"]["hint"], json!("play a film or a series with POST /api/title/play"));
}

#[tokio::test(flavor = "multi_thread")]
async fn without_ffmpeg_the_browser_passes_over_a_matroska_film_that_a_media_player_plays() {
    use torrential_core::protocol::{Request, Response, TitleRequest};
    let film = torrent(0xb1, "Night.of.the.Living.Dead.1968.1080p.BluRay.x264", &[("Night.1968.1080p.mkv", 2 * GIB)]);
    let catalog = vec![titles::listed(&film, "archive.org", None)];
    let script = vec![fake::Source::answers("archive.org", 0)];
    let h = Harness::with_search(fake::Search::scripted(catalog, script, Default::default()));
    h.swarm.publish(film.clone());
    h.swarm.set_rate(GIB);
    let ask = r#"{"video":"tt0063350"}"#;
    let (status, _, body) = fetch(&h, "POST", "/api/title/play", &["Content-Type: application/json"], ask).await;
    let steps: Vec<String> = lines(&body).iter().map(titles::step).collect();
    let skipped = r#"b1b1b1 {"reason":"unplayable","container":"mkv","text":"its .mkv file needs ffmpeg, which is not installed"}"#;
    assert_eq!(
        (status, steps),
        (
            200,
            vec![
                "resolved tt0063350 Night of the Living Dead".to_string(),
                "searched 1".into(),
                "trying 1 of 1 Night.of.the.Living.Dead.1968.1080p.BluRay.x264".into(),
                "check file_list".into(),
                format!("skipped {skipped}"),
                format!(
                    "failed no_source: no source of Night of the Living Dead (1968) plays in the browser without \
                     ffmpeg {:?}",
                    [skipped]
                ),
            ]
        )
    );

    let video = "tt0063350".parse().unwrap();
    let Response::PlayTitle { reply, title } =
        h.ask_cli(Request::PlayTitle(TitleRequest { video, source: None })).await
    else {
        panic!("the command line's play answers a title")
    };
    let streams: Vec<&str> = reply.streams.iter().map(|s| s.path.as_str()).collect();
    assert_eq!((reply.job.id, streams, title.tried), (film.info_hash.id(), vec!["Night.1968.1080p.mkv"], vec![]));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_screen_measured_in_part_or_without_pixels_is_refused() {
    let (h, _) = titles::night();
    assert_eq!(
        error(&get(&h, "/api/title/sources?video=tt0063350&width=1170&playback=hevc").await),
        (400, "usage", "a viewer needs all of width, height, scale, and playback")
    );
    assert_eq!(
        error(&get(&h, "/api/title/sources?video=tt0063350&h264=hardware&hevc=software").await),
        (400, "usage", "how a browser decodes needs all of h264, hevc, and av1")
    );
    let flat = json!({ "width": 1170, "height": 2532, "scale": 0, "playback": "hevc" });
    assert_eq!(
        error(&post(&h, "/api/title/play", json!({ "video": "tt0063350", "viewer": flat })).await),
        (400, "usage", "scale 0 is not a number of device pixels to a CSS pixel")
    );
    let dark = json!({ "width": 0, "height": 2160, "scale": 1, "playback": "hevc" });
    assert_eq!(
        error(&post(&h, "/api/title/play", json!({ "video": "tt0063350", "viewer": dark })).await),
        (400, "usage", "a 0x2160 screen has no pixels")
    );
}

/// The releases `GET /api/title/sources` lists for `video`, each with why it failed lately.
async fn listed_sources(h: &Harness, video: &str) -> Vec<(String, Value)> {
    let (status, _, body) = fetch(h, "GET", &format!("/api/title/sources?video={video}"), &[], "").await;
    let done = lines(&body).pop().unwrap();
    assert_eq!((status, &done["type"]), (200, &json!("done")));
    let releases = done["result"]["releases"].as_array().unwrap().iter();
    releases.map(|r| (r["name"].as_str().unwrap().to_string(), r["failed"].clone())).collect()
}

/// The releases a title play over HTTP tried, in order.
async fn tried_by_play(h: &Harness, video: &str) -> Vec<String> {
    let ask = json!({ "video": video }).to_string();
    let (_, _, body) = fetch(h, "POST", "/api/title/play", &["Content-Type: application/json"], &ask).await;
    let trying = lines(&body).into_iter().filter(|line| line["type"] == "trying");
    trying.map(|line| line["release"]["name"].as_str().unwrap().to_string()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_play_tries_the_sources_whose_file_lists_arrive_and_the_list_then_puts_those_that_failed_last_with_why() {
    use torrential_core::protocol::{Request, Response};
    let (h, night) = titles::night();
    let name = |n: usize| night[n].name.clone();
    let fresh: Vec<(String, Value)> = (0..4).map(|n| (name(n), Value::Null)).collect();
    assert_eq!(listed_sources(&h, "tt0063350").await, fresh);
    assert_eq!(tried_by_play(&h, "tt0063350").await, [name(2), name(3)], "the dead swarm and the disc image wait");

    let after = vec![
        (name(3), Value::Null),
        (name(0), Value::Null),
        (name(1), Value::Null),
        (name(2), json!({ "reason": "no_data", "waited_s": 1, "text": "no data arrived in 1s" })),
    ];
    assert_eq!(listed_sources(&h, "tt0063350").await, after);
    let video = "tt0063350".parse().unwrap();
    let Response::Sources { sources } = h.ask(Request::Sources { video }).await else {
        panic!("the socket answers sources with the releases")
    };
    let socket = sources.result.releases.iter().map(|r| (r.name.clone(), serde_json::to_value(&r.failed).unwrap()));
    assert_eq!(socket.collect::<Vec<_>>(), after, "the command line lists the same order");
    assert_eq!(tried_by_play(&h, "tt0063350").await, [name(3)], "the download that played plays again first");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_web_app_and_the_socket_read_the_same_title_page() {
    use torrential_core::protocol::{Request, Response};
    let h = Harness::new();
    post(&h, "/api/watched", json!({ "video": "tt0063350", "position": 60.0, "duration": 5760.0 })).await;
    let (status, page) = get(&h, "/api/title?id=tt0063350").await;
    let Response::Title { title } = h.ask(Request::Title { id: "tt0063350".parse().unwrap() }).await else {
        panic!("the socket answers a title with its page")
    };
    assert_eq!((status, &page), (200, &serde_json::to_value(&title).unwrap()));
    let mut page = page;
    let at = page["watched"][0].as_object_mut().unwrap().remove("at");
    assert!(at.is_some_and(|at| at.is_i64()));
    assert_eq!(
        page,
        json!({
            "id": "tt0063350",
            "kind": "film",
            "name": "Night of the Living Dead",
            "year": 1968,
            "rating": 7.8,
            "synopsis": "Strangers shelter in a farmhouse while the dead walk outside.",
            "genres": ["Horror", "Thriller"],
            "runtime_min": 96,
            "cast": ["Duane Jones", "Judith O'Dea", "Karl Hardman"],
            "countries": ["US"],
            "art": { "poster": true, "background": true, "logo": true },
            "seasons": [],
            "directors": [],
            "writers": [],
            "released": null,
            "awards": null,
            "status": null,
            "country_names": [],
            "trailers": [],
            "tmdb_id": null,
            "tvdb_id": null,
            "saved": false,
            "watched": [{ "video": "tt0063350", "position": 60.0, "duration": 5760.0, "finished": false }],
            "next": { "video": "tt0063350", "resume_at": 60.0 },
            "play_target": { "video": "tt0063350", "resume_at": 60.0 },
            "downloads": []
        })
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn with_title_lookups_off_title_search_says_so_and_torrent_search_still_works() {
    use torrential_search::catalog::CatalogConfig;
    let off = CatalogConfig { online: false, ..CatalogConfig::default() };
    let catalog = std::sync::Arc::new(super::super::titles::catalog_port::Live::new(&off).unwrap());
    let h = Harness::with_titles(catalog);
    assert_eq!(get(&h, "/api/titles?q=night").await, (200, json!({ "titles": [], "offline": true })));
    assert_eq!(
        get(&h, "/api/titles/by?name=Ronald%20D.%20Moore&not=tt32140872").await,
        (200, json!({ "titles": [], "offline": true }))
    );
    assert_eq!(
        error(&get(&h, "/api/titles/by?name=Ronald%20D.%20Moore").await),
        (400, "usage", "the request has no not parameter")
    );
    assert_eq!(
        error(&get(&h, "/api/titles/by?not=tt32140872").await),
        (400, "usage", "the request has no name parameter")
    );
    assert_eq!(
        error(&get(&h, "/api/title?id=tt0063350").await),
        (400, "usage", "title lookups are off in config.yaml, and tt0063350 is not kept on this machine")
    );
    assert_eq!(fetch(&h, "GET", "/api/title/art?id=tt0063350&kind=poster", &[], "").await.0, 204);
    let film = torrent(64, "film", &[("film.mp4", GIB)]);
    h.swarm.publish(film.clone());
    assert_eq!(post(&h, "/api/play", json!({ "ref": magnet_link(&film) })).await.0, 200);
    let (_, jobs) = get(&h, "/api/jobs").await;
    assert!(jobs["jobs"][0].get("title").is_none(), "a download made by playing a torrent names no title");
    let (status, _, body) = search(&h, json!({ "q": "ubuntu" })).await;
    let done = lines(&body).pop().unwrap();
    assert_eq!(
        (status, &done["type"], &done["result"]["releases"][0]["name"]),
        (200, &json!("done"), &json!("ubuntu-24.04.5-desktop-amd64.iso"))
    );
}

/// A MacBook's panel. In its More Space mode the desktop lays out 1800x1169 at 2x, so a browser
/// measures a frame of 3600x2338, larger than the panel.
const PANEL: Display = Display { width: 3024, height: 1964, hdr: true };
/// An iPhone's screen, as the web app measures it.
const PHONE: &str = "width=1170&height=2532&scale=3&playback=hevc";

/// What the sources listed at `path` for a browser `on` this Mac or a device were ranked for: the
/// screen and the playback, each with where it came from.
async fn listed_for(h: &Harness, on: &On, path: &str) -> (Value, Value) {
    let (status, _, body) = fetch_on(h, on, "GET", path, &[], "").await;
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));
    let profile = lines(&body).pop().unwrap()["result"]["query"]["profile"].clone();
    (profile["screen"].clone(), profile["playback"].clone())
}

/// What the last search of a play was ranked for, as `listed_for` reads it.
fn played_for(h: &Harness) -> (Value, Value) {
    let profile = serde_json::to_value(h.search.ranked_for().expect("the play searched")).unwrap();
    (profile["screen"].clone(), profile["playback"].clone())
}

async fn play_on(h: &Harness, on: &On, ask: Value) -> Vec<Value> {
    let headers = ["Content-Type: application/json"];
    let (status, _, body) = fetch_on(h, on, "POST", "/api/title/play", &headers, &ask.to_string()).await;
    let lines = lines(&body);
    assert_eq!((status, &lines.last().unwrap()["type"]), (200, &json!("playing")), "{lines:#?}");
    lines
}

#[tokio::test(flavor = "multi_thread")]
async fn this_mac_ranks_for_its_own_panel_and_its_browser_for_what_it_decodes_whatever_config_yaml_says() {
    let hevc_hdr = Preferences { playback: Some(Playback::HevcHdr), ..Preferences::default() };
    let (h, _) = titles::night_with(Outside { display: Some(PANEL), preferences: hevc_hdr, ..Outside::default() });
    let scaled = "/api/title/sources?video=tt0063350&width=3600&height=2338&scale=2&playback=h264";
    let mac = (json!({ "value": "1080p", "source": "detected" }), json!({ "value": "h264", "source": "viewer" }));
    assert_eq!(listed_for(&h, &On::Mac, scaled).await, mac);
    let viewer = json!({ "width": 3600, "height": 2338, "scale": 2, "playback": "h264" });
    play_on(&h, &On::Mac, json!({ "video": "tt0063350", "viewer": viewer })).await;
    assert_eq!(played_for(&h), mac);
}

#[tokio::test(flavor = "multi_thread")]
async fn another_device_ranks_for_its_own_screen_under_the_config_limit_and_this_mac_for_its_config() {
    let laptop = Preferences { screen: Some(Screen::Laptop), playback: Some(Playback::H264), ..Preferences::default() };
    let (h, _) = titles::night_with(Outside { display: Some(PANEL), preferences: laptop, ..Outside::default() });
    let phone = On::device(&h).await;
    let listing = format!("/api/title/sources?video=tt0063350&{PHONE}");
    let on_phone = (json!({ "value": "720p", "source": "viewer" }), json!({ "value": "hevc", "source": "viewer" }));
    assert_eq!(listed_for(&h, &phone, &listing).await, on_phone);
    assert_eq!(
        listed_for(&h, &On::Mac, &listing).await,
        (json!({ "value": "1080p", "source": "override" }), json!({ "value": "hevc", "source": "viewer" })),
        "the same numbers from this Mac rank for the screen in config.yaml"
    );
    let tv = "/api/title/sources?video=tt0063350&width=3840&height=2160&scale=1&playback=hevc-hdr";
    assert_eq!(
        listed_for(&h, &phone, tv).await,
        (json!({ "value": "1080p", "source": "override" }), json!({ "value": "hevc-hdr", "source": "viewer" }))
    );
    let viewer = json!({ "width": 1170, "height": 2532, "scale": 3, "playback": "hevc" });
    play_on(&h, &phone, json!({ "video": "tt0063350", "viewer": viewer })).await;
    assert_eq!(played_for(&h), on_phone);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_browser_on_a_machine_without_a_display_ranks_for_the_screen_it_measured_and_how_it_decodes() {
    let (h, _) = titles::night();
    let codecs = "h264=software&hevc=no&av1=no";
    let listing = format!("/api/title/sources?video=tt0063350&width=800&height=600&scale=1&playback=h264&{codecs}");
    let headless = (json!({ "value": "sd", "source": "viewer" }), json!({ "value": "h264", "source": "viewer" }));
    assert_eq!(listed_for(&h, &On::Mac, &listing).await, headless);
    let decoders = json!({ "h264": "software", "hevc": "no", "av1": "no" });
    let viewer = json!({ "width": 800, "height": 600, "scale": 1, "playback": "h264", "decoders": decoders });
    play_on(&h, &On::Mac, json!({ "video": "tt0063350", "viewer": viewer })).await;
    assert_eq!(played_for(&h), headless);
    let ranked = serde_json::to_value(h.search.ranked_for().unwrap()).unwrap();
    assert_eq!(
        ranked["player"],
        json!({ "kind": "browser", "playback": "h264", "measured": "sd", "decoders": decoders })
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tab_opened_before_an_update_ranks_for_what_it_decodes_on_this_macs_screen() {
    let hevc = Preferences { playback: Some(Playback::Hevc), ..Preferences::default() };
    let (h, _) = titles::night_with(Outside { display: Some(PANEL), preferences: hevc, ..Outside::default() });
    let mac = (json!({ "value": "1080p", "source": "detected" }), json!({ "value": "h264", "source": "viewer" }));
    assert_eq!(listed_for(&h, &On::Mac, "/api/title/sources?video=tt0063350&playback=h264").await, mac);
    play_on(&h, &On::Mac, json!({ "video": "tt0063350", "playback": "h264" })).await;
    assert_eq!(played_for(&h), mac);
}

/// The name of the source a play from a browser `on` this Mac or a device, on `viewer`, tries
/// first.
async fn first_tried(h: &Harness, on: &On, viewer: &Value) -> String {
    let lines = play_on(h, on, json!({ "video": "tt0063350", "viewer": viewer })).await;
    let trying = lines.iter().find(|line| line["type"] == "trying").unwrap();
    trying["release"]["name"].as_str().unwrap().to_string()
}

// Its ffmpeg and ffprobe stand-ins are shell scripts.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_download_here_plays_first_only_where_the_browser_decodes_it_or_ffmpeg_converts_it() {
    let (h, night) = titles::night();
    let hdr = torrent(0xb1, "Night.of.the.Living.Dead.1968.2160p.UHD.BluRay.REMUX.HDR.HEVC", &[("Night.mp4", MIB)]);
    let remux = torrent(0xb2, "Night.of.the.Living.Dead.1968.1080p.BluRay.REMUX.AVC", &[("Night.mp4", MIB)]);
    for t in [&hdr, &remux] {
        h.swarm.publish(t.clone());
        h.play_for(t, &[0], Some("tt0063350")).await.unwrap();
    }
    let (phone, tv) = (On::device(&h).await, On::device(&h).await);
    let phone_screen = json!({ "width": 1170, "height": 2532, "scale": 3, "playback": "h264" });
    let tv_screen = json!({ "width": 3840, "height": 2160, "scale": 1, "playback": "hevc-hdr" });

    let listing = "/api/title/sources?video=tt0063350&width=1170&height=2532&scale=3&playback=h264";
    let (status, _, body) = fetch_on(&h, &phone, "GET", listing, &[], "").await;
    assert_eq!(status, 200);
    let done = lines(&body).pop().unwrap();
    let listed: Vec<&str> =
        done["result"]["releases"].as_array().unwrap().iter().map(|r| r["name"].as_str().unwrap()).collect();
    let catalog: Vec<&str> = night.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(listed, [[remux.name.as_str()].as_slice(), &catalog, &[hdr.name.as_str()]].concat());

    assert_eq!(first_tried(&h, &phone, &phone_screen).await, remux.name, "a remux here costs no download");
    assert_eq!(first_tried(&h, &tv, &tv_screen).await, hdr.name);
    *h.outside.tools.lock().unwrap() = Tools { ffmpeg: Some(std::path::PathBuf::from("/bin/sh")), ffprobe: None };
    assert_eq!(first_tried(&h, &phone, &phone_screen).await, remux.name, "ffmpeg without ffprobe converts nothing");
    StandIns::install(&h, FILM, "");
    assert_eq!(first_tried(&h, &phone, &phone_screen).await, remux.name, "one that needs no converting comes first");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_download_here_plays_first_where_the_ffmpeg_that_converts_it_can_still_be_fetched() {
    let hdr = torrent(0xb1, "Night.of.the.Living.Dead.1968.2160p.UHD.BluRay.REMUX.HDR.HEVC", &[("Night.mp4", MIB)]);
    let h264 = json!({ "width": 1920, "height": 1080, "scale": 1, "playback": "h264" });
    let pinned = build("http://127.0.0.1:9/ffmpeg.tar.xz".into(), b"");
    let (fetches, _) = titles::night_with(Outside { fetch: Fetch::Build(pinned.clone()), ..Outside::default() });
    let (off, night) = titles::night_with(Outside { fetch: Fetch::Off(pinned), ..Outside::default() });
    for h in [&fetches, &off] {
        h.swarm.publish(hdr.clone());
        h.play_for(&hdr, &[0], Some("tt0063350")).await.unwrap();
        h.until("it is here", |jobs| jobs[0].status.name() == "done").await;
    }
    assert_eq!(first_tried(&fetches, &On::Mac, &h264).await, hdr.name, "fetching ffmpeg costs less than a download");
    assert_eq!(first_tried(&off, &On::Mac, &h264).await, night[2].name, "config.yaml turns fetching off");
}

/// A Torznab indexer on this machine that answers every search with `releases`, each a torrent
/// with the size and seeders it claims.
async fn indexer(releases: &[(&fake::TorrentFile, u64, u32)]) -> String {
    let items: String = releases
        .iter()
        .map(|(t, size, seeders)| {
            format!(
                "<item><title>{}</title><size>{size}</size><category>2000</category>\
                 <torznab:attr name=\"seeders\" value=\"{seeders}\" />\
                 <torznab:attr name=\"infohash\" value=\"{}\" /></item>",
                t.name,
                t.info_hash.id().to_hex()
            )
        })
        .collect();
    let feed = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
         <rss version=\"2.0\" xmlns:torznab=\"http://torznab.com/schemas/2015/feed\"><channel>{items}</channel></rss>"
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/api", listener.local_addr().unwrap());
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let feed = feed.clone();
            tokio::spawn(async move {
                let mut head = Vec::new();
                let mut buf = [0u8; 4096];
                while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                    match socket.read(&mut buf).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => head.extend_from_slice(&buf[..n]),
                    }
                }
                let answer = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{feed}",
                    feed.len()
                );
                let _ = socket.write_all(answer.as_bytes()).await;
            });
        }
    });
    url
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_and_a_tv_on_the_home_network_respect_the_configured_limit_and_a_download_here_stays_first() {
    let uhd = torrent(0xc1, "Night of the Living Dead 1968 2160p UHD BluRay x265 HDR", &[("Night.mp4", MIB)]);
    let hd = torrent(0xc2, "Night of the Living Dead 1968 1080p BluRay x264", &[("Night.mp4", MIB)]);
    let sd = torrent(0xc3, "Night Of The Living Dead 1968 720p BRRip x264", &[("Night.mp4", MIB)]);
    let url = indexer(&[(&uhd, 12 * GIB, 50), (&hd, 4 * GIB, 232), (&sd, 1700 * MIB, 22)]).await;
    let builtin = ["archive.org", "knaben", "apibay", "nyaa"];
    let config = torrential_search::SearchConfig {
        cache_dir: None,
        torznab: vec![torrential_search::TorznabConfig {
            name: "home".into(),
            url,
            api_key: None,
            privacy: torrential_search::Privacy::Unknown,
        }],
        endpoints: std::collections::BTreeMap::new(),
        disabled: builtin.map(String::from).to_vec(),
        live_checks: 0,
        archive_org: torrential_search::ArchiveOrg::default(),
    };
    let search = torrential_search::Search::new(&config, torrential_search::ResultCache::new()).unwrap();
    let search: Arc<dyn SearchPort> = Arc::new(search);
    let phone_screen =
        Preferences { screen: Some(Screen::Phone), playback: Some(Playback::H264), max_size: None, language: None };
    let outside = Outside { preferences: phone_screen, search: Some(search), ..Outside::default() };
    let h = Harness::with_outside(fake::Search::default(), outside);
    h.swarm.set_rate(100 * GIB);
    h.play_for(&uhd, &[0], Some("tt0063350")).await.unwrap();
    h.until("the 4K copy is here", |jobs| jobs[0].status.name() == "done").await;
    let (phone, tv) = (On::device(&h).await, On::device(&h).await);

    async fn listed(h: &Harness, on: &On, viewer: &str) -> Vec<String> {
        let path = format!("/api/title/sources?video=tt0063350&{viewer}");
        let (status, _, body) = fetch_on(h, on, "GET", &path, &[], "").await;
        assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));
        let done = lines(&body).pop().unwrap();
        let names = done["result"]["releases"].as_array().unwrap().iter();
        names.map(|r| r["name"].as_str().unwrap().to_string()).collect()
    }
    assert_eq!(
        listed(&h, &phone, "width=1170&height=2532&scale=3&playback=h264").await,
        [sd.name.as_str(), &hd.name, &uhd.name],
        "the 4K copy here neither plays on the phone nor fits it"
    );
    assert_eq!(
        listed(&h, &tv, "width=3840&height=2160&scale=1&playback=hevc-hdr").await,
        [uhd.name.as_str(), &sd.name, &hd.name],
        "the TV is held to the 720p limit, though the 4K copy here costs no download"
    );

    let _cast = h.running.ctx.gate.grant(uhd.info_hash.id(), 0, "Night.mp4").unwrap();
    let path = "/api/title/sources?video=tt0063350&width=3840&height=2160&scale=1&playback=hevc-hdr";
    let (status, _, body) = exchange(Page::stranger(&h, tv.ip()).await, "GET", path, &[], "").await;
    assert_eq!(
        (status, serde_json::from_slice::<Value>(&body).unwrap()["error"]["code"].clone()),
        (401, json!("not_signed_in")),
        "a TV that holds only a cast grant lists no sources"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn explore_routes_validate_requests_and_answer_from_the_catalog() {
    let h = Harness::new();
    let (status, options) = get(&h, "/api/explore/options").await;
    assert_eq!(status, 200, "{options}");
    let current = torrential_search::catalog::current_year();
    assert_eq!(options["online"], json!(true));
    assert_eq!(options["current_year"], json!(current));
    assert_eq!(
        options["genres"],
        json!(torrential_search::catalog::GENRES.iter().map(|genre| genre.to_string()).collect::<Vec<_>>())
    );
    let years = options["years"].as_array().unwrap();
    assert_eq!(years.len(), usize::from(current - 1920 + 1));
    assert_eq!(years[0], json!(current));
    assert_eq!(years.last().unwrap(), &json!(1920));

    let (status, page) = get(&h, "/api/explore").await;
    assert_eq!(status, 200, "{page}");
    assert_eq!(page["offline"], json!(false));
    assert_eq!(page["stale"], json!(false));
    assert_eq!(page["truncated"], json!(false));
    assert_eq!(page["next_cursor"], json!(null));
    let ids: Vec<&str> = page["items"].as_array().unwrap().iter().map(|item| item["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["tt0063350", "tt9999901", "tt0100258"]);
    assert_eq!(page["items"][0]["kind"], json!("film"));
    assert_eq!(page["items"][0]["genres"], json!(["Horror", "Thriller"]));

    let (status, shows) = get(&h, "/api/explore?type=shows&genre=drama&rating=7").await;
    assert_eq!(status, 200, "{shows}");
    assert_eq!(shows["items"].as_array().unwrap().len(), 1);
    assert_eq!(shows["items"][0]["id"], json!("tt9999901"));

    let (status, featured) = get(&h, "/api/explore?type=movies&sort=featured&rating=7").await;
    assert_eq!(status, 200, "{featured}");
    let ids: Vec<&str> =
        featured["items"].as_array().unwrap().iter().map(|item| item["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["tt0063350"]);

    let (status, new_shows) = get(&h, "/api/explore?type=shows&sort=new&year=2019").await;
    assert_eq!(status, 200, "{new_shows}");
    assert_eq!(new_shows["items"][0]["id"], json!("tt9999901"));
    let (status, empty) = get(&h, "/api/explore?type=movies&sort=new&year=2019").await;
    assert_eq!(status, 200);
    assert!(empty["items"].as_array().unwrap().is_empty());

    let (status, zero) = get(&h, "/api/explore?rating=0").await;
    assert_eq!(status, 200);
    assert_eq!(zero, page);

    for query in [
        "type=films",
        "genre=Reality-TV",
        "genre=Nope",
        "year=1919",
        "year=abc",
        "rating=11",
        "rating=NaN",
        "rating=nope",
        "sort=hot",
    ] {
        let (status, body) = get(&h, &format!("/api/explore?{query}")).await;
        assert_eq!(status, 400, "{query}: {body}");
        assert_eq!(body["error"]["code"], json!("usage"), "{query}: {body}");
        assert!(body["error"]["hint"].is_string(), "{query}: {body}");
    }
    let long = format!("/api/explore?cursor={}", "a".repeat(4097));
    let (status, body) = get(&h, &long).await;
    assert_eq!((status, body["error"]["code"].clone()), (400, json!("usage")));
    assert!(body["error"]["hint"].is_string());
    let (status, body) = get(&h, "/api/explore?cursor=not-a-cursor").await;
    assert_eq!((status, body["error"]["code"].clone()), (400, json!("usage")));
    assert!(body["error"]["hint"].is_string());
    assert_eq!(get(&h, "/api/explore?type=&limit=5").await.0, 200);

    let (status, trending) = get(&h, "/api/home/trending").await;
    assert_eq!(status, 200, "{trending}");
    assert_eq!(trending["offline"], json!(false));
    assert_eq!(trending["stale"], json!(false));
    let rails = trending["rails"].as_array().unwrap();
    assert_eq!(rails.len(), 2, "{trending}");
    assert_eq!((rails[0]["kind"].clone(), rails[1]["kind"].clone()), (json!("movies"), json!("shows")));
    for rail in rails {
        assert!(rail["title"].as_str().is_some_and(|title| !title.is_empty()), "{trending}");
        assert!(rail["sort"].as_str().is_some(), "{trending}");
        assert!(rail["genre"].is_null() || rail["genre"].is_string(), "{trending}");
        let cards = rail["cards"].as_array().unwrap();
        assert!(!cards.is_empty(), "{trending}");
        assert_eq!(cards[0].get("genres"), None);
    }
    let movie_ids: Vec<&str> =
        rails[0]["cards"].as_array().unwrap().iter().map(|movie| movie["id"].as_str().unwrap()).collect();
    assert_eq!(movie_ids[0], "tt0063350");
    assert!(movie_ids.iter().all(|id| ["tt0063350", "tt0100258"].contains(id)), "{movie_ids:?}");
    let show_ids: Vec<&str> =
        rails[1]["cards"].as_array().unwrap().iter().map(|show| show["id"].as_str().unwrap()).collect();
    assert_eq!(show_ids, ["tt9999901"]);

    let (status, body) = post(&h, "/api/explore", json!({})).await;
    assert_eq!((status, body["error"]["code"].clone()), (404, json!("not_found")));
    let (status, _, body) =
        exchange(Page::stranger(&h, Ipv4Addr::LOCALHOST).await, "GET", "/api/explore/options", &[], "").await;
    assert_eq!(status, 401);
    assert_eq!(serde_json::from_slice::<Value>(&body).unwrap()["error"]["code"], json!("not_signed_in"));
}

#[tokio::test(flavor = "multi_thread")]
async fn explore_and_trending_answer_offline_when_lookups_are_off_or_the_catalog_fails() {
    let dir = tempfile::tempdir().unwrap();
    let off = torrential_search::catalog::CatalogConfig {
        online: false,
        endpoint: None,
        imdb_endpoint: None,
        anilist_endpoint: None,
        wikidata_endpoint: None,
        cache_dir: Some(dir.path().to_path_buf()),
    };
    let catalog = Arc::new(catalog_port::Live::new(&off).unwrap());
    let h = Harness::with_titles(catalog);
    let (status, options) = get(&h, "/api/explore/options").await;
    assert_eq!((status, options["online"].clone()), (200, json!(false)));
    let (status, page) = get(&h, "/api/explore").await;
    assert_eq!(status, 200, "{page}");
    assert_eq!(page["offline"], json!(true));
    assert_eq!(page["items"], json!([]));
    assert_eq!(page["next_cursor"], json!(null));
    let (status, trending) = get(&h, "/api/home/trending").await;
    assert_eq!(status, 200, "{trending}");
    assert_eq!(trending, json!({ "rails": [], "offline": true, "stale": false }));

    let failing = torrential_search::catalog::CatalogConfig {
        online: true,
        endpoint: Some("http://127.0.0.1:9".into()),
        imdb_endpoint: None,
        anilist_endpoint: None,
        wikidata_endpoint: None,
        cache_dir: None,
    };
    let failing = Arc::new(catalog_port::Live::new(&failing).unwrap());
    let h = Harness::with_titles(failing);
    let answer = get(&h, "/api/home/trending").await;
    assert_eq!(error(&answer), (502, "fetch_failed", answer.1["error"]["message"].as_str().unwrap()));
    assert!(answer.1["error"]["hint"].is_string(), "{}", answer.1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_source_switched_to_plays_next_time_too_and_the_one_left_stops_soon() {
    let (h, night) = titles::night_with(Outside { timing: titles::PATIENT, ..Outside::default() });
    h.swarm.withhold(night[2].info_hash.id(), 0);
    h.swarm.set_rate(10 * MIB);
    let hex = |at: usize| night[at].info_hash.id().to_hex();
    let playing = |lines: Vec<Value>| lines.last().unwrap()["play"]["id"].clone();
    let film = json!({ "video": "tt0063350" });
    assert_eq!(playing(play_on(&h, &On::Mac, json!({ "video": "tt0063350", "source": hex(3) })).await), hex(3));

    let switch = json!({ "video": "tt0063350", "source": hex(2), "leaving": hex(3) });
    let lines = play_on(&h, &On::Mac, switch).await;
    assert_eq!(playing(lines), hex(2));
    let state = |jobs: &[torrential_core::Job], id: &str| {
        jobs.iter().find(|job| job.id.to_hex() == id).map(|job| job.status.name())
    };
    let jobs = h.status().await;
    assert_eq!((state(&jobs, &hex(3)), state(&jobs, &hex(2))), (Some("downloading"), Some("downloading")));
    let watched =
        json!({ "video": "tt0063350", "position": 1834.0, "duration": 5760.0, "release": hex(2), "starts": true });
    assert_eq!(post(&h, "/api/watched", watched).await.0, 200);

    let deadline = Instant::now() + Duration::from_secs(20);
    while state(&h.status().await, &hex(3)) != Some("paused") {
        assert!(Instant::now() < deadline, "nobody streams the source left, so it stops");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(state(&h.status().await, &hex(2)), Some("downloading"), "the source that plays goes on");
    let again = play_on(&h, &On::Mac, film.clone()).await;
    assert_eq!(again.last().unwrap()["resume_at"], json!(1834.0));
    assert_eq!(playing(again), hex(2), "the source the person switched to, though both are here");

    let back = json!({ "video": "tt0063350", "source": hex(3), "leaving": hex(2) });
    assert_eq!(playing(play_on(&h, &On::Mac, back).await), hex(3));
    tokio::time::sleep(Duration::from_secs(12)).await;
    assert_eq!(state(&h.status().await, &hex(3)), Some("downloading"), "played again, it is no longer left");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_play_says_which_language_to_hear_the_chosen_one_before_the_films_own() {
    let hears = |preferences: Preferences| async move {
        let (h, _) = titles::night_with(Outside { preferences, ..Outside::default() });
        let lines = play_on(&h, &On::Mac, json!({ "video": "tt0063350" })).await;
        lines.last().unwrap()["hears"].clone()
    };
    assert_eq!(hears(Preferences::default()).await, json!(["en"]));
    let hindi = Preferences { language: Language::of("Hindi"), ..Preferences::default() };
    assert_eq!(hears(hindi).await, json!(["hi", "en"]));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_source_picked_by_hand_is_counted_by_its_quality_once_it_plays_and_going_back_is_not() {
    let metrics = (*crate::daemon::metrics::handle().expect("a metrics recorder")).clone();
    let counted = || {
        let prefix = format!("{}{{quality=\"", torrential_core::metrics::SOURCE_CHANGES_TOTAL);
        let text = metrics.render();
        let mut counted: Vec<String> =
            text.lines().filter_map(|line| line.strip_prefix(&prefix)).map(|line| line.replace("\"}", "")).collect();
        counted.sort();
        counted
    };
    let (h, night) = titles::night_with(Outside { timing: titles::PATIENT, ..Outside::default() });
    h.swarm.publish(night[0].clone());
    h.swarm.withhold(night[2].info_hash.id(), 0);
    h.swarm.set_rate(10 * MIB);
    let (hd, full_hd) = (night[0].info_hash.id().to_hex(), night[2].info_hash.id().to_hex());
    let watch = |release: String| {
        let h = &h;
        async move {
            for position in [600.0, 610.0] {
                let place =
                    json!({ "video": "tt0063350", "position": position, "duration": 5760.0, "release": release });
                assert_eq!(post(h, "/api/watched", place).await.0, 200);
            }
        }
    };

    play_on(&h, &On::Mac, json!({ "video": "tt0063350", "source": hd })).await;
    watch(hd.clone()).await;
    assert_eq!(counted(), [""; 0], "a link names it");
    let switch = json!({ "video": "tt0063350", "source": full_hd, "leaving": hd, "why": "picked" });
    play_on(&h, &On::Mac, switch).await;
    watch(hd.clone()).await;
    assert_eq!(counted(), [""; 0], "the source before still plays");
    watch(full_hd.clone()).await;
    assert_eq!(counted(), ["higher 1"]);
    play_on(&h, &On::Mac, json!({ "video": "tt0063350", "source": hd, "leaving": full_hd })).await;
    watch(hd.clone()).await;
    assert_eq!(counted(), ["higher 1"], "going back");
    play_on(&h, &On::Mac, json!({ "video": "tt0063350", "source": full_hd, "why": "picked" })).await;
    watch(full_hd).await;
    assert_eq!(counted(), ["higher 1", "unknown 1"], "picked with none before it");
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_of_a_lower_resolution_takes_over_from_a_source_that_froze_unless_its_download_failed() {
    let (h, night) = titles::night_with(Outside::default());
    h.swarm.withhold(night[2].info_hash.id(), 0);
    h.swarm.set_rate(100 * MIB);
    let (froze, other) = (night[2].info_hash.id().to_hex(), night[3].info_hash.id().to_hex());
    play_on(&h, &On::Mac, json!({ "video": "tt0063350", "source": froze })).await;

    let stalled = json!({ "video": "tt0063350", "replace": froze, "why": "stalled" });
    let headers = ["Content-Type: application/json"];
    let (_, _, body) = fetch_on(&h, &On::Mac, "POST", "/api/title/play", &headers, &stalled.to_string()).await;
    let end = lines(&body).pop().unwrap();
    assert_eq!((&end["type"], &end["error"]["code"]), (&json!("failed"), &json!("no_source")), "{end}");

    let failed = play_on(&h, &On::Mac, json!({ "video": "tt0063350", "replace": froze })).await;
    assert_eq!(failed.last().unwrap()["play"]["id"], json!(other));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_corrected_timing_is_counted() {
    let h = Harness::new();
    let (status, answer) = post(&h, "/api/subtitles/sync/corrected", json!({ "how": "undo" })).await;
    assert_eq!((status, answer), (200, json!({})));
    assert_eq!(post(&h, "/api/subtitles/sync/corrected", json!({ "how": "other" })).await.0, 400);
}
