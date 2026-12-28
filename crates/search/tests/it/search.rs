use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use torrential_core::error::Details;
use torrential_core::title::{Namesakes, Wanted};
use torrential_core::{Category, ErrorCode, Flag, HexPrefix, SearchQuery, SourceOutcome};
use torrential_search::{
    CheckPriority, Fetched, Privacy, Progress, ResultCache, SavedLink, Search, SearchConfig, TorznabConfig,
};

#[derive(Clone)]
struct Reply {
    status: u16,
    body: Vec<u8>,
    delay: Duration,
    stall: Duration,
    content_length: bool,
    location: Option<String>,
}

fn ok(body: Vec<u8>) -> Reply {
    Reply { status: 200, body, delay: Duration::ZERO, stall: Duration::ZERO, content_length: true, location: None }
}

fn status(code: u16) -> Reply {
    let body = b"no".to_vec();
    Reply { status: code, body, delay: Duration::ZERO, stall: Duration::ZERO, content_length: true, location: None }
}

fn redirect(code: u16, to: &str) -> Reply {
    Reply { location: Some(to.to_string()), ..status(code) }
}

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)).unwrap()
}

struct Server {
    base: String,
    hits: Arc<Mutex<HashMap<&'static str, usize>>>,
}

impl Server {
    async fn start(routes: Vec<(&'static str, Vec<Reply>)>) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let hits: Arc<Mutex<HashMap<&'static str, usize>>> = Arc::default();
        let (routes, counter) = (Arc::new(routes), hits.clone());
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let (routes, counter) = (routes.clone(), counter.clone());
                tokio::spawn(async move {
                    let mut head = Vec::new();
                    let mut buf = [0u8; 4096];
                    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                        match socket.read(&mut buf).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => head.extend_from_slice(&buf[..n]),
                        }
                    }
                    let path = String::from_utf8_lossy(&head).split_whitespace().nth(1).unwrap_or("/").to_string();
                    let reply = match routes.iter().find(|(prefix, _)| path.starts_with(prefix)) {
                        Some((prefix, replies)) => {
                            let mut counter = counter.lock().unwrap();
                            let n = counter.entry(*prefix).or_insert(0);
                            *n += 1;
                            replies[(*n - 1).min(replies.len() - 1)].clone()
                        }
                        None => status(404),
                    };
                    tokio::time::sleep(reply.delay).await;
                    let mut response = format!("HTTP/1.1 {} X\r\nConnection: close\r\n", reply.status);
                    if let Some(location) = &reply.location {
                        response.push_str(&format!("Location: {location}\r\n"));
                    }
                    if reply.content_length {
                        response.push_str(&format!("Content-Length: {}\r\n", reply.body.len()));
                    }
                    response.push_str("\r\n");
                    let _ = socket.write_all(response.as_bytes()).await;
                    let _ = socket.flush().await;
                    tokio::time::sleep(reply.stall).await;
                    let _ = socket.write_all(&reply.body).await;
                    let _ = socket.shutdown().await;
                });
            }
        });
        Server { base, hits }
    }

    fn hits(&self, prefix: &str) -> usize {
        self.hits.lock().unwrap().get(prefix).copied().unwrap_or(0)
    }

    fn config(&self, sources: &[&str]) -> SearchConfig {
        let endpoints: BTreeMap<String, String> =
            sources.iter().map(|s| (s.to_string(), format!("{}/{s}/", self.base))).collect();
        SearchConfig { endpoints, live_checks: 0, ..SearchConfig::default() }
    }
}

fn query(text: &str, sources: &[&str]) -> SearchQuery {
    SearchQuery { sources: sources.iter().map(|s| s.to_string()).collect(), timeout_ms: 3000, ..SearchQuery::new(text) }
}

fn outcomes(result: &torrential_core::SearchResult) -> Vec<(String, SourceOutcome)> {
    result.sources.iter().map(|r| (r.source.clone(), r.outcome.clone())).collect()
}

#[tokio::test]
async fn merges_two_indexes_into_one_ranked_list() {
    let server = Server::start(vec![
        ("/knaben/v2/search", vec![ok(fixture("knaben/v2-search-ubuntu.json"))]),
        ("/apibay/q.php", vec![ok(fixture("apibay/q.php-ubuntu.json"))]),
    ])
    .await;
    let search = Search::new(&server.config(&["knaben", "apibay"]), ResultCache::new()).unwrap();
    let mut q = query("ubuntu", &["knaben", "apibay"]);
    q.limit = 200;

    let result = search.search(&q).await.unwrap();

    assert_eq!(
        outcomes(&result),
        [("knaben".into(), SourceOutcome::Ok { results: 98 }), ("apibay".into(), SourceOutcome::Ok { results: 100 })]
    );
    assert_eq!(result.total, 158);
    let lts = result.releases.iter().find(|r| r.name == "Ubuntu 22.04 LTS").unwrap();
    assert_eq!(lts.id.to_ref(), "2c6b6858d61da9543d4231a71db4b1c9264b0685");
    assert_eq!(lts.sources, ["knaben", "apibay"]);
    assert_eq!((lts.seeders, lts.leechers), (Some(28), Some(9)));
    assert_eq!(lts.size, Some(3_654_957_056));
    assert_eq!(lts.flags.iter().collect::<Vec<_>>(), [&Flag::Trusted]);
    let escaped = result.releases.iter().find(|r| r.id.to_ref().starts_with("c426b415")).unwrap();
    assert_eq!(escaped.name, "Linux Command Line (Hands-On) Ubuntu Linux & Linux Scripting");
    assert_eq!(escaped.size, Some(2_464_274_774));
    assert_eq!((escaped.seeders, escaped.leechers), (Some(9), Some(2)));
}

// Windows retries a refused connection for about two seconds, past the search's deadline, so it reads as a timeout.
#[cfg(unix)]
#[tokio::test]
async fn every_source_failing_is_providers_unavailable() {
    let refused = TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap();
    let server = Server::start(vec![
        ("/knaben/", vec![status(503)]),
        ("/archive.org/", vec![ok(b"<html>Just a moment...</html>".to_vec())]),
    ])
    .await;
    let mut config = server.config(&["knaben", "archive.org"]);
    config.endpoints.insert("apibay".into(), format!("http://{refused}/"));
    let search = Search::new(&config, ResultCache::new()).unwrap();

    let err = search.search(&query("ubuntu", &["knaben", "apibay", "archive.org"])).await.unwrap_err();

    assert_eq!(err.code, ErrorCode::ProvidersUnavailable);
    assert_eq!(err.message, "all sources failed (archive.org, knaben, apibay)");
    let Some(Details::Sources(reports)) = err.details else { panic!("no source reports") };
    let kinds: Vec<(&str, &str)> = reports
        .iter()
        .map(|r| {
            let kind = match &r.outcome {
                SourceOutcome::Http { status: 503 } => "http 503",
                SourceOutcome::Connect { .. } => "connect",
                SourceOutcome::BadResponse { .. } => "bad_response",
                _ => "other",
            };
            (r.source.as_str(), kind)
        })
        .collect();
    assert_eq!(kinds, [("archive.org", "bad_response"), ("knaben", "http 503"), ("apibay", "connect")]);
    assert_eq!(server.hits("/knaben/"), 2);
}

#[tokio::test]
async fn failure_reasons_never_carry_terminal_escapes() {
    let hostile =
        b"<?xml version=\"1.0\"?><error code=\"1\" description=\"\x1b]52;c;cm0gLXJm\x07\x1b[2Jgone\"/>".to_vec();
    let server =
        Server::start(vec![("/nyaa/", vec![ok(hostile)]), ("/apibay/", vec![ok(fixture("apibay/q.php-ubuntu.json"))])])
            .await;
    let search = Search::new(&server.config(&["nyaa", "apibay"]), ResultCache::new()).unwrap();

    let result = search.search(&query("ubuntu", &["nyaa", "apibay"])).await.unwrap();

    assert_eq!(
        outcomes(&result)[1],
        ("nyaa".into(), SourceOutcome::BadResponse { reason: "indexer error 1: gone".into() })
    );
}

#[tokio::test]
async fn retries_once_after_a_5xx_but_not_after_a_4xx() {
    let server = Server::start(vec![
        ("/apibay/", vec![status(502), ok(fixture("apibay/q.php-ubuntu.json"))]),
        ("/knaben/", vec![status(404)]),
    ])
    .await;
    let search = Search::new(&server.config(&["knaben", "apibay"]), ResultCache::new()).unwrap();

    let result = search.search(&query("ubuntu", &["knaben", "apibay"])).await.unwrap();

    assert_eq!(
        outcomes(&result),
        [("knaben".into(), SourceOutcome::Http { status: 404 }), ("apibay".into(), SourceOutcome::Ok { results: 100 })]
    );
    assert_eq!((server.hits("/apibay/"), server.hits("/knaben/")), (2, 1));
}

#[tokio::test]
async fn a_response_that_never_starts_is_retried_once() {
    let stalled = Reply { delay: Duration::from_secs(10), ..ok(Vec::new()) };
    let server = Server::start(vec![("/apibay/", vec![stalled, ok(fixture("apibay/q.php-ubuntu.json"))])]).await;
    let search = Search::new(&server.config(&["apibay"]), ResultCache::new()).unwrap();

    let result = search.search(&query("ubuntu", &["apibay"])).await.unwrap();

    assert_eq!(outcomes(&result), [("apibay".into(), SourceOutcome::Ok { results: 100 })]);
    assert_eq!(server.hits("/apibay/"), 2);
}

#[tokio::test]
async fn a_short_budget_waits_for_its_only_request() {
    let slow = Reply { delay: Duration::from_millis(200), ..ok(fixture("apibay/q.php-ubuntu.json")) };
    let server = Server::start(vec![("/apibay/", vec![slow])]).await;
    let search = Search::new(&server.config(&["apibay"]), ResultCache::new()).unwrap();
    let mut q = query("ubuntu", &["apibay"]);
    q.timeout_ms = 500;

    let result = search.search(&q).await.unwrap();

    assert_eq!(outcomes(&result), [("apibay".into(), SourceOutcome::Ok { results: 100 })]);
    assert_eq!(server.hits("/apibay/"), 1);
}

#[tokio::test]
async fn torznab_is_asked_only_once() {
    let server =
        Server::start(vec![("/torznab/api", vec![status(503), ok(fixture("torznab/jackett-ubuntu.xml"))])]).await;
    let config = SearchConfig {
        torznab: vec![TorznabConfig {
            name: "jackett".into(),
            url: format!("{}/torznab/api", server.base),
            api_key: None,
            privacy: Privacy::Unknown,
        }],
        ..SearchConfig::default()
    };
    let search = Search::new(&config, ResultCache::new()).unwrap();

    let err = search.search(&query("ubuntu", &["jackett"])).await.unwrap_err();

    let Some(Details::Sources(reports)) = err.details else { panic!("no source reports") };
    assert_eq!(reports[0].outcome, SourceOutcome::Http { status: 503 });
    assert_eq!(server.hits("/torznab/api"), 1);
}

#[tokio::test]
async fn a_reconfigured_search_asks_the_new_indexers_and_drops_the_old() {
    let server = Server::start(vec![("/torznab/api", vec![ok(fixture("torznab/jackett-ubuntu.xml"))])]).await;
    let search = Search::new(&SearchConfig::default(), ResultCache::new()).unwrap();
    let unknown = search.search(&query("ubuntu", &["romania"])).await.unwrap_err();
    assert_eq!(unknown.message, "unknown source \"romania\"");

    let indexer = TorznabConfig {
        name: "romania".into(),
        url: format!("{}/torznab/api", server.base),
        api_key: None,
        privacy: Privacy::Unknown,
    };
    let config = SearchConfig { torznab: vec![indexer], ..SearchConfig::default() };
    search.reconfigure(&config).unwrap();
    let found = search.search(&query("ubuntu", &["romania"])).await.unwrap();
    assert_eq!(outcomes(&found), [("romania".into(), SourceOutcome::Ok { results: 3 })]);

    let twice = TorznabConfig {
        name: "romania".into(),
        url: format!("{}/torznab/api", server.base),
        api_key: None,
        privacy: Privacy::Unknown,
    };
    let refused = search
        .reconfigure(&SearchConfig { torznab: vec![twice.clone(), twice], ..SearchConfig::default() })
        .unwrap_err();
    assert_eq!(refused.message, "source name \"romania\" is used twice");
    assert!(search.sources().iter().any(|s| s.name == "romania"), "a refused change keeps the sources it had");

    let nyaa = TorznabConfig {
        name: "nyaa".into(),
        url: format!("{}/torznab/api", server.base),
        api_key: None,
        privacy: Privacy::Unknown,
    };
    search.reconfigure(&SearchConfig { torznab: vec![nyaa], ..SearchConfig::default() }).unwrap();
    let replaced = search.search(&query("ubuntu", &["nyaa"])).await.unwrap();
    assert_eq!(outcomes(&replaced), [("nyaa".into(), SourceOutcome::Ok { results: 3 })], "the feed takes nyaa's place");
    assert_eq!(server.hits("/torznab/api"), 2);

    search.reconfigure(&SearchConfig::default()).unwrap();
    assert!(search.search(&query("ubuntu", &["romania"])).await.is_err());
}

#[tokio::test]
async fn an_oversized_answer_is_an_error_not_a_truncated_list() {
    let mut huge = fixture("apibay/q.php-ubuntu.json");
    huge.resize(5 << 20, b' ');
    let server = Server::start(vec![
        ("/apibay/", vec![Reply { content_length: false, ..ok(huge) }]),
        ("/knaben/", vec![ok(fixture("knaben/v2-search-ubuntu.json"))]),
    ])
    .await;
    let search = Search::new(&server.config(&["knaben", "apibay"]), ResultCache::new()).unwrap();

    let result = search.search(&query("ubuntu", &["knaben", "apibay"])).await.unwrap();

    assert_eq!(
        outcomes(&result)[1],
        ("apibay".into(), SourceOutcome::BadResponse { reason: "response larger than 4194304 bytes".into() })
    );
}

#[tokio::test]
async fn a_repeat_search_is_served_from_the_cache_unless_fresh() {
    let server = Server::start(vec![
        ("/apibay/", vec![ok(fixture("apibay/q.php-ubuntu.json"))]),
        ("/knaben/", vec![status(503)]),
    ])
    .await;
    let search = Search::new(&server.config(&["knaben", "apibay"]), ResultCache::new()).unwrap();
    let q = query("Ubuntu", &["knaben", "apibay"]);

    let first = search.search(&q).await.unwrap();
    let mut narrower = query("ubuntu", &["knaben", "apibay"]);
    narrower.min_seeds = Some(30);
    let second = search.search(&narrower).await.unwrap();
    let fresh = search.search(&SearchQuery { fresh: true, ..q.clone() }).await.unwrap();

    assert_eq!(outcomes(&first)[1], ("apibay".into(), SourceOutcome::Ok { results: 100 }));
    assert_eq!(outcomes(&second)[1], ("apibay".into(), SourceOutcome::Cached { results: 100 }));
    let seeded: Vec<(&str, Option<u32>)> = second.releases.iter().map(|r| (r.name.as_str(), r.seeders)).collect();
    assert_eq!(seeded, [("ubuntu-24.04.1-desktop-amd64.iso", Some(51)), ("Ubuntu 22.04 LTS", Some(37))]);
    assert_eq!(outcomes(&fresh)[1], ("apibay".into(), SourceOutcome::Ok { results: 100 }));
    assert_eq!((server.hits("/apibay/"), server.hits("/knaben/")), (2, 4));
}

#[tokio::test]
async fn a_failing_source_is_remembered_until_fresh() {
    let server = Server::start(vec![("/apibay/", vec![status(404), ok(fixture("apibay/q.php-ubuntu.json"))])]).await;
    let search = Search::new(&server.config(&["apibay"]), ResultCache::new()).unwrap();
    let q = query("ubuntu", &["apibay"]);

    assert_eq!(search.search(&q).await.unwrap_err().code, ErrorCode::ProvidersUnavailable);
    assert_eq!(search.search(&q).await.unwrap_err().code, ErrorCode::ProvidersUnavailable);
    assert_eq!(server.hits("/apibay/"), 1, "a remembered failure does not wait on the source");
    let fresh = search.search(&SearchQuery { fresh: true, ..q }).await.unwrap();
    assert_eq!(outcomes(&fresh), [("apibay".into(), SourceOutcome::Ok { results: 100 })]);
    assert_eq!(server.hits("/apibay/"), 2);
}

#[tokio::test]
async fn two_concurrent_identical_searches_ask_the_source_once() {
    let slow = Reply { delay: Duration::from_millis(100), ..ok(fixture("apibay/q.php-ubuntu.json")) };
    let server = Server::start(vec![("/apibay/", vec![slow])]).await;
    let search = Search::new(&server.config(&["apibay"]), ResultCache::new()).unwrap();
    let q = query("ubuntu", &["apibay"]);

    let (first, second) = tokio::join!(search.search(&q), search.search(&q));
    let first = first.unwrap();
    let second = second.unwrap();

    assert!(!first.releases.is_empty());
    assert_eq!(outcomes(&first), [("apibay".into(), SourceOutcome::Ok { results: 100 })]);
    assert_eq!(outcomes(&second), [("apibay".into(), SourceOutcome::Cached { results: 100 })]);
    assert_eq!(server.hits("/apibay/"), 1, "one source query for both searches");
}

#[tokio::test]
async fn a_shared_cache_does_not_answer_for_another_endpoint() {
    let first = Server::start(vec![("/apibay/", vec![ok(fixture("apibay/q.php-ubuntu.json"))])]).await;
    let mirror = Server::start(vec![("/apibay/", vec![ok(fixture("apibay/q.php-ubuntu.json"))])]).await;
    let cache = ResultCache::new();
    let q = query("ubuntu", &["apibay"]);

    Search::new(&first.config(&["apibay"]), cache.clone()).unwrap().search(&q).await.unwrap();
    let moved = Search::new(&mirror.config(&["apibay"]), cache).unwrap().search(&q).await.unwrap();

    assert_eq!(outcomes(&moved), [("apibay".into(), SourceOutcome::Ok { results: 100 })]);
    assert_eq!(mirror.hits("/apibay/"), 1);
}

#[tokio::test]
async fn torznab_keys_stay_out_of_results_but_resolve_for_the_engine() {
    let server = Server::start(vec![("/torznab/api", vec![ok(fixture("torznab/jackett-ubuntu.xml"))])]).await;
    let config = SearchConfig {
        torznab: vec![TorznabConfig {
            name: "jackett".into(),
            url: format!("{}/torznab/api", server.base),
            api_key: Some("k3y".into()),
            privacy: Privacy::Unknown,
        }],
        ..SearchConfig::default()
    };
    let cache = ResultCache::new();
    let search = Search::new(&config, cache.clone()).unwrap();

    let result = search.search(&query("ubuntu", &["jackett"])).await.unwrap();

    assert_eq!(result.releases.len(), 2);
    assert!(!format!("{result:?}").contains("k3y"));
    assert!(!serde_json::to_string(&result).unwrap().contains("k3y"));
    let locator = result.releases.iter().find(|r| r.id.to_ref().starts_with('u')).unwrap();
    let resolved = cache.find(&locator.id.to_ref().parse().unwrap());
    assert_eq!(
        resolved[0].torrent_url.as_deref(),
        Some("http://127.0.0.1:9117/dl/privatehd/?jackett_apikey=k3y&path=def&file=ubuntu")
    );
}

#[tokio::test]
async fn a_public_torznab_source_shows_its_public_trackers_but_hides_its_keyed_link() {
    let server = Server::start(vec![("/torznab/api", vec![ok(fixture("torznab/jackett-ubuntu.xml"))])]).await;
    let config = SearchConfig {
        torznab: vec![TorznabConfig {
            name: "jackett".into(),
            url: format!("{}/torznab/api", server.base),
            api_key: Some("k3y".into()),
            privacy: Privacy::Public,
        }],
        live_checks: 0,
        ..SearchConfig::default()
    };
    let cache = ResultCache::new();
    let search = Search::new(&config, cache.clone()).unwrap();

    let result = search.search(&query("ubuntu", &["jackett"])).await.unwrap();

    let hashed = result.releases.iter().find(|r| r.name == "ubuntu-26.04-desktop-amd64.iso").unwrap();
    assert!(hashed.magnet.as_deref().unwrap().contains("tr=udp%3A%2F%2Ftracker.opentrackr.org%3A1337%2Fannounce"));
    assert_eq!((hashed.torrent_url.as_deref(), hashed.info_url.as_deref()), (None, None));
    let saved = cache.saved_link(&hashed.id).unwrap();
    assert_eq!(saved.url, "http://127.0.0.1:9117/dl/thepiratebay/?path=abc&file=ubuntu");
    assert_eq!(saved.key_params, vec!["jackett_apikey".to_string()]);
}

#[tokio::test]
async fn a_new_torznab_key_is_not_answered_from_the_old_one() {
    let server = Server::start(vec![("/torznab/api", vec![ok(fixture("torznab/jackett-ubuntu.xml"))])]).await;
    let config = |key: &str| SearchConfig {
        torznab: vec![TorznabConfig {
            name: "jackett".into(),
            url: format!("{}/torznab/api", server.base),
            api_key: Some(key.into()),
            privacy: Privacy::Unknown,
        }],
        ..SearchConfig::default()
    };
    let cache = ResultCache::new();
    let q = query("ubuntu", &["jackett"]);

    Search::new(&config("old"), cache.clone()).unwrap().search(&q).await.unwrap();
    let rekeyed = Search::new(&config("new"), cache).unwrap().search(&q).await.unwrap();

    assert_eq!(outcomes(&rekeyed), [("jackett".into(), SourceOutcome::Ok { results: 3 })]);
    assert_eq!(server.hits("/torznab/api"), 2);
}

#[tokio::test]
async fn returned_releases_resolve_by_id_prefix() {
    let server = Server::start(vec![("/apibay/", vec![ok(fixture("apibay/q.php-ubuntu.json"))])]).await;
    let cache = ResultCache::new();
    let search = Search::new(&server.config(&["apibay"]), cache.clone()).unwrap();

    search.search(&query("ubuntu 22.04", &["apibay"])).await.unwrap();

    let prefix: HexPrefix = "2c6b68".parse().unwrap();
    let found: Vec<String> = cache.find(&prefix).into_iter().map(|r| r.name).collect();
    assert_eq!(found, ["Ubuntu 22.04 LTS"]);
    assert_eq!(cache.find(&"ffff00".parse().unwrap()), []);
}

#[tokio::test]
async fn a_title_with_an_apostrophe_finds_releases_that_write_it_either_way() {
    let row = |hash: &str, name: &str| {
        format!(r#"{{"id":"7","name":"{name}","info_hash":"{}","seeders":"9","size":"9"}}"#, hash.repeat(20))
    };
    let (with, without) = (row("ab", "Mirra's Lantern 1080p"), row("cd", "Mirras.Lantern.720p"));
    let spaced = ("/apibay/q.php?q=mirra%20s%20lantern&", vec![ok(format!("[{with}]").into())]);
    let joined = ("/apibay/q.php?q=mirras%20lantern&", vec![ok(format!("[{without},{with}]").into())]);

    // The second server fails the spaced spelling, which must not lose the other one's releases.
    for routes in [vec![spaced, joined.clone()], vec![joined]] {
        let server = Server::start(routes).await;
        let search = Search::new(&server.config(&["apibay"]), ResultCache::new()).unwrap();
        let result = search.search(&query("Mirra’s Lantern", &["apibay"])).await.unwrap();
        assert_eq!(outcomes(&result), [("apibay".into(), SourceOutcome::Ok { results: 2 })]);
    }
}

#[tokio::test]
async fn a_plain_title_outranks_bigger_remasters() {
    let answer = fixture("archive.org/advancedsearch.php-night-of-the-living-dead-1968.json");
    let server = Server::start(vec![("/archive.org/advancedsearch.php", vec![ok(answer)])]).await;
    let search = Search::new(&server.config(&["archive.org"]), ResultCache::new()).unwrap();
    let q = SearchQuery { category: Some(Category::Video), ..query("night of the living dead 1968", &["archive.org"]) };

    let result = search.search(&q).await.unwrap();

    let top: Vec<(&str, Option<u64>)> = result.releases.iter().take(4).map(|r| (r.name.as_str(), r.size)).collect();
    assert_eq!(
        top,
        [
            ("Night of the Living Dead (1968)", Some(1_173_905_628)),
            ("Night of the Living Dead (1968)", Some(1_173_905_516)),
            ("Night of the Living Dead (1968)", Some(553_635_842)),
            ("Night of the Living Dead (1968)", Some(1_965_163_851)),
        ]
    );
}

#[tokio::test]
async fn progress_shows_each_answer_and_the_final_ranking_is_unchanged() {
    let late = |body: Vec<u8>, ms: u64| Reply { delay: Duration::from_millis(ms), ..ok(body) };
    let server = Server::start(vec![
        ("/knaben/", vec![ok(fixture("knaben/v2-search-ubuntu.json"))]),
        ("/apibay/", vec![late(fixture("apibay/q.php-ubuntu.json"), 300)]),
        ("/nyaa/", vec![Reply { delay: Duration::from_millis(600), ..status(404) }]),
    ])
    .await;
    let sources = ["knaben", "apibay", "nyaa"];
    let mut q = query("ubuntu", &sources);
    q.limit = 200;
    let streamed = Search::new(&server.config(&sources), ResultCache::new()).unwrap();
    let updates = Arc::new(Mutex::new(Vec::<Progress>::new()));
    let sink = updates.clone();
    let profile = q.profile.clone();
    let last = streamed
        .search_with_checks(
            &q,
            move || profile.clone(),
            move |p| sink.lock().unwrap().push(p),
            CheckPriority::Background,
        )
        .await
        .unwrap()
        .result;
    let updates = updates.lock().unwrap().clone();
    let whole = Search::new(&server.config(&sources), ResultCache::new()).unwrap().search(&q).await.unwrap();

    let seen: Vec<String> = updates
        .iter()
        .map(|p| format!("{:?} total {} pending {:?}", outcomes(&p.result), p.result.total, p.pending))
        .collect();
    assert_eq!(
        seen,
        [
            r#"[("knaben", Ok { results: 98 })] total 97 pending ["apibay", "nyaa"]"#,
            r#"[("knaben", Ok { results: 98 }), ("apibay", Ok { results: 100 })] total 158 pending ["nyaa"]"#,
        ]
    );
    assert_eq!(outcomes(&last)[2], ("nyaa".into(), SourceOutcome::Http { status: 404 }));
    assert_eq!(last.releases, whole.releases);
    assert_eq!(last.releases, updates[1].result.releases);
}

#[tokio::test]
async fn a_title_searches_each_of_its_queries_and_reports_each_source_that_lists_video_once() {
    let row = |hash: char, name: &str, seeders: u32, size: u64| {
        format!(
            r#"{{"id":"1","name":"{name}","info_hash":"{}","leechers":"1","seeders":"{seeders}","size":"{size}","num_files":"1","username":"u","added":"1600000000","status":"member","category":"207","imdb":""}}"#,
            hash.to_string().repeat(40)
        )
    };
    let bluray = row('a', "Night.of.the.Living.Dead.1968.1080p.BluRay.x264-GRP", 40, 6_000_000_000);
    let dated = format!("[{bluray},{}]", row('b', "Night of the Living Dead (1990) 1080p BluRay", 90, 9_000_000_000));
    let yearless = format!("[{bluray},{}]", row('c', "Night.of.the.Living.Dead.720p.WEB.x264", 12, 2_000_000_000));
    let late = |body: String| Reply { delay: Duration::from_millis(100), ..ok(body.into_bytes()) };
    let server = Server::start(vec![
        ("/apibay/q.php?q=night%20of%20the%20living%20dead%201968&", vec![ok(dated.into_bytes())]),
        ("/apibay/q.php?q=night%20of%20the%20living%20dead&", vec![late(yearless)]),
        ("/knaben/", vec![status(404)]),
    ])
    .await;
    let sources = ["knaben", "apibay"];
    let wanted = Wanted {
        name: "Night of the Living Dead".into(),
        year: Some(1968),
        second_year: None,
        rival_years: Vec::new(),
        episode: None,
        namesakes: Namesakes::Leading,
        runtime: Some(Duration::from_secs(96 * 60)),
        season_episodes: None,
        countries: Default::default(),
        absolute: None,
        aliases: Vec::new(),
        anime: false,
        languages: Vec::new(),
    };
    let q = SearchQuery { wanted: Some(wanted), ..query("night of the living dead", &sources) };
    let search = Search::new(&server.config(&sources), ResultCache::new()).unwrap();
    let updates = Arc::new(Mutex::new(Vec::<Progress>::new()));
    let sink = updates.clone();
    let profile = q.profile.clone();
    let result = search
        .search_with_checks(
            &q,
            move || profile.clone(),
            move |p| sink.lock().unwrap().push(p),
            CheckPriority::Background,
        )
        .await
        .unwrap()
        .result;
    let updates = updates.lock().unwrap().clone();

    let spans: Vec<(&str, String)> =
        result.releases.iter().map(|r| (r.name.as_str(), r.span.map(|s| s.to_string()).unwrap_or_default())).collect();
    assert_eq!(
        spans,
        [
            ("Night.of.the.Living.Dead.1968.1080p.BluRay.x264-GRP", "film".to_string()),
            ("Night.of.the.Living.Dead.720p.WEB.x264", "film".to_string()),
        ]
    );
    assert_eq!(
        outcomes(&result),
        [("knaben".into(), SourceOutcome::Http { status: 404 }), ("apibay".into(), SourceOutcome::Ok { results: 4 })]
    );
    assert_eq!(updates.last().map(|p| p.pending.clone()), Some(vec!["apibay".to_string()]));
    assert_eq!(server.hits("/apibay/q.php?q=night%20of%20the%20living%20dead%201968&"), 1);
    assert_eq!(server.hits("/apibay/q.php?q=night%20of%20the%20living%20dead&"), 1);
    assert_eq!(server.hits("/knaben/"), 2);

    let repeated = search.search(&q).await.unwrap();
    assert_eq!(server.hits("/apibay/q.php?q=night%20of%20the%20living%20dead%201968&"), 1);
    assert_eq!(server.hits("/apibay/q.php?q=night%20of%20the%20living%20dead&"), 1);
    assert_eq!(server.hits("/knaben/"), 2);
    assert_eq!(
        outcomes(&repeated),
        [
            ("knaben".into(), SourceOutcome::Http { status: 404 }),
            ("apibay".into(), SourceOutcome::Cached { results: 4 })
        ]
    );
}

fn named_torrent(name: &str) -> Vec<u8> {
    let info =
        format!("d6:lengthi1048576e4:name{}:{name}12:piece lengthi262144e6:pieces80:{}e", name.len(), "z".repeat(80));
    format!("d4:info{info}e").into_bytes()
}

#[tokio::test]
async fn a_disabled_source_is_neither_searched_nor_nameable() {
    let server = Server::start(vec![("/apibay/", vec![ok(fixture("apibay/q.php-ubuntu.json"))])]).await;
    let config =
        SearchConfig { disabled: vec!["knaben".into(), "nyaa".into(), "ubuntu".into()], ..server.config(&["apibay"]) };
    let search = Search::new(&config, ResultCache::new()).unwrap();

    let named = search.search(&query("ubuntu", &["apibay", "knaben"])).await.unwrap_err();
    let unknown = Search::new(&SearchConfig { disabled: vec!["1337x".into()], ..config.clone() }, ResultCache::new())
        .err()
        .unwrap();

    let names: Vec<String> = search.sources().into_iter().map(|s| s.name).collect();
    assert_eq!(names, ["archive.org", "apibay"]);
    assert_eq!((named.code, named.message.as_str()), (ErrorCode::Usage, "source \"knaben\" is disabled"));
    assert_eq!(server.hits("/apibay/"), 0);
    assert_eq!(unknown.message, "sources.disabled lists an unknown source \"1337x\"");
}

#[tokio::test]
async fn a_torrent_fetch_failure_never_quotes_the_link() {
    let torrent = named_torrent("big-buck-bunny.mp4");
    let server = Server::start(vec![
        ("/dl/ok", vec![ok(torrent.clone())]),
        ("/dl/huge", vec![Reply { content_length: false, ..ok(vec![b'd'; 17 << 20]) }]),
    ])
    .await;
    let search = Search::new(&SearchConfig::default(), ResultCache::new()).unwrap();
    let link = |path: &str| format!("{}{path}?jackett_apikey=k3y", server.base);

    let fetched = search.fetch_torrent(&link("/dl/ok")).await.unwrap();
    let missing = search.fetch_torrent(&link("/dl/gone")).await.unwrap_err();
    let huge = search.fetch_torrent(&link("/dl/huge")).await.unwrap_err();
    let refused = search.fetch_torrent("http://127.0.0.1:9/dl?apikey=k3y").await.unwrap_err();

    assert_eq!(fetched, Fetched::Torrent(torrent));
    assert_eq!(
        (missing.code, missing.message.as_str()),
        (ErrorCode::FetchFailed, "could not fetch the .torrent file: HTTP 404")
    );
    assert_eq!(huge.message, "could not fetch the .torrent file: larger than 16 MiB");
    assert!(refused.message.starts_with("could not fetch the .torrent file: "), "{}", refused.message);
    for error in [&missing, &huge, &refused] {
        assert!(!serde_json::to_string(error).unwrap().contains("k3y"), "{error:?}");
    }
}

#[tokio::test]
async fn a_public_link_cannot_name_this_machine_and_an_indexers_link_can() {
    let torrent = named_torrent("big-buck-bunny.mp4");
    let server = Server::start(vec![("/dl/ok", vec![ok(torrent.clone())])]).await;
    let search = Search::new(&SearchConfig::default(), ResultCache::new()).unwrap();
    let port = server.base.rsplit(':').next().unwrap();

    for host in ["127.0.0.1", "127.1", "0.0.0.0", "[::1]", "[::ffff:127.0.0.1]", "localhost"] {
        let link = format!("http://{host}:{port}/dl/ok?apikey=k3y");
        let refused = search.fetch_public_torrent(&link).await.unwrap_err();
        assert_eq!(refused.code, ErrorCode::FetchFailed, "{host}: {refused:?}");
        assert!(refused.message.contains("on the public internet"), "{host}: {refused:?}");
        assert!(!serde_json::to_string(&refused).unwrap().contains("k3y"), "{refused:?}");
    }
    assert_eq!(server.hits("/dl/ok"), 0);

    let link = format!("{}/dl/ok?apikey=k3y", server.base);
    assert_eq!(search.fetch_torrent(&link).await.unwrap(), Fetched::Torrent(torrent));
}

#[tokio::test]
async fn a_torrent_link_that_redirects_to_a_magnet_link_fetches_that_link() {
    let magnet = "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&dn=Big%20Buck%20Bunny";
    let torrent = named_torrent("big-buck-bunny.mp4");
    let server = Server::start(vec![
        ("/dl/magnet", vec![redirect(301, magnet)]),
        ("/dl/moved", vec![redirect(302, "/dl/again?apikey=k3y")]),
        ("/dl/again", vec![redirect(307, "/dl/magnet?apikey=k3y")]),
        ("/dl/file", vec![redirect(303, "/dl/ok")]),
        ("/dl/ok", vec![ok(torrent.clone())]),
        ("/dl/text", vec![ok(format!("{magnet}\n").into_bytes())]),
        ("/dl/loop", vec![redirect(302, "/dl/loop")]),
        ("/dl/nowhere", vec![status(301)]),
        ("/dl/ftp", vec![redirect(302, "ftp://files.example/a.torrent")]),
    ])
    .await;
    let search = Search::new(&SearchConfig::default(), ResultCache::new()).unwrap();
    let link = |path: &str| format!("{}{path}?apikey=k3y", server.base);
    let fetch = async |path: &str| search.fetch_torrent(&link(path)).await.map_err(|e| e.message);

    assert_eq!(fetch("/dl/magnet").await, Ok(Fetched::Magnet(magnet.into())));
    assert_eq!(fetch("/dl/moved").await, Ok(Fetched::Magnet(magnet.into())), "a chain of redirects");
    assert_eq!(fetch("/dl/file").await, Ok(Fetched::Torrent(torrent)), "a redirect to the file itself");
    assert_eq!(fetch("/dl/text").await, Ok(Fetched::Magnet(magnet.into())), "a magnet link as the answer");
    assert_eq!(fetch("/dl/loop").await, Err("could not fetch the .torrent file: HTTP 302".into()));
    assert_eq!(server.hits("/dl/loop"), 11, "the first request and 10 redirects");
    assert_eq!(fetch("/dl/nowhere").await, Err("could not fetch the .torrent file: HTTP 301".into()));
    assert_eq!(fetch("/dl/ftp").await, Err("could not fetch the .torrent file: HTTP 302".into()));
}

#[tokio::test]
async fn restored_results_resolve_without_replacing_fresh_links() {
    let server = Server::start(vec![("/torznab/api", vec![ok(fixture("torznab/jackett-ubuntu.xml"))])]).await;
    let config = SearchConfig {
        torznab: vec![TorznabConfig {
            name: "jackett".into(),
            url: format!("{}/torznab/api", server.base),
            api_key: Some("k3y".into()),
            privacy: Privacy::Unknown,
        }],
        ..SearchConfig::default()
    };
    let cache = ResultCache::new();
    let search = Search::new(&config, cache.clone()).unwrap();
    let result = search.search(&query("ubuntu", &["jackett"])).await.unwrap();
    let locator = result.releases.iter().find(|r| r.id.to_ref().starts_with('u')).unwrap().clone();
    let older = torrential_core::Release {
        id: torrential_core::ReleaseId::Torrent("9b521219bc48550140a666f74a29048ed78e933b".parse().unwrap()),
        name: "archlinux-2026.10.01-x86_64.iso".into(),
        ..locator.clone()
    };

    cache.restore(vec![(locator.clone(), None), (older, None)]);

    let private = cache.find(&locator.id.to_ref().parse().unwrap());
    assert_eq!(
        private[0].torrent_url.as_deref(),
        Some("http://127.0.0.1:9117/dl/privatehd/?jackett_apikey=k3y&path=def&file=ubuntu")
    );
    let restored: Vec<String> = cache.find(&"9b5212".parse().unwrap()).into_iter().map(|r| r.name).collect();
    assert_eq!(restored, ["archlinux-2026.10.01-x86_64.iso"]);
}

#[tokio::test]
async fn a_private_link_is_saved_without_its_key_and_takes_the_current_one_back() {
    let server = Server::start(vec![("/torznab/api", vec![ok(fixture("torznab/jackett-ubuntu.xml"))])]).await;
    let config = |key: Option<&str>| SearchConfig {
        torznab: vec![TorznabConfig {
            name: "jackett".into(),
            url: format!("{}/torznab/api", server.base),
            api_key: key.map(String::from),
            privacy: Privacy::Unknown,
        }],
        ..SearchConfig::default()
    };
    let cache = ResultCache::new();
    let search = Search::new(&config(Some("k3y")), cache.clone()).unwrap();
    let result = search.search(&query("ubuntu", &["jackett"])).await.unwrap();
    let locator = result.releases.iter().find(|r| r.id.to_ref().starts_with('u')).unwrap().clone();
    let saved = cache.saved_link(&locator.id);

    let next_engine = |config: SearchConfig| {
        let cache = ResultCache::new();
        cache.restore(vec![(locator.clone(), saved.clone())]);
        let found = cache.find(&locator.id.to_ref().parse().unwrap()).remove(0);
        Search::new(&config, cache).unwrap().torrent_url(&found)
    };
    let rotated = next_engine(config(Some("n3w")));
    let keyless = next_engine(config(None)).unwrap_err();
    let gone = next_engine(SearchConfig::default()).unwrap_err();

    assert_eq!(
        saved,
        Some(SavedLink {
            source: "jackett".into(),
            url: "http://127.0.0.1:9117/dl/privatehd/?path=def&file=ubuntu".into(),
            key_params: vec!["jackett_apikey".into()],
        })
    );
    assert_eq!(
        rotated.unwrap().as_deref(),
        Some("http://127.0.0.1:9117/dl/privatehd/?path=def&file=ubuntu&jackett_apikey=n3w")
    );
    assert_eq!(
        [keyless.message, gone.message],
        [
            "this result's .torrent link needs an API key for the jackett indexer, which has none",
            "this result's .torrent link needs an API key for the jackett indexer, which is not configured",
        ]
    );
}

#[tokio::test]
async fn rejects_unknown_sources_and_queries_without_words() {
    let search = Search::new(&SearchConfig::default(), ResultCache::new()).unwrap();

    let unknown = search.search(&query("ubuntu", &["1337x"])).await.unwrap_err();
    let empty = search.search(&SearchQuery::new(" -- ")).await.unwrap_err();

    assert_eq!((unknown.code, unknown.message.as_str()), (ErrorCode::Usage, "unknown source \"1337x\""));
    assert_eq!(unknown.hint.as_deref(), Some("available sources: archive.org, knaben, apibay, nyaa"));
    assert_eq!((empty.code, empty.message.as_str()), (ErrorCode::Usage, "a search needs at least one word"));
}
