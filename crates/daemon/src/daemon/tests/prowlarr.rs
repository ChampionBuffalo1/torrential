//! Prowlarr's sync, replayed from what Prowlarr sent a real Radarr and Sonarr and what each
//! answered (tests/fixtures/prowlarr): torrential answers each call as the app
//! did, keeps each tracker once for both apps, and searches it at Prowlarr's Torznab URL.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use torrential_search::{Privacy, SearchConfig, TorznabConfig};

use super::super::fake;
use super::{Harness, Outside};

/// What the engine answered a call: its status, its headers by lowercased name, and its JSON body.
#[derive(Debug)]
struct Answer {
    status: u16,
    headers: BTreeMap<String, String>,
    body: Value,
}

/// A call to the engine as Prowlarr makes one, on a connection of its own, with `key`, if any, in
/// `X-Api-Key` and any `extra` header lines. An `extra` User-Agent stands in for Prowlarr's.
async fn call(h: &Harness, key: &str, extra: &str, method: &str, path: &str, body: &Value) -> Answer {
    let port = h.running.ctx.http_port;
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let body = if body.is_null() { String::new() } else { body.to_string() };
    let key = if key.is_empty() { String::new() } else { format!("X-Api-Key: {key}\r\n") };
    let agent = if extra.contains("User-Agent:") { "" } else { "User-Agent: Prowlarr/3.1.0.5799 (alpine 3.24.4)\r\n" };
    let mut head = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{agent}Accept: application/json\r\n{key}{extra}\
         Connection: close\r\n"
    );
    if !body.is_empty() {
        head.push_str(&format!("Content-Type: application/json\r\nContent-Length: {}\r\n", body.len()));
    }
    stream.write_all(format!("{head}\r\n{body}").as_bytes()).await.unwrap();
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.unwrap();
    let raw = String::from_utf8(raw).unwrap();
    let (head, body) = raw.split_once("\r\n\r\n").unwrap_or((&raw, ""));
    let mut lines = head.lines();
    let status = lines.next().and_then(|line| line.split(' ').nth(1)).and_then(|s| s.parse().ok()).unwrap();
    let headers = lines
        .filter_map(|line| line.split_once(": "))
        .map(|(name, value)| (name.to_ascii_lowercase(), value.to_string()))
        .collect();
    let body = if body.is_empty() { Value::Null } else { serde_json::from_str(body).unwrap() };
    Answer { status, headers, body }
}

/// The calls Prowlarr made to `app` at `stage`, with what the app answered.
fn recorded(app: &str, stage: &str) -> Vec<Value> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/fixtures/prowlarr/{app}/{stage}.json"));
    let fixture: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    fixture["exchanges"].as_array().unwrap().clone()
}

/// The schema the app answered in `minimal-schema.json`: the smallest one Prowlarr took.
fn smallest_schema(app: &str) -> Value {
    recorded(app, "minimal-schema").into_iter().find(|e| e["path"] == "/api/v3/indexer/schema").unwrap()["response_body"]
        .clone()
}

/// Every key and field value of `ours` that Prowlarr compares is the app's.
fn same_entry(ours: &Value, theirs: &Value, what: &str) {
    let keys = ["name", "implementation", "configContract", "enableRss", "enableAutomaticSearch", "priority", "tags"];
    for key in keys {
        assert_eq!(ours[key], theirs[key], "{what}: {key}");
    }
    let fields = ours["fields"].as_array().unwrap_or_else(|| panic!("{what}: no fields in {ours}"));
    for field in fields {
        let theirs = theirs["fields"].as_array().unwrap().iter().find(|f| f["name"] == field["name"]);
        assert_eq!(field.get("value"), theirs.and_then(|f| f.get("value")), "{what}: field {}", field["name"]);
    }
}

/// Replays the calls Prowlarr made to `app` at `stage` with `key`, and checks that each answer is
/// the app's: its status, the version header Prowlarr reads, and the entries Prowlarr compares.
/// `ids` turns the ids the app gave entries into the engine's.
async fn replay(h: &Harness, key: &str, app: &str, stage: &str, ids: &mut HashMap<i64, i64>) {
    for exchange in recorded(app, stage) {
        let method = exchange["method"].as_str().unwrap();
        let recorded_path = exchange["path"].as_str().unwrap();
        let ours = |id: i64| ids.get(&id).copied().unwrap_or(id);
        let path = match recorded_path.strip_prefix("/api/v3/indexer/").and_then(|id| id.parse().ok()) {
            Some(id) => format!("/api/v3/indexer/{}", ours(id)),
            None => recorded_path.to_string(),
        };
        let query = exchange["query"].as_str().unwrap_or_default();
        let target =
            if query.is_empty() { format!("/prowlarr/{app}{path}") } else { format!("/prowlarr/{app}{path}?{query}") };
        let mut body = exchange["request_body"].clone();
        if let Some(id) = body["id"].as_i64().filter(|id| *id != 0) {
            body["id"] = ours(id).into();
        }
        let what = format!("{app} {stage}: {method} {recorded_path}");

        let answer = call(h, key, "", method, &target, &body).await;

        assert_eq!(u64::from(answer.status), exchange["status"].as_u64().unwrap(), "{what}: {answer:?}");
        if exchange["response_headers"]["x-application-version"].is_string() {
            assert!(answer.headers.contains_key("x-application-version"), "{what}: {answer:?}");
        }
        let theirs = &exchange["response_body"];
        match (method, recorded_path) {
            ("GET", "/api/v3/indexer/schema") => assert_eq!(answer.body, smallest_schema(app), "{what}"),
            ("GET", "/api/v3/indexer") => {
                let (ours, theirs) = (answer.body.as_array().unwrap(), theirs.as_array().unwrap());
                assert_eq!(ours.len(), theirs.len(), "{what}: {ours:?}");
                ours.iter().zip(theirs).for_each(|(ours, theirs)| same_entry(ours, theirs, &what));
            }
            ("GET" | "POST" | "PUT", path) if path.starts_with("/api/v3/indexer") && theirs["fields"].is_array() => {
                same_entry(&answer.body, theirs, &what);
            }
            _ => {}
        }
        if let (Some(theirs), Some(ours)) = (theirs["id"].as_i64(), answer.body["id"].as_i64()) {
            ids.insert(theirs, ours);
        }
    }
}

/// Prowlarr's key in `keyed`.
const KEY: &str = "0123456789abcdef0123456789abcdef";

/// An engine with a key for Prowlarr, and the key.
fn keyed() -> (Harness, String) {
    let outside = Outside { prowlarr_key: Some(KEY.into()), ..Outside::default() };
    (Harness::with_outside(fake::Search::new(fake::isos()), outside), KEY.to_string())
}

/// The entry Prowlarr sent `app` when the tracker was added, which `sync.json` holds.
fn added(app: &str) -> Value {
    recorded(app, "sync")[0]["request_body"].clone()
}

/// The fake tracker as search uses it, after `feeds`.
fn with_tracker(name: &str, feeds: Vec<TorznabConfig>, disabled: &[&str]) -> SearchConfig {
    let tracker = TorznabConfig {
        name: name.into(),
        url: "http://prowlarr:9696/1/api".into(),
        api_key: Some("PROWLARR_KEY".into()),
        privacy: Privacy::Unknown,
    };
    SearchConfig {
        torznab: feeds.into_iter().chain([tracker]).collect(),
        disabled: disabled.iter().map(|name| name.to_string()).collect(),
        ..SearchConfig::default()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn each_app_answers_every_call_prowlarr_made_as_the_real_app_did() {
    for app in ["radarr", "sonarr"] {
        let (h, key) = keyed();
        let mut ids = HashMap::new();
        for stage in
            ["test", "save", "sync", "edit-app-full-sync", "full-sync", "sync-command", "delete", "delete-add-only"]
        {
            replay(&h, &key, app, stage, &mut ids).await;
        }
        assert!(recorded(app, "edit-tracker-add-only").is_empty(), "an edit on AddOnly calls nothing");
        replay(&h, "APP_KEY", app, "test-bad-key", &mut ids).await;
        // One engine at a time: two starting together in one test can find their databases busy.
        drop(h);

        for stage in ["minimal-schema", "gone-in-app"] {
            let (h, key) = keyed();
            replay(&h, &key, app, stage, &mut HashMap::new()).await;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tracker_both_apps_hold_is_one_source_searched_at_prowlarrs_url_until_both_drop_it() {
    let (h, key) = keyed();

    let films = call(&h, &key, "", "POST", "/prowlarr/radarr/api/v3/indexer", &added("radarr")).await;
    let shows = call(&h, &key, "", "POST", "/prowlarr/sonarr/api/v3/indexer", &added("sonarr")).await;

    assert_eq!((films.status, shows.status), (201, 201));
    assert_eq!(h.search.reconfigured(), Some(with_tracker("fake-tracker", vec![], &[])));

    let mut renamed = recorded("radarr", "full-sync")[2]["request_body"].clone();
    renamed["id"] = films.body["id"].clone();
    let path = format!("/prowlarr/radarr/api/v3/indexer/{}", films.body["id"]);
    assert_eq!(call(&h, &key, "", "PUT", &path, &renamed).await.status, 202);
    assert_eq!(h.search.reconfigured(), Some(with_tracker("fake-tracker", vec![], &[])), "a rename keeps its source");

    assert_eq!(call(&h, &key, "", "DELETE", &path, &Value::Null).await.status, 200);
    assert_eq!(h.search.reconfigured(), Some(with_tracker("fake-tracker", vec![], &[])), "Sonarr still holds it");

    let path = format!("/prowlarr/sonarr/api/v3/indexer/{}", shows.body["id"]);
    assert_eq!(call(&h, &key, "", "DELETE", &path, &Value::Null).await.status, 200);
    assert_eq!(h.search.reconfigured(), Some(SearchConfig::default()), "it leaves search");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tracker_takes_a_free_name_beside_a_feed_and_config_yaml_turns_it_off_by_that_name() {
    let (h, key) = keyed();
    let config = Harness::paths(&h.dir).config;
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(
        config.join("config.yaml"),
        "sources:\n  disabled: [fake-tracker-2]\n  torznab:\n    - name: fake-tracker\n      url: http://jackett/api\n",
    )
    .unwrap();

    assert_eq!(call(&h, &key, "", "POST", "/prowlarr/radarr/api/v3/indexer", &added("radarr")).await.status, 201);

    let feed = TorznabConfig {
        name: "fake-tracker".into(),
        url: "http://jackett/api".into(),
        api_key: None,
        privacy: Privacy::Unknown,
    };
    assert_eq!(h.search.reconfigured(), Some(with_tracker("fake-tracker-2", vec![feed], &["fake-tracker-2"])));
}

#[tokio::test(flavor = "multi_thread")]
async fn synced_tracker_privacy_resolves_and_refreshes_search() {
    let (h, key) = keyed();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut head = Vec::new();
        let mut buf = [0u8; 1024];
        while !head.windows(4).any(|w| w == b"\r\n\r\n") {
            let n = socket.read(&mut buf).await.unwrap();
            if n == 0 {
                break;
            }
            head.extend_from_slice(&buf[..n]);
        }
        let body = r#"{"privacy":"public"}"#;
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        socket.write_all(response.as_bytes()).await.unwrap();
    });
    let mut entry = added("radarr");
    entry["fields"][0]["value"] = format!("http://{addr}/1/").into();

    assert_eq!(call(&h, &key, "", "POST", "/prowlarr/radarr/api/v3/indexer", &entry).await.status, 201);

    let expected = SearchConfig {
        torznab: vec![TorznabConfig {
            name: "fake-tracker".into(),
            url: format!("http://{addr}/1/api"),
            api_key: Some("PROWLARR_KEY".into()),
            privacy: Privacy::Public,
        }],
        ..SearchConfig::default()
    };
    let mut resolved = false;
    for _ in 0..100 {
        if h.search.reconfigured() == Some(expected.clone()) {
            resolved = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert!(resolved, "{:?}", h.search.reconfigured());
    server.await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tracker_named_like_a_built_in_source_takes_its_place() {
    let (h, key) = keyed();
    let mut knaben = added("radarr");
    knaben["name"] = "Knaben (Prowlarr)".into();

    assert_eq!(call(&h, &key, "", "POST", "/prowlarr/radarr/api/v3/indexer", &knaben).await.status, 201);

    assert_eq!(h.search.reconfigured(), Some(with_tracker("knaben", vec![], &[])));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tracker_the_real_sonarr_refused_is_kept_untested_and_usenet_is_kept_unsearched() {
    let (h, key) = keyed();
    let refused = recorded("sonarr", "sync-rejected");

    for exchange in &refused {
        let path =
            format!("/prowlarr/sonarr{}?{}", exchange["path"].as_str().unwrap(), exchange["query"].as_str().unwrap());
        assert_eq!(call(&h, &key, "", "POST", &path, &exchange["request_body"]).await.status, 201);
    }
    let mut usenet = added("radarr");
    usenet["implementation"] = "Newznab".into();
    usenet["name"] = "NZBgeek (Prowlarr)".into();
    usenet["fields"][0]["value"] = "http://prowlarr:9696/3/".into();
    assert_eq!(call(&h, &key, "", "POST", "/prowlarr/radarr/api/v3/indexer", &usenet).await.status, 201);

    let searched = h.search.reconfigured().unwrap();
    let names: Vec<&str> = searched.torznab.iter().map(|feed| feed.name.as_str()).collect();
    assert_eq!(names, ["fake-tracker"], "the retry with forceSave keeps the one entry");
    let listed = call(&h, &key, "", "GET", "/prowlarr/radarr/api/v3/indexer", &Value::Null).await;
    assert_eq!(listed.body[0]["name"], "NZBgeek (Prowlarr)", "Prowlarr finds the Usenet entry it sent");
}

#[tokio::test(flavor = "multi_thread")]
async fn prowlarrs_own_test_entry_is_never_kept() {
    let (h, key) = keyed();
    let test = recorded("radarr", "save")[0]["request_body"].clone();

    let tested = call(&h, &key, "", "POST", "/prowlarr/radarr/api/v3/indexer/test", &test).await;
    let saved = call(&h, &key, "", "POST", "/prowlarr/radarr/api/v3/indexer", &test).await;

    assert_eq!((tested.status, saved.status), (204, 400));
    assert_eq!(tested.headers.get("x-application-version").map(String::as_str), Some("7.0.3.10918"));
    let listed = call(&h, &key, "", "GET", "/prowlarr/radarr/api/v3/indexer", &Value::Null).await;
    assert_eq!(listed.body, json!([]));
    assert_eq!(h.search.reconfigured(), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_key_in_config_yaml_every_route_is_shut() {
    let h = Harness::new();
    for key in ["", KEY, "APP_KEY"] {
        let answer = call(&h, key, "", "GET", "/prowlarr/radarr/api/v3/indexer", &Value::Null).await;
        assert_eq!(answer.status, 401, "{key:?}");
    }
    let tested = call(&h, KEY, "", "POST", "/prowlarr/sonarr/api/v3/indexer/test", &json!({})).await;
    assert_eq!(tested.status, 401);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_key_and_a_session_each_open_only_their_own_routes() {
    let (h, key) = keyed();
    let list = "/prowlarr/radarr/api/v3/indexer";
    let cookie = format!("{}\r\n", super::cookie());

    let signed = call(&h, "", &cookie, "GET", list, &Value::Null).await;
    let keyed = call(&h, &key, "", "GET", "/api/me", &Value::Null).await;

    assert_eq!((signed.status, keyed.status), (401, 401));
    assert_eq!(keyed.body["error"]["code"], "not_signed_in");
    assert_eq!(call(&h, &key, "", "GET", list, &Value::Null).await.status, 200);
}

#[tokio::test(flavor = "multi_thread")]
async fn keys_that_open_nothing_are_counted_until_the_address_must_wait() {
    let (h, _) = keyed();
    let wrong = "0".repeat(64);
    let mut statuses = Vec::new();
    while statuses.last() != Some(&429) && statuses.len() < 70 {
        statuses.push(call(&h, &wrong, "", "GET", "/prowlarr/sonarr/api/v3/indexer", &Value::Null).await.status);
    }
    assert_eq!(statuses.last(), Some(&429), "{statuses:?}");
    assert!(statuses[..statuses.len() - 1].iter().all(|status| *status == 401), "{statuses:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn put_and_delete_reach_prowlarrs_routes_alone() {
    let h = Harness::new();
    let cookie = format!("{}\r\n", super::cookie());
    for (method, path) in [("DELETE", "/api/jobs"), ("PUT", "/api/me"), ("DELETE", "/")] {
        assert_eq!(call(&h, "", &cookie, method, path, &Value::Null).await.status, 405, "{method} {path}");
    }
}
