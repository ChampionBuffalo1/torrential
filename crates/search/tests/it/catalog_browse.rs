//! Cinemeta catalog browsing against local servers: source pages, cursors, filters, caching,
//! concurrency, redirects and remembered pictures.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use torrential_core::catalog::{CatalogSort, CatalogType};
use torrential_core::{ArtKind, ErrorCode, Kind, TitleId};
use torrential_search::catalog::{BrowseRequest, Catalog, CatalogConfig, GENRES};

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cinemeta").join(name)).unwrap()
}

fn id(text: &str) -> TitleId {
    text.parse().unwrap()
}

#[derive(Clone)]
struct Reply {
    status: u16,
    body: Vec<u8>,
    location: Option<String>,
    delay: Duration,
}

impl Reply {
    fn ok(body: Vec<u8>) -> Reply {
        Reply { status: 200, body, location: None, delay: Duration::ZERO }
    }

    fn status(status: u16) -> Reply {
        Reply { status, body: b"no".to_vec(), location: None, delay: Duration::ZERO }
    }

    fn redirect(to: String) -> Reply {
        Reply { status: 307, body: Vec::new(), location: Some(to), delay: Duration::ZERO }
    }

    fn delayed(mut self, delay: Duration) -> Reply {
        self.delay = delay;
        self
    }
}

/// A concurrency-safe server that answers `routes(base, path)` and remembers every path asked.
struct Server {
    base: String,
    asked: Arc<Mutex<Vec<String>>>,
    peak: Arc<AtomicUsize>,
}

impl Server {
    async fn start(routes: impl Fn(&str, &str) -> Reply + Send + Sync + 'static) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let asked: Arc<Mutex<Vec<String>>> = Arc::default();
        let active: Arc<AtomicUsize> = Arc::default();
        let peak: Arc<AtomicUsize> = Arc::default();
        let routes = Arc::new(routes);
        let (seen, task_base, task_active, task_peak) = (asked.clone(), base.clone(), active.clone(), peak.clone());
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let routes = routes.clone();
                let seen = seen.clone();
                let base = task_base.clone();
                let active = task_active.clone();
                let peak = task_peak.clone();
                tokio::spawn(async move {
                    let mut head = Vec::new();
                    let mut buf = [0u8; 4096];
                    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                        match socket.read(&mut buf).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => head.extend_from_slice(&buf[..n]),
                        }
                    }
                    let head = String::from_utf8_lossy(&head);
                    let path = head.split_whitespace().nth(1).unwrap_or("/").to_string();
                    seen.lock().unwrap().push(path.clone());
                    let running = active.fetch_add(1, Ordering::SeqCst) + 1;
                    peak.fetch_max(running, Ordering::SeqCst);
                    let reply = routes(&base, &path);
                    if !reply.delay.is_zero() {
                        tokio::time::sleep(reply.delay).await;
                    }
                    let location = reply.location.map(|to| format!("Location: {to}\r\n")).unwrap_or_default();
                    let status = if reply.status == 200 { "200 OK" } else { "X" };
                    let head = format!(
                        "HTTP/1.1 {} {status}\r\nConnection: close\r\n{location}Content-Length: {}\r\n\r\n",
                        reply.status,
                        reply.body.len()
                    );
                    let _ = socket.write_all(head.as_bytes()).await;
                    let _ = socket.write_all(&reply.body).await;
                    let _ = socket.shutdown().await;
                    active.fetch_sub(1, Ordering::SeqCst);
                });
            }
        });
        Server { base, asked, peak }
    }

    fn peak(&self) -> usize {
        self.peak.load(Ordering::SeqCst)
    }

    fn catalog(&self, online: bool, dir: Option<&Path>) -> Catalog {
        let config = CatalogConfig {
            online,
            endpoint: Some(self.base.clone()),
            imdb_endpoint: Some(format!("{}/imdb", self.base)),
            anilist_endpoint: None,
            wikidata_endpoint: None,
            cache_dir: dir.map(Path::to_path_buf),
        };
        Catalog::new(&config).unwrap().allow_plain_http_from(&self.base).unwrap()
    }

    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}

fn request(kind: CatalogType, sort: CatalogSort) -> BrowseRequest {
    BrowseRequest { kind, sort, genre: None, year: None, min_rating: None, cursor: None }
}

fn scratch_dir(name: &str) -> PathBuf {
    let nanos = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
    std::env::temp_dir().join(format!("torrential-browse-{name}-{}-{nanos}", std::process::id()))
}

fn json_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            json_files(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "json") {
            out.push(path);
        }
    }
}

fn age_files(dir: &Path, by: Duration) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            age_files(&path, by);
        } else {
            let file = std::fs::File::options().write(true).open(&path).unwrap();
            file.set_modified(SystemTime::now() - by).unwrap();
        }
    }
}

fn ids(page: &torrential_core::catalog::CatalogPage) -> Vec<String> {
    page.items.iter().map(|item| item.card.id.to_string()).collect()
}

fn base64url_decode(text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let mut accumulator = 0u32;
    let mut bits = 0u32;
    for byte in text.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'-' => 62,
            b'_' => 63,
            other => panic!("not base64url: {other}"),
        };
        accumulator = (accumulator << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((accumulator >> bits) as u8);
            accumulator &= (1 << bits) - 1;
        }
    }
    out
}

fn base64url_encode(bytes: &[u8]) -> String {
    let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let first = u32::from(chunk[0]);
        let second = u32::from(chunk.get(1).copied().unwrap_or(0));
        let third = u32::from(chunk.get(2).copied().unwrap_or(0));
        let joined = (first << 16) | (second << 8) | third;
        out.push(alphabet[((joined >> 18) & 63) as usize] as char);
        out.push(alphabet[((joined >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(alphabet[((joined >> 6) & 63) as usize] as char);
        }
        if chunk.len() > 2 {
            out.push(alphabet[(joined & 63) as usize] as char);
        }
    }
    out
}

fn tamper(cursor: &str, change: impl FnOnce(&mut Value)) -> String {
    let bytes = base64url_decode(cursor);
    let mut value: Value = serde_json::from_slice(&bytes).unwrap();
    change(&mut value);
    base64url_encode(&serde_json::to_vec(&value).unwrap())
}

#[tokio::test]
async fn recorded_meta_fills_title_details_without_the_dropped_fields() {
    let server = Server::start(|_, path| match path {
        "/meta/movie/tt15239678.json" => Reply::ok(fixture("meta-movie-tt15239678.json")),
        "/meta/series/tt11280740.json" => Reply::ok(fixture("meta-series-tt11280740.json")),
        _ => Reply::status(404),
    })
    .await;
    let catalog = server.catalog(true, None);

    let dune = serde_json::to_value(catalog.title(&id("tt15239678")).await.unwrap()).unwrap();
    assert_eq!(
        (&dune["name"], &dune["year"], &dune["rating"], &dune["runtime_min"]),
        (
            &serde_json::json!("Dune: Part Two"),
            &serde_json::json!(2024),
            &serde_json::json!(8.4),
            &serde_json::json!(167)
        )
    );
    assert_eq!(dune["genres"], serde_json::json!(["Action", "Adventure", "Drama"]));
    assert_eq!(dune["cast"], serde_json::json!(["Timothée Chalamet", "Zendaya", "Rebecca Ferguson"]));
    assert_eq!(dune["countries"], serde_json::json!(["US", "CA", "NZ"]));
    assert_eq!(dune["directors"], serde_json::json!(["Denis Villeneuve"]));
    assert_eq!(dune["writers"], serde_json::json!(["Denis Villeneuve", "Jon Spaihts", "Frank Herbert"]));
    assert_eq!(dune["released"], serde_json::json!(1_709_251_200));
    assert_eq!(dune["awards"], serde_json::json!("Won 2 Oscars. 126 wins & 375 nominations"));
    assert_eq!(dune["status"], Value::Null);
    assert_eq!(
        dune["country_names"],
        serde_json::json!([
            "United States",
            "Canada",
            "United Arab Emirates",
            "Hungary",
            "Italy",
            "New Zealand",
            "Jordan"
        ])
    );
    assert_eq!(dune["trailers"], serde_json::json!(["U2Qp5pL3ovA", "_YUzQa_1RCE", "Way9Dexny3w"]));
    assert_eq!(dune["tmdb_id"], serde_json::json!(693134));
    assert_eq!(dune["tvdb_id"], Value::Null);
    for dropped in ["languages", "creators"] {
        assert!(dune.get(dropped).is_none(), "{dropped} is not part of the title details");
    }

    let severance = catalog.title(&id("tt11280740")).await.unwrap();
    assert_eq!(severance.card.name, "Severance");
    assert_eq!(severance.runtime_min, Some(49));
    assert_eq!(severance.countries, [torrential_core::catalog::Country::Us].into());
}

#[tokio::test]
async fn popular_movies_paginate_with_source_pages_and_validate_cursor_offsets() {
    let extra = br#"{"metas":[{"id":"tt0000001","type":"movie","name":"Extra","releaseInfo":"2024","imdbRating":"7.0"}],"hasMore":false}"#;
    let server = Server::start(move |_, path| match path {
        "/catalog/movie/top.json" => Reply::ok(fixture("catalog-movie-top.json")),
        "/catalog/movie/top/skip=50.json" => Reply::ok(extra.to_vec()),
        _ => Reply::status(404),
    })
    .await;
    let catalog = server.catalog(true, Some(&scratch_dir("pages")));
    let mut req = request(CatalogType::Movies, CatalogSort::Popular);

    let first = catalog.browse(&req).await.unwrap();
    assert_eq!(first.items.len(), 24);
    assert_eq!(first.items[0].card.id.to_string(), "tt34890576");
    assert!(!first.offline && !first.stale && !first.truncated);
    let cursor = first.next_cursor.clone().expect("a next cursor");
    assert_eq!(server.asked(), ["/catalog/movie/top.json"]);

    req.cursor = Some(cursor.clone());
    let second = catalog.browse(&req).await.unwrap();
    assert_eq!(second.items.len(), 24);
    assert_eq!(server.asked(), ["/catalog/movie/top.json"], "the second page reuses the hot page");

    req.cursor = second.next_cursor.clone();
    let third = catalog.browse(&req).await.unwrap();
    assert_eq!(third.items.len(), 2, "the last row of the 49-row page and one from skip=50");
    assert_eq!(third.items[1].card.id.to_string(), "tt0000001");
    assert_eq!(third.next_cursor, None);
    assert_eq!(server.asked(), ["/catalog/movie/top.json", "/catalog/movie/top/skip=50.json"]);

    for tampered in [
        tamper(&cursor, |value| value["streams"][0]["offset"] = Value::from(51)),
        tamper(&cursor, |value| value["streams"][0]["skip"] = Value::from(25)),
        tamper(&cursor, |value| value["q"] = Value::from("0000000000000000")),
        tamper(&cursor, |value| value["v"] = Value::from(2)),
        tamper(&cursor, |value| value["streams"][0]["done"] = Value::from(true)),
    ] {
        req.cursor = Some(tampered);
        let error = catalog.browse(&req).await.unwrap_err();
        assert_eq!(error.code, ErrorCode::Usage, "{}", error.message);
        assert_eq!(error.message, "the cursor is not one this engine gave for these filters");
    }
}

#[tokio::test]
async fn cursor_past_a_shrunk_refetched_page_advances_the_stream() {
    let rows = |count: usize, base: usize, has_more: bool| {
        let rows: Vec<String> = (0..count)
            .map(|n| {
                format!(
                    r#"{{"id":"tt{:07}","type":"movie","name":"Film {n}","releaseInfo":"2020","imdbRating":"7.0","genres":["Drama"]}}"#,
                    base + n
                )
            })
            .collect();
        format!(r#"{{"metas":[{}],"hasMore":{has_more}}}"#, rows.join(",")).into_bytes()
    };
    let shrunk = Arc::new(Mutex::new(false));
    let flag = shrunk.clone();
    let server = Server::start(move |_, path| match path {
        "/catalog/movie/top.json" => {
            let count = if *flag.lock().unwrap() { 10 } else { 49 };
            Reply::ok(rows(count, 1_000_000, count == 10))
        }
        "/catalog/movie/top/skip=50.json" => Reply::ok(rows(24, 1_001_000, false)),
        _ => Reply::status(404),
    })
    .await;
    let dir = scratch_dir("shrunk");
    let catalog = server.catalog(true, Some(&dir));
    let mut req = request(CatalogType::Movies, CatalogSort::Popular);
    let first = catalog.browse(&req).await.unwrap();
    assert_eq!(first.items.len(), 24);
    let cursor = first.next_cursor.expect("more of the 49-row page remains");

    *shrunk.lock().unwrap() = true;
    age_files(&dir, Duration::from_secs(7 * 60 * 60));
    req.cursor = Some(cursor);
    let page = catalog.browse(&req).await.unwrap();
    assert_eq!(page.items.len(), 24);
    assert_eq!(page.items[0].card.id.to_string(), "tt1001000", "the shrunken page was skipped");
    let mut asked = server.asked();
    asked.sort();
    assert_eq!(
        asked,
        ["/catalog/movie/top.json", "/catalog/movie/top.json", "/catalog/movie/top/skip=50.json"],
        "the shrunken page was fetched again and then skipped"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn featured_uses_native_genre_and_filters_rating_and_year_locally() {
    let server = Server::start(|_, path| match path {
        "/catalog/movie/imdbRating/genre=Action.json" => Reply::ok(fixture("catalog-movie-featured-action.json")),
        _ => Reply::status(404),
    })
    .await;
    let catalog = server.catalog(true, None);
    let mut req = BrowseRequest {
        kind: CatalogType::Movies,
        sort: CatalogSort::Featured,
        genre: Some("action".into()),
        year: None,
        min_rating: Some(7.0),
        cursor: None,
    };
    let page = catalog.browse(&req).await.unwrap();
    assert_eq!(ids(&page), ["tt7526136", "tt36583977", "tt22084616", "tt33764258", "tt32333324"]);
    assert!(page.items.iter().all(|item| item.card.rating.is_some_and(|rating| rating >= 7.0)));
    assert_eq!(server.asked(), ["/catalog/movie/imdbRating/genre=Action.json"]);

    req.min_rating = None;
    req.year = Some(2020);
    let page = catalog.browse(&req).await.unwrap();
    assert_eq!(ids(&page), ["tt10794054"], "year falls back to the card year when released is absent");
    assert_eq!(server.asked().len(), 1, "the same source page is reused");
}

#[tokio::test]
async fn new_stream_filters_adjacent_years_locally_and_skips_years_a_kind_cannot_serve() {
    let server = Server::start(|_, path| match path {
        "/catalog/movie/year/genre=2024.json" => Reply::ok(fixture("catalog-movie-year-2024.json")),
        _ => Reply::status(404),
    })
    .await;
    let catalog = server.catalog(true, None);
    let mut req = BrowseRequest {
        kind: CatalogType::Movies,
        sort: CatalogSort::New,
        genre: Some("sci-fi".into()),
        year: Some(2024),
        min_rating: Some(5.0),
        cursor: None,
    };
    let page = catalog.browse(&req).await.unwrap();
    assert_eq!(ids(&page), ["tt22042346"], "genre is local on the year stream and adjacent years are dropped");
    assert_eq!(page.next_cursor, None);
    assert_eq!(server.asked(), ["/catalog/movie/year/genre=2024.json"]);

    req.genre = None;
    let page = catalog.browse(&req).await.unwrap();
    assert_eq!(page.items.len(), 16);
    for adjacent in ["tt22507374", "tt24515124", "tt23630030", "tt8999762"] {
        assert!(!ids(&page).contains(&adjacent.to_string()), "{adjacent} is not from 2024");
    }
    assert_eq!(server.asked().len(), 1, "the year source page is shared by the local filter change");

    let shows = BrowseRequest { kind: CatalogType::Shows, year: Some(1950), ..req };
    let page = catalog.browse(&shows).await.unwrap();
    assert!(page.items.is_empty());
    assert_eq!(page.next_cursor, None);
    assert_eq!(server.asked().len(), 1, "a series year before 1960 is never requested");
}

#[tokio::test]
async fn popular_shows_use_the_native_genre_and_skip_unrated_rows_for_a_minimum_rating() {
    let server = Server::start(|_, path| match path {
        "/catalog/series/top/genre=Crime.json" => Reply::ok(fixture("catalog-series-top.json")),
        _ => Reply::status(404),
    })
    .await;
    let catalog = server.catalog(true, None);
    let req = BrowseRequest {
        kind: CatalogType::Shows,
        sort: CatalogSort::Popular,
        genre: Some("crime".into()),
        year: None,
        min_rating: Some(7.0),
        cursor: None,
    };
    let page = catalog.browse(&req).await.unwrap();
    assert_eq!(ids(&page), ["tt33043892", "tt11691774", "tt31510819"]);
    assert_eq!(server.asked(), ["/catalog/series/top/genre=Crime.json"]);
}

#[tokio::test]
async fn series_year_stream_out_of_range_is_done_without_a_request() {
    let server = Server::start(|_, _| Reply::status(500)).await;
    let catalog = server.catalog(true, None);
    let req = BrowseRequest {
        kind: CatalogType::Shows,
        sort: CatalogSort::New,
        genre: None,
        year: Some(1950),
        min_rating: None,
        cursor: None,
    };
    let page = catalog.browse(&req).await.unwrap();
    assert!(page.items.is_empty());
    assert_eq!(page.next_cursor, None);
    assert!(!page.offline && !page.stale && !page.truncated);
    assert_eq!(server.asked(), Vec::<String>::new());
}

#[tokio::test]
async fn new_streams_without_a_year_advance_one_year_at_a_time_with_cursor_year() {
    let current = torrential_search::catalog::current_year();
    let previous = current - 1;
    let page = |year: u16, count: usize, has_more: bool, base_id: usize| {
        let rows: Vec<String> = (0..count)
            .map(|n| {
                let number = base_id + n;
                format!(
                    r#"{{"id":"tt{:07}","type":"series","name":"Show {year} {n}","releaseInfo":"{year}","imdbRating":"7.0","genres":["Drama"]}}"#,
                    number
                )
            })
            .collect();
        format!(r#"{{"metas":[{}],"hasMore":{has_more}}}"#, rows.join(",")).into_bytes()
    };
    let current_body = page(current, 1, false, 1_000_000);
    let previous_body = page(previous, 24, true, 1_000_100);
    let previous_next = page(previous, 24, false, 1_000_200);
    let current_path = format!("/catalog/series/year/genre={current}.json");
    let previous_path = format!("/catalog/series/year/genre={previous}.json");
    let previous_next_path = format!("/catalog/series/year/genre={previous}&skip=50.json");
    let (route_current, route_previous, route_previous_next) =
        (current_path.clone(), previous_path.clone(), previous_next_path.clone());
    let server = Server::start(move |_, path| {
        if path == route_current {
            Reply::ok(current_body.clone())
        } else if path == route_previous {
            Reply::ok(previous_body.clone())
        } else if path == route_previous_next {
            Reply::ok(previous_next.clone())
        } else {
            Reply::status(404)
        }
    })
    .await;
    let catalog = server.catalog(true, None);
    let mut req = request(CatalogType::Shows, CatalogSort::New);

    let first = catalog.browse(&req).await.unwrap();
    assert_eq!(first.items.len(), 24);
    let cursor = first.next_cursor.expect("more of the previous year remains");
    let decoded = base64url_decode(&cursor);
    let value: Value = serde_json::from_slice(&decoded).unwrap();
    assert_eq!(value["streams"][0]["year"], Value::from(previous));
    assert_eq!(value["streams"][0]["offset"], Value::from(23));

    req.cursor = Some(cursor);
    let second = catalog.browse(&req).await.unwrap();
    assert_eq!(second.items.len(), 24);
    assert_eq!(server.asked(), [current_path, previous_path, previous_next_path]);
}

#[tokio::test]
async fn type_all_interleaves_film_first_and_dedupes_ids_within_a_response() {
    let movies = br#"{"metas":[
        {"id":"tt1000001","type":"movie","name":"Film One","releaseInfo":"2020","genres":["Action"]},
        {"id":"tt1000002","type":"movie","name":"Film Two","releaseInfo":"2020","genres":["Action"]}
    ],"hasMore":false}"#;
    let series = br#"{"metas":[
        {"id":"tt1000003","type":"series","name":"Series Three","releaseInfo":"2020","genres":["Drama"]},
        {"id":"tt1000001","type":"series","name":"Series Duplicate","releaseInfo":"2020","genres":["Drama"]}
    ],"hasMore":false}"#;
    let server = Server::start(move |_, path| match path {
        "/catalog/movie/top.json" => Reply::ok(movies.to_vec()),
        "/catalog/series/top.json" => Reply::ok(series.to_vec()),
        _ => Reply::status(404),
    })
    .await;
    let catalog = server.catalog(true, None);
    let page = catalog.browse(&request(CatalogType::All, CatalogSort::Popular)).await.unwrap();
    assert_eq!(ids(&page), ["tt1000001", "tt1000003", "tt1000002"]);
    assert_eq!(
        page.items.iter().map(|item| item.card.kind).collect::<Vec<_>>(),
        [Kind::Film, Kind::Series, Kind::Film]
    );
    assert_eq!(page.next_cursor, None);
    let mut asked = server.asked();
    asked.sort();
    assert_eq!(asked, ["/catalog/movie/top.json", "/catalog/series/top.json"]);
}

#[tokio::test]
async fn full_page_with_false_has_more_keeps_streaming_until_an_empty_page() {
    let current = torrential_search::catalog::current_year();
    let page = move |kind: &str, count: usize, base: usize| {
        let rows: Vec<String> = (0..count)
            .map(|n| {
                format!(
                    r#"{{"id":"tt{:07}","type":"{kind}","name":"Title {n}","releaseInfo":"{current}","imdbRating":"7.5","genres":["Drama"]}}"#,
                    base + n
                )
            })
            .collect();
        format!(r#"{{"metas":[{}],"hasMore":false}}"#, rows.join(",")).into_bytes()
    };
    let server = Server::start(move |_, path| {
        let kind = if path.starts_with("/catalog/movie/") {
            "movie"
        } else if path.starts_with("/catalog/series/") {
            "series"
        } else {
            return Reply::status(404);
        };
        let skip =
            path.trim_end_matches(".json").rsplit_once("skip=").map_or(0, |(_, value)| value.parse::<u32>().unwrap());
        match skip {
            0 => Reply::ok(page(kind, 49, 1_000_000)),
            50 => Reply::ok(page(kind, 50, 1_001_000)),
            100 => Reply::ok(page(kind, 0, 0)),
            _ => Reply::status(404),
        }
    })
    .await;
    let catalog = server.catalog(true, None);

    for kind in [CatalogType::Movies, CatalogType::Shows] {
        for sort in [CatalogSort::Popular, CatalogSort::Featured, CatalogSort::New] {
            let req = BrowseRequest {
                kind,
                sort,
                genre: None,
                year: (sort == CatalogSort::New).then_some(current),
                min_rating: None,
                cursor: None,
            };
            let mut cursor = None;
            let mut seen = Vec::new();
            for _ in 0..10 {
                let page = catalog.browse(&BrowseRequest { cursor: cursor.clone(), ..req.clone() }).await.unwrap();
                seen.extend(ids(&page));
                cursor = page.next_cursor;
                if cursor.is_none() {
                    break;
                }
            }
            assert_eq!(cursor, None, "{kind:?} {sort:?} ended on the empty page");
            assert_eq!(seen.len(), 99, "{kind:?} {sort:?} kept the 49-row and 50-row pages");
            let unique: std::collections::HashSet<&String> = seen.iter().collect();
            assert_eq!(unique.len(), 99, "{kind:?} {sort:?} has unique titles");
        }
    }
    let asked = server.asked();
    assert!(
        asked.iter().any(|path| path.ends_with("skip=50.json")),
        "a full page with hasMore=false did not stop the stream"
    );
    assert!(asked.iter().any(|path| path.ends_with("skip=100.json")), "the empty page was reached to end the stream");
}

#[tokio::test]
async fn cached_page_with_old_false_has_more_keeps_streaming_until_an_empty_page() {
    let page = |kind: &str, count: usize, base: usize| {
        let rows: Vec<String> = (0..count)
            .map(|n| {
                format!(
                    r#"{{"id":"tt{:07}","type":"{kind}","name":"Title {n}","releaseInfo":"2024","imdbRating":"7.5","genres":["Drama"]}}"#,
                    base + n
                )
            })
            .collect();
        format!(r#"{{"metas":[{}],"hasMore":false}}"#, rows.join(",")).into_bytes()
    };
    let server = Server::start(move |_, path| match path {
        "/catalog/series/top.json" => Reply::ok(page("series", 49, 1_000_000)),
        "/catalog/series/top/skip=50.json" => Reply::ok(page("series", 50, 1_001_000)),
        "/catalog/series/top/skip=100.json" => Reply::ok(page("series", 0, 0)),
        _ => Reply::status(404),
    })
    .await;
    let dir = scratch_dir("old-has-more");
    let req = request(CatalogType::Shows, CatalogSort::Popular);

    let warm = server.catalog(true, Some(&dir)).browse(&req).await.unwrap();
    assert_eq!(warm.items.len(), 24);
    let mut cached = Vec::new();
    json_files(&dir, &mut cached);
    assert_eq!(cached.len(), 1);
    let path = &cached[0];
    let mut value: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(value["has_more"], Value::from(true));
    value["has_more"] = Value::from(false);
    std::fs::write(path, serde_json::to_vec(&value).unwrap()).unwrap();

    let catalog = server.catalog(true, Some(&dir));
    let mut cursor = None;
    let mut seen = Vec::new();
    for _ in 0..10 {
        let page = catalog.browse(&BrowseRequest { cursor: cursor.clone(), ..req.clone() }).await.unwrap();
        seen.extend(ids(&page));
        cursor = page.next_cursor;
        if cursor.is_none() {
            break;
        }
    }
    assert_eq!(cursor, None, "the stream ends on the empty page");
    assert_eq!(seen.len(), 99, "the cached 49-row page kept streaming");
    let asked = server.asked();
    assert!(asked.iter().any(|path| path == "/catalog/series/top/skip=50.json"));
    assert!(asked.iter().any(|path| path == "/catalog/series/top/skip=100.json"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn scan_cap_yields_empty_pages_with_a_cursor_and_the_page_cap_truncates() {
    let server = Server::start(move |_, path| {
        if path.starts_with("/catalog/movie/top/genre=Western") {
            let rows: Vec<String> = (0..50)
                .map(|n| format!(r#"{{"id":"tt{:07}","type":"movie","name":"Film {n}","releaseInfo":"2020","genres":["Action"]}}"#, 2_000_000 + n))
                .collect();
            Reply::ok(format!(r#"{{"metas":[{}],"hasMore":true}}"#, rows.join(",")).into_bytes())
        } else {
            Reply::status(404)
        }
    }).await;
    let catalog = server.catalog(true, None);
    let mut req = request(CatalogType::Movies, CatalogSort::Popular);
    req.genre = Some("Western".into());
    let mut cursor = None;
    for attempt in 0..10 {
        req.cursor = cursor.clone();
        let page = catalog.browse(&req).await.unwrap();
        assert!(page.items.is_empty());
        if attempt < 9 {
            assert!(!page.truncated, "attempt {attempt}");
            cursor = page.next_cursor.clone();
            assert!(cursor.is_some(), "attempt {attempt}");
        } else {
            assert!(page.truncated, "the 60-page cap is reached");
            assert_eq!(page.next_cursor, None);
        }
    }
    let mut asked = server.asked();
    asked.sort();
    let mut expected: Vec<String> = (0..60)
        .map(|page| {
            let skip = page * 50;
            if skip == 0 {
                "/catalog/movie/top/genre=Western.json".to_string()
            } else {
                format!("/catalog/movie/top/genre=Western&skip={skip}.json")
            }
        })
        .collect();
    expected.sort();
    assert_eq!(asked, expected, "no page past the cap is fetched");
}

#[tokio::test]
async fn filtered_scans_fetch_pages_with_bounded_concurrency() {
    for kind in [CatalogType::Movies, CatalogType::All] {
        let server = Server::start(|_, path| {
            let slug = if path.starts_with("/catalog/movie/top/genre=Western") {
                "movie"
            } else if path.starts_with("/catalog/series/top/genre=Western") {
                "series"
            } else {
                return Reply::status(404);
            };
            let rows: Vec<String> = (0..50)
                .map(|n| format!(r#"{{"id":"tt{:07}","type":"{slug}","name":"Film {n}","releaseInfo":"2020","genres":["Action"]}}"#, 2_000_000 + n))
                .collect();
            Reply::ok(format!(r#"{{"metas":[{}],"hasMore":true}}"#, rows.join(",")).into_bytes())
                .delayed(Duration::from_millis(40))
        })
        .await;
        let catalog = server.catalog(true, None);
        let mut req = request(kind, CatalogSort::Popular);
        req.genre = Some("Western".into());
        let page = catalog.browse(&req).await.unwrap();
        assert!(page.items.is_empty());
        assert!(page.next_cursor.is_some());
        let peak = server.peak();
        assert!((2..=4).contains(&peak), "{kind:?}: concurrent upstream pages: {peak}");
        assert_eq!(server.asked().len(), 6, "{kind:?}: six pages stayed within the scan cap");
    }
}

#[tokio::test]
async fn cache_is_fresh_for_six_hours_then_stale_on_failure_and_disk_shared() {
    let hits = Arc::new(AtomicUsize::new(0));
    let failing = Arc::new(Mutex::new(false));
    let (route_hits, route_failing) = (hits.clone(), failing.clone());
    let server = Server::start(move |_, path| {
        if path == "/catalog/movie/top.json" {
            route_hits.fetch_add(1, Ordering::SeqCst);
            if *route_failing.lock().unwrap() {
                Reply::status(503)
            } else {
                Reply::ok(fixture("catalog-movie-top.json"))
            }
        } else {
            Reply::status(404)
        }
    })
    .await;
    let dir = scratch_dir("fresh");
    let req = request(CatalogType::Movies, CatalogSort::Popular);

    let first = server.catalog(true, Some(&dir)).browse(&req).await.unwrap();
    assert_eq!(first.items.len(), 24);
    assert_eq!(hits.load(Ordering::SeqCst), 1);
    let again = server.catalog(true, Some(&dir)).browse(&req).await.unwrap();
    assert_eq!(again.items, first.items);
    assert_eq!(hits.load(Ordering::SeqCst), 1, "fresh memory then fresh disk asks no one");

    age_files(&dir, Duration::from_secs(7 * 60 * 60));
    *failing.lock().unwrap() = true;
    let stale = server.catalog(true, Some(&dir)).browse(&req).await.unwrap();
    assert!(stale.stale);
    assert!(!stale.offline);
    assert_eq!(stale.items, first.items);
    assert_eq!(hits.load(Ordering::SeqCst), 3, "the expired copy is fetched again and its 503 is retried");

    *failing.lock().unwrap() = false;
    let fresh = server.catalog(true, Some(&dir)).browse(&req).await.unwrap();
    assert!(!fresh.stale);
    assert_eq!(hits.load(Ordering::SeqCst), 4, "a stale answer does not poison the hot cache");

    let empty = scratch_dir("missing");
    *failing.lock().unwrap() = true;
    let error = server.catalog(true, Some(&empty)).browse(&req).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::FetchFailed);
    assert_eq!(error.message, "cannot list the Cinemeta catalog: HTTP 503");
    assert!(error.hint.is_some());
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&empty);
}

#[tokio::test]
async fn offline_browse_never_uses_the_network_and_ends_missing_pages_gracefully() {
    let server = Server::start(|_, path| match path {
        "/catalog/movie/top.json" => Reply::ok(fixture("catalog-movie-top.json")),
        _ => Reply::status(404),
    })
    .await;
    let dir = scratch_dir("offline");
    let req = request(CatalogType::Movies, CatalogSort::Popular);
    let online = server.catalog(true, Some(&dir)).browse(&req).await.unwrap();
    assert_eq!(online.items.len(), 24);
    assert_eq!(server.asked(), ["/catalog/movie/top.json"]);

    let offline = server.catalog(false, Some(&dir));
    let first = offline.browse(&req).await.unwrap();
    assert_eq!(first.items, online.items);
    assert!(first.offline && !first.stale);
    let mut cursor = first.next_cursor.clone();
    let mut total = first.items.len();
    while let Some(next) = cursor {
        let mut more_req = req.clone();
        more_req.cursor = Some(next);
        let page = offline.browse(&more_req).await.unwrap();
        assert!(page.offline && !page.stale);
        total += page.items.len();
        cursor = page.next_cursor.clone();
    }
    assert_eq!(total, 49, "the cached page answers in full, then the missing skip=50 ends the stream");
    assert_eq!(server.asked(), ["/catalog/movie/top.json"], "offline mode made no request");

    age_files(&dir, Duration::from_secs(7 * 60 * 60));
    let aged = offline.browse(&req).await.unwrap();
    assert_eq!(aged.items.len(), 24, "offline uses cached pages regardless of age");
    assert!(aged.offline && !aged.stale);
    assert_eq!(server.asked().len(), 1);

    let empty = server.catalog(false, Some(&scratch_dir("offline-empty"))).browse(&req).await.unwrap();
    assert!(empty.items.is_empty());
    assert!(empty.offline);
    assert!(!empty.truncated);
    assert_eq!(empty.next_cursor, None);
    assert_eq!(server.asked().len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn concurrent_identical_pages_share_one_upstream_fetch() {
    let hits = Arc::new(AtomicUsize::new(0));
    let route_hits = hits.clone();
    let server = Server::start(move |_, path| {
        if path == "/catalog/movie/top.json" {
            route_hits.fetch_add(1, Ordering::SeqCst);
            Reply::ok(fixture("catalog-movie-top.json")).delayed(Duration::from_millis(50))
        } else {
            Reply::status(404)
        }
    })
    .await;
    let catalog = server.catalog(true, None);
    let req = request(CatalogType::Movies, CatalogSort::Popular);
    let (first, second) = tokio::join!(catalog.browse(&req), catalog.browse(&req));
    assert_eq!(first.unwrap().items.len(), 24);
    assert_eq!(second.unwrap().items.len(), 24);
    assert_eq!(hits.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn catalog_client_follows_allowed_redirects_and_refuses_others_and_oversize() {
    let small =
        br#"{"metas":[{"id":"tt0000001","type":"movie","name":"Redirected","releaseInfo":"2020"}],"hasMore":false}"#;
    let server = Server::start(move |base, path| match path {
        "/catalog/movie/top.json" => Reply::redirect(format!("{base}/moved.json")),
        "/moved.json" => Reply::ok(small.to_vec()),
        _ => Reply::status(404),
    })
    .await;
    let catalog = server.catalog(true, None);
    let page = catalog.browse(&request(CatalogType::Movies, CatalogSort::Popular)).await.unwrap();
    assert_eq!(ids(&page), ["tt0000001"]);
    assert_eq!(server.asked(), ["/catalog/movie/top.json", "/moved.json"]);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let count_port = listener.local_addr().unwrap().port();
    let connections = Arc::new(AtomicUsize::new(0));
    let counted = connections.clone();
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            counted.fetch_add(1, Ordering::SeqCst);
            drop(socket);
        }
    });
    let away = Server::start(move |_, path| {
        if path == "/catalog/movie/top.json" {
            Reply::redirect(format!("http://127.0.0.1:{count_port}/catalog/movie/top.json"))
        } else {
            Reply::status(404)
        }
    })
    .await;
    let error = away.catalog(true, None).browse(&request(CatalogType::Movies, CatalogSort::Popular)).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::FetchFailed);
    assert_eq!(connections.load(Ordering::SeqCst), 0, "the disallowed redirect target was never connected to");
    assert_eq!(away.asked(), ["/catalog/movie/top.json"]);

    let wide = Server::start(|_, _| Reply::ok(vec![b' '; (1 << 20) + 1])).await;
    let error = wide.catalog(true, None).browse(&request(CatalogType::Movies, CatalogSort::Popular)).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::FetchFailed);
    assert!(error.message.contains("larger than 1 MiB"), "{}", error.message);

    let strict = Catalog::new(&CatalogConfig {
        online: true,
        endpoint: Some(server.base.clone()),
        imdb_endpoint: None,
        anilist_endpoint: None,
        wikidata_endpoint: None,
        cache_dir: None,
    })
    .unwrap();
    let error = strict.browse(&request(CatalogType::Movies, CatalogSort::Popular)).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::FetchFailed);
    assert_eq!(
        server.asked(),
        ["/catalog/movie/top.json", "/moved.json"],
        "a plain loopback endpoint needs allow_plain_http_from"
    );
}

#[tokio::test]
async fn catalog_rows_remember_poster_and_background_for_art_without_a_details_fetch() {
    let poster = fixture("poster-small-tt1727587.jpg");
    let served = poster.clone();
    let server = Server::start(move |base, path| {
        if path == "/catalog/movie/top.json" {
            let body = format!(
                r#"{{"metas":[{{"id":"tt1727587","type":"movie","name":"Sintel","releaseInfo":"2010","imdbRating":"7.6","genres":["Animation"],"poster":"{base}/images/poster/small/tt1727587/img","background":"{base}/images/background/medium/tt1727587/img"}}],"hasMore":false}}"#
            );
            Reply::ok(body.into_bytes())
        } else if path.starts_with("/images/") {
            Reply::ok(served.clone())
        } else {
            Reply::status(404)
        }
    })
    .await;
    let catalog = server.catalog(true, None);
    let page = catalog.browse(&request(CatalogType::Movies, CatalogSort::Popular)).await.unwrap();
    assert_eq!(ids(&page), ["tt1727587"]);

    let poster_url = catalog.picture_address(&id("tt1727587"), ArtKind::Poster).await.unwrap().unwrap();
    let background_url = catalog.picture_address(&id("tt1727587"), ArtKind::Background).await.unwrap().unwrap();
    assert_eq!(poster_url.as_str(), format!("{}/images/poster/small/tt1727587/img", server.base));
    assert_eq!(background_url.as_str(), format!("{}/images/background/medium/tt1727587/img", server.base));
    let picture = catalog.art(&id("tt1727587"), ArtKind::Background).await.unwrap();
    assert_eq!(picture.bytes.as_slice(), poster.as_slice());
    assert_eq!(server.asked(), ["/catalog/movie/top.json", "/images/background/medium/tt1727587/img"]);
    assert_eq!(GENRES.len(), 19);
}
