//! Signing in, and phones and TVs reaching the engine over the home network: this Mac's own
//! address on the network, so each request arrives from a network peer, as a phone's would.

use std::net::{IpAddr, Ipv4Addr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use torrential_core::ErrorCode;
use torrential_core::protocol::WIRE_VERSION;

use super::super::db;
use super::super::gate::Reach;
use super::super::http;
use super::super::names::Names;
use super::super::store::Store;
use super::{GIB, Harness, MIB, Outside, fake, torrent, written};
use crate::config::{Appearance, Branding, Exposure, Image, PublicAddress};
use crate::env::{Env, TURNSTILE_SECRET_KEY, TURNSTILE_SITE_KEY, hooks};

const PASSWORD: &str = "correct horse battery";
/// What every refused sign-in says.
const BAD_LOGIN: (u16, &str, &str) = (401, "bad_login", "Invalid username or password");
const NOT_SIGNED_IN: (u16, &str, &str) = (401, "not_signed_in", "this browser is not signed in to torrential");

/// The machine's address on the home network, which these tests reach the engine by.
pub(super) fn lan() -> Ipv4Addr {
    Names::read()
        .lan
        .first()
        .copied()
        .expect("these tests need an address on a home network, and this machine has none")
}

struct Answer {
    status: u16,
    headers: String,
    body: Vec<u8>,
}

impl Answer {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.lines().find_map(|line| line.strip_prefix(&format!("{name}: ")))
    }

    fn json(&self) -> Value {
        serde_json::from_slice(&self.body)
            .unwrap_or_else(|_| panic!("not JSON: {}", String::from_utf8_lossy(&self.body)))
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    fn error(&self) -> (u16, String, String) {
        let error = &self.json()["error"];
        (self.status, error["code"].as_str().unwrap().into(), error["message"].as_str().unwrap().into())
    }
}

fn is(error: (u16, &str, &str)) -> (u16, String, String) {
    (error.0, error.1.into(), error.2.into())
}

/// A browser: it reaches the engine by `ip`, names `host`, and keeps the session cookie the engine
/// gives it.
struct Browser {
    ip: IpAddr,
    port: u16,
    host: String,
    cookie: Option<String>,
}

impl Browser {
    fn on(ip: Ipv4Addr, h: &Harness) -> Self {
        let port = h.running.ctx.http_port;
        Self { ip: IpAddr::V4(ip), port, host: format!("{ip}:{port}"), cookie: None }
    }

    /// A browser at `ip` signed in to the harness's session.
    fn signed(ip: Ipv4Addr, h: &Harness) -> Self {
        Self { cookie: Some(super::cookie().trim_start_matches("Cookie: ").to_string()), ..Self::on(ip, h) }
    }

    async fn send(&self, method: &str, path: &str, headers: &[&str], body: &str) -> Answer {
        let mut stream = TcpStream::connect((self.ip, self.port)).await.unwrap();
        let mut request = format!("{method} {path} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n", self.host);
        for header in headers {
            request.push_str(&format!("{header}\r\n"));
        }
        if let Some(cookie) = &self.cookie {
            request.push_str(&format!("Cookie: theme=dark; {cookie}\r\n"));
        }
        if !body.is_empty() {
            request.push_str(&format!("Content-Type: application/json\r\nContent-Length: {}\r\n", body.len()));
        }
        request.push_str("\r\n");
        request.push_str(body);
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut answer = Vec::new();
        tokio::time::timeout(Duration::from_secs(10), stream.read_to_end(&mut answer)).await.unwrap().unwrap();
        let split = answer.windows(4).position(|w| w == b"\r\n\r\n").expect("a whole head");
        let head = String::from_utf8_lossy(&answer[..split]).into_owned();
        let mut lines = head.lines();
        let status = lines.next().unwrap().split(' ').nth(1).unwrap().parse().unwrap();
        let mut headers: Vec<String> = lines
            .map(|line| {
                let (k, v) = line.split_once(": ").unwrap();
                format!("{}: {v}\n", k.to_ascii_lowercase())
            })
            .collect();
        headers.sort();
        Answer { status, headers: headers.concat(), body: answer[split + 4..].to_vec() }
    }

    async fn get(&self, path: &str) -> Answer {
        self.send("GET", path, &[], "").await
    }

    /// Posts `body` to `route` and keeps the session cookie the answer sets, if any.
    async fn sign(&mut self, route: &str, headers: &[&str], body: Value) -> Answer {
        let answer = self.send("POST", route, headers, &body.to_string()).await;
        let cookies = answer.headers.lines().filter_map(|line| line.strip_prefix("set-cookie: "));
        if let Some(cookie) = cookies.into_iter().find(|cookie| cookie.contains("torrential_session=")) {
            self.cookie = Some(cookie.split(';').next().unwrap().to_string());
        }
        answer
    }

    async fn login(&mut self, password: &str, remember: bool) -> Answer {
        self.sign("/api/login", &[], json!({ "username": "Ada", "password": password, "remember": remember })).await
    }

    /// The events this browser follows, once their stream has started.
    async fn events(&self) -> TcpStream {
        let mut stream = TcpStream::connect((self.ip, self.port)).await.unwrap();
        let cookie = self.cookie.clone().unwrap();
        let request = format!("GET /api/events HTTP/1.1\r\nHost: {}\r\nCookie: {cookie}\r\n\r\n", self.host);
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut first = [0; 64];
        let read = stream.read(&mut first).await.unwrap();
        assert!(first[..read].starts_with(b"HTTP/1.1 200 OK"), "{}", String::from_utf8_lossy(&first[..read]));
        stream
    }
}

/// Waits until `stream` closes.
async fn ends(mut stream: TcpStream, what: &str) {
    let mut rest = Vec::new();
    tokio::time::timeout(Duration::from_secs(2), stream.read_to_end(&mut rest))
        .await
        .unwrap_or_else(|_| panic!("{what}"))
        .unwrap();
}

/// Takes out the account the harness signs its browsers in to, so a test starts before setup.
fn no_account(h: &Harness) {
    let conn = rusqlite::Connection::open(h.dir.path().join("state.db")).unwrap();
    conn.execute("DELETE FROM users", []).unwrap();
}

/// Sets torrential up from this Mac with the admin `ada`, signed in on the browser it answers.
async fn set_up(h: &Harness) -> Browser {
    no_account(h);
    let mut mac = mac_again(h.running.ctx.http_port);
    let made = mac.sign("/api/setup", &[], json!({ "username": "ada", "password": PASSWORD, "remember": true })).await;
    assert_eq!(made.status, 200, "{}", made.text());
    listening(h, lan(), true).await;
    mac
}

/// Waits until the engine listens on `ip`, or until it stops.
pub(super) async fn listening(h: &Harness, ip: Ipv4Addr, on: bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while TcpStream::connect((ip, h.running.ctx.http_port)).await.is_ok() != on {
        assert!(
            Instant::now() < deadline,
            "the engine never {} listening on {ip}",
            if on { "started" } else { "stopped" }
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn this_mac_makes_the_first_admin_once_and_is_signed_in_as_it() {
    let h = Harness::new();
    no_account(&h);
    let port = h.running.ctx.http_port;
    let mut mac = mac_again(port);
    assert_eq!(mac.get("/").await.header("location"), Some("/login"));
    let page = mac.get("/login").await;
    assert_eq!((page.status, page.header("cache-control")), (200, Some("no-store")));
    assert!(page.text().contains(r#"<body data-mode="setup">"#) && page.text().contains("<h1>Set up torrential</h1>"));
    assert_eq!(mac.get("/api/jobs").await.error(), is(NOT_SIGNED_IN));

    let setup = |password: &str| json!({ "username": "ada", "password": password, "remember": true });
    let short = mac.sign("/api/setup", &[], setup("horse")).await;
    assert_eq!(short.error(), is((400, "usage", "A password needs 8 to 256 characters, so choose another.")));
    let large = mac.send("POST", "/api/setup", &[], &setup(&"a".repeat(9000)).to_string()).await;
    assert_eq!(large.status, 413, "an auth body over 8 KiB");
    assert_eq!(*h.running.ctx.gate.reach().borrow(), Reach::Loopback, "on 127.0.0.1 until an account exists");

    let made = mac.sign("/api/setup", &[], setup(PASSWORD)).await;
    assert_eq!(made.status, 200, "{}", made.text());
    listening(&h, lan(), true).await;
    assert_eq!(made.header("cache-control"), Some("no-store"));
    let cookie = made.header("set-cookie").unwrap();
    assert!(cookie.starts_with("torrential_session=") && cookie.len() > 64, "{cookie}");
    assert!(cookie.ends_with("; Path=/; Max-Age=34560000; HttpOnly; SameSite=Strict"), "{cookie}");
    let user = made.json()["user"].clone();
    assert_eq!((&user["name"], &user["role"], &user["must_change"]), (&json!("ada"), &json!("admin"), &json!(false)));
    assert_eq!(
        mac.get("/api/me").await.json(),
        json!({ "user": user, "features": { "cast": true, "play_wait": 20.0, "freeze_wait": 60.0 } })
    );
    assert_eq!(mac.get("/login").await.header("location"), Some("/"));
    assert_eq!(mac.get("/api/jobs").await.status, 200);

    let again = mac_again(port).sign("/api/setup", &[], json!({ "username": "eve", "password": PASSWORD })).await;
    assert_eq!(again.error(), is((400, "usage", "torrential is set up already, so sign in")));
    assert!(mac_again(port).get("/login").await.text().contains(r#"<body data-mode="sign-in">"#));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_reaches_nothing_until_it_signs_in_and_nothing_once_it_signs_out() {
    let ip = lan();
    let h = Harness::new();
    let film = torrent(70, "film", &[("film.mp4", 2 * MIB)]);
    written(&h.downloads().join("film/film.mp4"), 2 * MIB);
    h.swarm.set_rate(100 * GIB);
    h.get(h.torrent_file(&film), &[]).await.unwrap();
    h.until("done", |jobs| jobs[0].status.name() == "done").await;
    let file = format!("/{}/0/film.mp4", film.info_hash.id().to_hex());
    listening(&h, ip, false).await;
    set_up(&h).await;
    listening(&h, ip, true).await;

    // A phone paired before accounts still holds its device cookie.
    let mut phone = Browser { cookie: Some(format!("torrential_device={}", "7a".repeat(32))), ..Browser::on(ip, &h) };
    for path in
        ["/api/jobs", "/api/home", "/api/me", "/api/search?q=sintel", "/api/stream/x/0/d-copy/play-0001/index.m3u8"]
    {
        assert_eq!(phone.get(path).await.error(), is(NOT_SIGNED_IN), "{path}");
    }
    let refused = phone.send("POST", "/api/remove", &[], r#"{"refs":["all"]}"#).await;
    assert_eq!(refused.error(), is(NOT_SIGNED_IN));
    for (path, next) in [
        ("/", "/login".to_string()),
        ("/pair", "/login".to_string()),
        ("/pair?code=1234", "/login".to_string()),
        ("/downloads", "/login?next=%2Fdownloads".to_string()),
        ("/title/tt0063350?season=2", "/login?next=%2Ftitle%2Ftt0063350%3Fseason%3D2".to_string()),
        (file.as_str(), format!("/login?next=%2F{}%2F0%2Ffilm.mp4", film.info_hash.id().to_hex())),
    ] {
        let page = phone.get(path).await;
        assert_eq!((page.status, page.header("location")), (303, Some(next.as_str())), "{path}");
    }
    let page = phone.get("/login").await;
    assert!(page.text().contains("Pairing is gone. Sign in with the username and password the admin gave you."));
    let setup = phone.sign("/api/setup", &[], json!({ "username": "eve", "password": PASSWORD })).await;
    assert_eq!(setup.error().1, "local_only");

    assert_eq!(phone.login("incorrect horse battery", false).await.error(), is(BAD_LOGIN));
    let signed = phone.login(PASSWORD, false).await;
    assert_eq!(signed.status, 200, "{}", signed.text());
    let cookies: Vec<&str> = signed.headers.lines().filter_map(|line| line.strip_prefix("set-cookie: ")).collect();
    assert_eq!(cookies.len(), 2, "{cookies:?}");
    assert!(cookies.contains(&"torrential_device=; Path=/; Max-Age=0"), "the device cookie goes: {cookies:?}");
    assert!(
        cookies
            .iter()
            .any(|c| c.starts_with("torrential_session=") && c.ends_with("; Path=/; HttpOnly; SameSite=Strict")),
        "without Keep me signed in, the cookie lasts until the browser closes: {cookies:?}"
    );
    assert_eq!(phone.get("/api/jobs").await.json()["jobs"][0]["name"], "film");
    assert_eq!(phone.get("/api/me").await.json()["user"]["name"], "ada", "a username matches without case");
    assert_eq!(phone.get("/pair").await.header("location"), Some("/"), "the old pairing page opens the app");
    assert_eq!(phone.get("/login").await.header("location"), Some("/"), "the sign-in page opens the app");
    let again = phone.login(PASSWORD, false).await;
    assert_eq!(again.status, 200, "a sign-in page left open still signs in: {}", again.text());
    let bytes = phone.send("GET", &file, &["Range: bytes=0-99"], "").await;
    assert_eq!((bytes.status, bytes.body.len()), (206, 100));

    let events = phone.events().await;
    let out = phone.send("POST", "/api/logout", &[], "{}").await;
    assert_eq!(out.header("set-cookie"), Some("torrential_session=; Path=/; Max-Age=0; HttpOnly; SameSite=Strict"));
    ends(events, "signing out ends the events the phone was receiving").await;
    assert_eq!(phone.get("/api/jobs").await.error(), is(NOT_SIGNED_IN), "the old cookie opens nothing");
    assert_eq!(phone.get(&file).await.status, 303);
}

#[tokio::test(flavor = "multi_thread")]
async fn changing_a_password_ends_the_persons_other_sessions() {
    let ip = lan();
    let h = Harness::new();
    let mut mac = set_up(&h).await;
    listening(&h, ip, true).await;
    let mut phone = Browser::on(ip, &h);
    assert_eq!(phone.login(PASSWORD, true).await.status, 200);
    let events = mac.events().await;

    let change = |current: &str| json!({ "current": current, "new": "battery staple horse" });
    let wrong = phone.sign("/api/password", &[], change("incorrect horse battery")).await;
    assert_eq!(wrong.error(), is((400, "usage", "That is not your current password, so try again.")));
    let common = phone.sign("/api/password", &[], json!({ "current": PASSWORD, "new": "password1" })).await;
    assert_eq!(common.error(), is((400, "usage", "That password is too common, so choose another.")));
    let changed = phone.sign("/api/password", &[], change(PASSWORD)).await;
    assert_eq!((changed.status, changed.json()), (200, json!({})), "{}", changed.text());
    ends(events, "the change ends the Mac's open requests").await;
    assert_eq!(mac.get("/api/jobs").await.error(), is(NOT_SIGNED_IN));
    assert_eq!(phone.get("/api/jobs").await.status, 200, "the phone that changed it stays signed in");
    assert_eq!(mac.login(PASSWORD, true).await.error(), is(BAD_LOGIN));
    assert_eq!(mac.login("battery staple horse", true).await.status, 200);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_temporary_password_opens_nothing_but_choosing_a_new_one() {
    let h = Harness::new();
    let mut mac = set_up(&h).await;
    let conn = rusqlite::Connection::open(h.dir.path().join("state.db")).unwrap();
    conn.execute("UPDATE users SET must_change = 1", []).unwrap();

    let first = (400, "usage", "choose your own password first");
    assert_eq!(mac.get("/api/jobs").await.error(), is(first));
    assert_eq!(mac.get("/api/me").await.json()["user"]["must_change"], json!(true));
    let changed = mac.sign("/api/password", &[], json!({ "current": PASSWORD, "new": "battery staple horse" })).await;
    assert_eq!(changed.status, 200, "{}", changed.text());
    assert_eq!(mac.get("/api/jobs").await.status, 200);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_temporary_password_can_be_kept() {
    let h = Harness::new();
    let mut mac = set_up(&h).await;
    let conn = rusqlite::Connection::open(h.dir.path().join("state.db")).unwrap();
    conn.execute("UPDATE users SET must_change = 1", []).unwrap();

    let kept = mac.sign("/api/password/keep", &[], json!({})).await;
    assert_eq!(kept.status, 200, "{}", kept.text());
    assert_eq!(mac.get("/api/jobs").await.status, 200);
    let again = mac_again(h.running.ctx.http_port).login(PASSWORD, false).await;
    assert_eq!(again.status, 200, "the password stays");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_tells_the_network_it_is_not_set_up_and_lets_its_phone_in_by_any_name() {
    let ip = lan();
    let h = Harness::with_outside(
        fake::Search::new(fake::isos()),
        Outside { exposure: Exposure { server: true, ..Exposure::default() }, ..Outside::default() },
    );
    no_account(&h);
    listening(&h, ip, true).await;
    let mut phone = Browser { host: "box.example.net:8080".into(), ..Browser::on(ip, &h) };
    assert_eq!(phone.get("/api/jobs").await.error(), is(NOT_SIGNED_IN));
    assert_eq!(phone.get("/").await.header("location"), Some("/login"));
    let page = phone.get("/login").await.text();
    assert!(page.contains(r#"<body data-mode="closed">"#), "{page}");
    assert!(page.contains(
        "This server is not set up yet. Make the admin account on it with \
         <code>torrential users add &lt;name&gt; --admin</code>."
    ));
    let setup = phone.sign("/api/setup", &[], json!({ "username": "eve", "password": PASSWORD })).await;
    assert_eq!(setup.error().1, "local_only");

    set_up(&h).await;
    assert_eq!(phone.login(PASSWORD, true).await.status, 200);
    assert_eq!(phone.get("/api/jobs").await.status, 200, "a name the server cannot know");
    let cross_site = phone.send("POST", "/api/pause", &["Sec-Fetch-Site: cross-site"], r#"{"refs":["x"]}"#).await;
    assert_eq!(cross_site.status, 403);
}

/// A container upgraded in place from the image before accounts: its engine runs with `--server`
/// on the old database.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_from_before_accounts_migrates_and_tells_the_network_how_to_set_it_up() {
    let dir = tempfile::tempdir().unwrap();
    let before = db::MIGRATIONS.iter().position(|m| m.contains("CREATE TABLE users")).unwrap();
    let old = db::connect_with(&dir.path().join("state.db"), &db::MIGRATIONS[..before]).unwrap();
    fake::fixture::seed(&mut Store::open(&old).unwrap(), &dir.path().join("downloads"), 0).unwrap();
    let paired =
        "INSERT INTO devices (id, token_hash, name, added_at, seen_at) VALUES ('tv', zeroblob(32), 'TV', 1, 1)";
    old.open().unwrap().execute(paired, []).unwrap();
    let jobs = |conn: &rusqlite::Connection| conn.query_row("SELECT count(*) FROM jobs", [], |r| r.get::<_, i64>(0));
    let seeded = jobs(&old.open().unwrap()).unwrap();
    drop(old);

    let ip = lan();
    let exposure = Exposure { server: true, ..Exposure::default() };
    let h = Harness::in_dir(dir, fake::Search::new(fake::isos()), Outside { exposure, ..Outside::default() });
    no_account(&h);

    let conn = rusqlite::Connection::open(h.dir.path().join("state.db")).unwrap();
    let mut tables =
        conn.prepare("SELECT name FROM sqlite_schema WHERE name IN ('users', 'sessions', 'devices')").unwrap();
    let mut tables: Vec<String> = tables.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
    tables.sort();
    assert_eq!(tables, ["sessions", "users"]);
    assert_eq!(jobs(&conn).unwrap(), seeded);
    assert!(h.dir.path().join(format!("state.v{before}.bak")).exists());
    listening(&h, ip, true).await;
    let page = Browser::on(ip, &h).get("/login").await.text();
    assert!(page.contains(r#"<body data-mode="closed">"#), "{page}");
    assert!(page.contains("torrential users add &lt;name&gt; --admin"), "{page}");
}

/// Posts `body` to `/api/admin/users/{route}` as this user's torrential.
async fn manage(h: &Harness, route: &str, body: Value) -> Answer {
    let token = format!("Authorization: Bearer {}", h.token());
    let path = format!("/api/admin/users/{route}");
    mac_again(h.running.ctx.http_port).send("POST", &path, &[&token], &body.to_string()).await
}

#[tokio::test(flavor = "multi_thread")]
async fn the_command_line_adds_resets_and_removes_accounts_and_keeps_an_admin() {
    let h = Harness::new();
    no_account(&h);
    let port = h.running.ctx.http_port;
    let person = |name: &str, password: &str, role: &str| json!({ "name": name, "password": password, "role": role });
    let names = |answer: &Answer| {
        let users = answer.json()["users"].as_array().unwrap().clone();
        users
            .iter()
            .map(|user| format!("{} {}", user["name"].as_str().unwrap(), user["role"].as_str().unwrap()))
            .collect::<Vec<_>>()
    };

    let viewer = manage(&h, "add", person("bo", PASSWORD, "viewer")).await;
    assert_eq!(viewer.error().1, "usage", "the first account is an admin's");
    let ada = manage(&h, "add", person("ada", PASSWORD, "admin")).await;
    assert_eq!(names(&ada), ["ada admin"]);
    assert_eq!(*h.running.ctx.gate.reach().borrow(), Reach::Network, "on the network once an account exists");
    let mut mac = mac_again(port);
    assert_eq!(mac.login(PASSWORD, true).await.json()["user"]["must_change"], json!(false), "the admin chose it");

    let bo = manage(&h, "add", person("bo", PASSWORD, "viewer")).await;
    assert_eq!(names(&bo), ["ada admin", "bo viewer"]);
    assert_eq!(manage(&h, "add", person("BO", PASSWORD, "viewer")).await.error().1, "usage");
    let mut phone = mac_again(port);
    let bo_signs_in = json!({ "username": "Bo", "password": PASSWORD, "remember": true });
    assert_eq!(phone.sign("/api/login", &[], bo_signs_in).await.json()["user"]["must_change"], json!(true));
    let listed = mac.get("/api/admin/users").await.json();
    assert_eq!(listed["users"][1]["sessions"], json!(1));

    let reset = manage(&h, "password", json!({ "name": "BO", "password": "battery staple horse" })).await;
    assert_eq!(reset.status, 200, "{}", reset.text());
    assert_eq!(phone.get("/api/me").await.error(), is(NOT_SIGNED_IN), "a reset ends their sessions");
    let bo_again = json!({ "username": "bo", "password": "battery staple horse", "remember": true });
    assert_eq!(phone.sign("/api/login", &[], bo_again).await.json()["user"]["must_change"], json!(true));

    let last = manage(&h, "remove", json!({ "name": "ADA" })).await;
    assert_eq!(last.error(), is((400, "usage", "this is the only admin, so make another person an admin first")));
    assert_eq!(names(&manage(&h, "remove", json!({ "name": "Bo" })).await), ["ada admin"]);
    assert_eq!(phone.get("/api/me").await.error(), is(NOT_SIGNED_IN));
    assert_eq!(manage(&h, "remove", json!({ "name": "bo" })).await.error().1, "not_found");
    assert_eq!(Browser::on(Ipv4Addr::LOCALHOST, &h).get("/api/admin/users").await.error(), is(NOT_SIGNED_IN));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_role_change_ends_the_persons_sessions_and_never_leaves_no_admin() {
    let h = Harness::new();
    no_account(&h);
    let person = |name: &str, role: &str| json!({ "name": name, "password": PASSWORD, "role": role });
    manage(&h, "add", person("ada", "admin")).await;
    manage(&h, "add", person("bo", "viewer")).await;
    let last = manage(&h, "role", json!({ "name": "ada", "role": "viewer" })).await;
    assert_eq!(last.error(), is((400, "usage", "this is the only admin, so make another person an admin first")));
    let mut phone = mac_again(h.running.ctx.http_port);
    phone.sign("/api/login", &[], json!({ "username": "bo", "password": PASSWORD, "remember": true })).await;
    assert_eq!(phone.get("/api/me").await.json()["user"]["role"], json!("viewer"));

    let made = manage(&h, "role", json!({ "name": "Bo", "role": "admin" })).await;
    assert_eq!(made.json()["users"][1]["role"], json!("admin"));
    assert_eq!(phone.get("/api/me").await.error(), is(NOT_SIGNED_IN), "a role change ends their sessions");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_from_the_network_must_name_this_mac_and_come_from_its_own_page() {
    let ip = lan();
    let h = Harness::new();
    h.running.ctx.gate.set_up();
    listening(&h, ip, true).await;
    let port = h.running.ctx.http_port;
    let phone = Browser::signed(ip, &h);
    assert_eq!(phone.get("/api/jobs").await.status, 200);

    let name = h.running.ctx.gate.local_name().unwrap();
    let by_name = Browser { host: format!("{name}:{port}"), ..Browser::on(ip, &h) };
    assert_eq!(by_name.get("/login").await.status, 200, "the .local name");
    let elsewhere =
        format!("torrential answers only at its own address, so open http://{name}:{port} on this device instead.\n");
    for host in
        [format!("rebound.example:{port}"), format!("{ip}:{}", port + 1), ip.to_string(), format!("127.0.0.1:{port}")]
    {
        let page =
            Browser { host: host.clone(), cookie: phone.cookie.clone(), ..Browser::on(ip, &h) }.get("/api/jobs").await;
        assert_eq!((page.status, page.text()), (403, elsewhere.clone()), "{host}");
    }
    let own_origin = format!("Origin: http://{ip}:{port}");
    assert_eq!(phone.send("POST", "/api/pause", &[&own_origin], r#"{"refs":["x"]}"#).await.status, 404);
    for headers in [
        vec!["Sec-Fetch-Site: cross-site".to_string()],
        vec!["Sec-Fetch-Site: same-site".to_string()],
        vec!["Origin: https://example.org".to_string()],
        vec![format!("Origin: http://{ip}:3000")],
        vec!["Origin: null".to_string()],
    ] {
        let headers: Vec<&str> = headers.iter().map(String::as_str).collect();
        let answer = phone.send("POST", "/api/pause", &headers, r#"{"refs":["x"]}"#).await;
        assert_eq!(answer.status, 403, "{headers:?}");
        let login = Browser::on(ip, &h).send("POST", "/api/login", &headers, r#"{"username":"ada"}"#).await;
        assert_eq!(login.status, 403, "signing in from another website: {headers:?}");
    }
    let form = phone.send("POST", "/api/login", &["Content-Type: text/plain"], "").await;
    assert_eq!(form.status, 415, "a cross-site form cannot send JSON");
}

/// Caddy in front of the engine on the same machine, at the public address.
#[tokio::test(flavor = "multi_thread")]
async fn a_phone_signs_in_through_a_proxy_at_the_public_address_with_a_host_only_secure_cookie() {
    let public_addresses = PublicAddress::parse("https://tv.example.com").into_iter().collect();
    let exposure = Exposure { server: false, public_addresses, ..Exposure::default() };
    let h = Harness::with_outside(fake::Search::new(fake::isos()), Outside { exposure, ..Outside::default() });
    let port = h.running.ctx.http_port;
    set_up(&h).await;
    let mut phone = Browser { ip: IpAddr::V4(Ipv4Addr::LOCALHOST), port, host: "tv.example.com".into(), cookie: None };
    let forwarded = "X-Forwarded-For: 198.51.100.4";
    assert_eq!(phone.send("GET", "/api/jobs", &[forwarded], "").await.error(), is(NOT_SIGNED_IN));
    let setup = json!({ "username": "eve", "password": PASSWORD });
    assert_eq!(phone.sign("/api/setup", &[forwarded], setup).await.error().1, "local_only", "never this Mac");

    let origin = "Origin: https://tv.example.com";
    let body = json!({ "username": "ada", "password": PASSWORD, "remember": true });
    let signed = phone.sign("/api/login", &[forwarded, origin], body).await;
    assert_eq!(signed.status, 200, "{}", signed.text());
    let cookie = signed.header("set-cookie").unwrap();
    assert!(cookie.starts_with("__Host-torrential_session="), "{cookie}");
    assert!(cookie.ends_with("; Path=/; Max-Age=34560000; HttpOnly; SameSite=Strict; Secure"), "{cookie}");
    assert!(!cookie.to_ascii_lowercase().contains("domain"), "{cookie}");
    assert_eq!(phone.send("GET", "/api/jobs", &[forwarded], "").await.status, 200);
    let plain = phone.cookie.clone().unwrap().replace("__Host-", "");
    let planted = Browser { cookie: Some(plain), ..Browser::on(Ipv4Addr::LOCALHOST, &h) };
    let planted = Browser { host: "tv.example.com".into(), ..planted };
    assert_eq!(planted.send("GET", "/api/jobs", &[forwarded], "").await.status, 401, "over HTTPS only __Host- counts");
    let other_site =
        phone.send("POST", "/api/pause", &[forwarded, "Origin: https://example.org"], r#"{"refs":["x"]}"#).await;
    assert_eq!(other_site.status, 403);
    let path = format!("{}?version=0.1.0&wire={WIRE_VERSION}", crate::wire::PATH);
    let token = format!("Authorization: Bearer {}", h.token());
    let through = phone.send("POST", &path, &[forwarded, &token], r#"{"op":"hello"}"#).await;
    assert_eq!(through.status, 401, "this user's token counts only from this Mac");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_link_tapped_in_another_app_opens_the_sign_in_page_at_the_public_address() {
    let public_addresses = PublicAddress::parse("https://tv.example.com").into_iter().collect();
    let exposure = Exposure { server: true, public_addresses, ..Exposure::default() };
    let h = Harness::with_outside(fake::Search::new(fake::isos()), Outside { exposure, ..Outside::default() });
    let port = h.running.ctx.http_port;
    listening(&h, lan(), true).await;
    let phone = Browser { ip: IpAddr::V4(Ipv4Addr::LOCALHOST), port, host: "tv.example.com".into(), cookie: None };
    let forwarded = "X-Forwarded-For: 198.51.100.4";
    let tapped = [forwarded, "Sec-Fetch-Site: cross-site", "Sec-Fetch-Mode: navigate", "Sec-Fetch-Dest: document"];
    let opened = phone.send("GET", "/", &tapped, "").await;
    assert_eq!((opened.status, opened.header("location")), (303, Some("/login")));
    assert_eq!(phone.send("GET", "/login", &tapped, "").await.status, 200);
    assert_eq!(phone.send("HEAD", "/login", &tapped, "").await.status, 200);

    for headers in [
        vec![forwarded, "Sec-Fetch-Site: cross-site", "Sec-Fetch-Mode: cors", "Sec-Fetch-Dest: empty"],
        vec![forwarded, "Sec-Fetch-Site: cross-site", "Sec-Fetch-Mode: no-cors", "Sec-Fetch-Dest: document"],
        vec![forwarded, "Sec-Fetch-Site: cross-site", "Sec-Fetch-Mode: navigate", "Sec-Fetch-Dest: iframe"],
    ] {
        let answer = phone.send("GET", "/", &headers, "").await;
        assert_eq!(
            (answer.status, answer.body.len()),
            (403, 0),
            "the right address says nothing of another: {headers:?}"
        );
    }
    let api = phone.send("GET", "/api/jobs", &tapped, "").await;
    assert_eq!(api.status, 403, "only pages open from another website");
    let post = phone
        .send("POST", "/api/login", &[tapped[1], tapped[2], tapped[3], forwarded, "Origin: https://example.org"], "{}")
        .await;
    assert_eq!(post.status, 403);
}

/// Waits out the last seconds of a minute, so tries counted by the minute all fall in one.
async fn early_in_a_minute() {
    let second = torrential_core::time::now().rem_euclid(60);
    if second > 50 {
        tokio::time::sleep(Duration::from_secs((61 - second) as u64)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_address_that_offers_tokens_that_open_nothing_gets_no_more_checked_this_minute() {
    let ip = lan();
    let h = Harness::new();
    let port = h.running.ctx.http_port;
    h.running.ctx.gate.set_up();
    listening(&h, ip, true).await;
    let phone = Browser::signed(ip, &h);
    assert_eq!(phone.get("/api/jobs").await.status, 200);
    early_in_a_minute().await;

    for n in 0..31 {
        let guess = Browser { cookie: Some(format!("torrential_session={:064x}", n + 1)), ..Browser::on(ip, &h) };
        assert_eq!(guess.get("/api/jobs").await.error(), is(NOT_SIGNED_IN), "guess {n}");
    }
    let refused = Browser { cookie: Some(format!("torrential_session={:064x}", 99)), ..Browser::on(ip, &h) };
    let refused = refused.get("/api/jobs").await;
    assert_eq!((refused.status, refused.header("retry-after")), (429, Some("60")));
    assert_eq!(phone.get("/api/jobs").await.status, 429, "a browser at that address waits the minute out too");
    assert_eq!(Browser::on(ip, &h).get("/login").await.status, 200, "the sign-in page needs no token");
    let elsewhere = Browser { ip: IpAddr::V4(Ipv4Addr::LOCALHOST), host: format!("127.0.0.1:{port}"), ..phone };
    let forwarded = elsewhere.send("GET", "/api/jobs", &["X-Forwarded-For: 198.51.100.9"], "").await;
    assert_eq!(forwarded.status, 200, "the same browser from another address");

    let path = format!("{}?version=0.1.0&wire={WIRE_VERSION}", crate::wire::PATH);
    let hello = r#"{"op":"hello"}"#;
    for n in 0..31 {
        let wrong = format!("Authorization: Bearer {:064x}", n + 1);
        assert_eq!(mac_again(port).send("POST", &path, &[&wrong], hello).await.status, 401, "guess {n}");
    }
    let token = format!("Authorization: Bearer {}", h.token());
    assert_eq!(mac_again(port).send("POST", &path, &[&token], hello).await.status, 429, "even the right token");
    assert_eq!(mac_again(port).get("/login").await.status, 200, "the sign-in page on this Mac sends no token");
}

#[tokio::test(flavor = "multi_thread")]
async fn every_answer_says_nosniff_and_the_app_page_runs_only_its_own_scripts() {
    let ip = lan();
    let h = Harness::new();
    let port = h.running.ctx.http_port;
    let mac = || Browser::signed(Ipv4Addr::LOCALHOST, &h);
    let page = mac().get("/").await;
    assert_eq!(page.status, 200);
    assert_eq!(
        page.header("content-security-policy"),
        Some(
            "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data: blob:; media-src 'self' blob:; \
             connect-src 'self'; font-src 'self'; frame-src https://www.youtube-nocookie.com; worker-src 'self' blob:; \
             object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'"
        )
    );
    let login = mac_again(port).get("/login").await;
    assert_eq!(
        login.header("content-security-policy"),
        Some(
            "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; connect-src 'self'; \
             img-src data:; base-uri 'none'; form-action 'self'; frame-ancestors 'none'"
        )
    );
    assert_eq!(login.header("referrer-policy"), Some("no-referrer"));
    h.running.ctx.gate.set_up();
    listening(&h, ip, true).await;
    let answers = [
        ("the app", mac().get("/").await),
        ("JSON", mac().get("/api/me").await),
        ("a missing asset", mac().get("/assets/missing.js").await),
        ("a missing file", mac().get(&format!("/{}/0/x.mp4", "ab".repeat(20))).await),
        ("another website", mac().send("GET", "/api/me", &["Sec-Fetch-Site: cross-site"], "").await),
        ("the sign-in page", Browser::on(ip, &h).get("/login").await),
        ("a stranger's API call", Browser::on(ip, &h).get("/api/jobs").await),
    ];
    for (what, answer) in answers {
        assert_eq!(answer.header("x-content-type-options"), Some("nosniff"), "{what}: {}", answer.headers);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_token_over_loopback_reaches_the_command_lines_requests_whatever_the_address() {
    let ip = lan();
    let h = Harness::new();
    h.running.ctx.gate.set_up();
    listening(&h, ip, true).await;
    let phone = Browser::signed(ip, &h);
    assert_eq!(phone.get("/api/jobs").await.status, 200);
    let (port, token, wrong) = (h.running.ctx.http_port, h.token(), "0".repeat(64));
    let path = format!("{}?version=0.1.0&wire={WIRE_VERSION}", crate::wire::PATH);
    let bearer = |token: &str| format!("Authorization: Bearer {token}");
    let hello = r#"{"op":"hello"}"#;
    let session = phone.cookie.clone().unwrap().strip_prefix("torrential_session=").unwrap().to_string();

    for (who, browser, token) in [
        ("another machine", Browser::on(ip, &h), None),
        ("another machine with a wrong token", Browser::on(ip, &h), Some(&wrong)),
        ("another machine with this user's token", Browser::on(ip, &h), Some(&token)),
        ("a signed-in phone", phone, None),
        ("a signed-in phone's session as a token", Browser::on(ip, &h), Some(&session)),
        ("this Mac signed in", Browser::signed(Ipv4Addr::LOCALHOST, &h), None),
        ("this Mac without a token", mac_again(port), None),
        ("this Mac with a wrong token", mac_again(port), Some(&wrong)),
    ] {
        let headers: Vec<String> = token.map(|token| bearer(token)).into_iter().collect();
        let headers: Vec<&str> = headers.iter().map(String::as_str).collect();
        let answer = browser.send("POST", &path, &headers, hello).await;
        assert_eq!((answer.status, answer.header("www-authenticate")), (401, Some("Bearer")), "{who}");
    }
    let mine = mac_again(port).send("POST", &path, &[&bearer(&token)], hello).await;
    assert_eq!(mine.status, 200);
    assert!(mine.text().contains(r#""type":"hello","engine_version":"0.1.0""#), "{}", mine.text());
    let api = mac_again(port).send("GET", "/api/jobs", &[&bearer(&token)], "").await;
    assert_eq!(api.status, 200, "the token opens the web app's routes too");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cast_grant_serves_its_one_file_to_a_tv_until_it_is_dropped() {
    let ip = lan();
    let h = Harness::new();
    let film = torrent(71, "film", &[("film.mp4", 4 * MIB), ("other.mp4", MIB)]);
    let bytes = written(&h.downloads().join("film/film.mp4"), 4 * MIB);
    written(&h.downloads().join("film/other.mp4"), MIB);
    h.get(h.torrent_file(&film), &[]).await.unwrap();
    h.until("downloading", |jobs| jobs[0].status.name() == "downloading").await;
    let id = film.info_hash.id();

    let waiting = h.running.ctx.gate.grant(id, 0, "film.mp4").unwrap();
    listening(&h, ip, true).await;
    let tv = Browser::on(ip, &h);
    let mut playing = TcpStream::connect((ip, tv.port)).await.unwrap();
    let request = format!("GET {} HTTP/1.1\r\nHost: {}\r\n\r\n", waiting.path(), tv.host);
    playing.write_all(request.as_bytes()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    drop(waiting);
    let mut received = Vec::new();
    tokio::time::timeout(Duration::from_secs(2), playing.read_to_end(&mut received))
        .await
        .expect("dropping the grant ends the stream the TV was waiting on")
        .unwrap();
    assert!(received.len() < MIB as usize, "no piece had arrived");
    listening(&h, ip, false).await;

    h.swarm.set_rate(100 * GIB);
    let grant = h.running.ctx.gate.grant(id, 0, "film.mp4").unwrap();
    listening(&h, ip, true).await;
    let range = tv.send("GET", grant.path(), &["Range: bytes=1000-1099"], "").await;
    assert_eq!((range.status, range.body.as_slice()), (206, &bytes[1000..1100]));
    let head = tv.send("HEAD", grant.path(), &[], "").await;
    assert_eq!((head.status, head.header("content-length")), (200, Some("4194304")));
    let query = tv.get(&format!("{}?/api/jobs", grant.path())).await;
    assert_eq!((query.status, query.body.len()), (200, 4 * MIB as usize), "a query changes nothing a grant serves");
    assert_eq!(tv.send("POST", grant.path(), &[], "{}").await.status, 405);

    let token = grant.path().strip_prefix("/cast/").unwrap().split('/').next().unwrap();
    let ended = "This cast has ended, so press Play on TV again.\n";
    for path in [
        format!("/cast/{token}/other.mp4"),
        format!("/cast/{token}/film.mp4/"),
        format!("/cast/{token}/..%2Fother.mp4"),
        format!("/cast/{token}/../1/other.mp4"),
        format!("/cast/{}/film.mp4", token.to_uppercase()),
        format!("/cast/{}/film.mp4", "0".repeat(64)),
    ] {
        let answer = tv.get(&path).await;
        assert_eq!((answer.status, answer.text().as_str()), (404, ended), "{path}");
    }
    let other = tv.get(&format!("/{}/1/other.mp4", id.to_hex())).await;
    assert_eq!(other.status, 303, "the grant reaches no other file");
    assert_eq!(tv.get("/api/jobs").await.status, 401);

    let path = grant.path().to_string();
    h.running.ctx.gate.set_up();
    drop(grant);
    let after = tv.get(&path).await;
    assert_eq!((after.status, after.text().as_str()), (404, ended), "while an account keeps the network open");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_account_made_while_the_engine_starts_listening_still_opens_it_to_the_network() {
    let ip = lan();
    let mut h = Harness::new();
    h.running.http.abort();
    let _ = (&mut h.running.http).await;
    let ctx = h.running.ctx.clone();
    let reach = ctx.gate.reach();
    // Another port than the engine's, which a client socket elsewhere may take once it is free.
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    ctx.gate.set_up();
    tokio::spawn(http::accept(ctx, listener, reach));
    listening(&h, ip, true).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_connection_from_the_network_that_sends_no_whole_request_closes_within_the_request_wait() {
    let ip = lan();
    let h = Harness::with_outside(
        fake::Search::new(fake::isos()),
        Outside { request_wait: Some(Duration::from_millis(200)), ..Outside::default() },
    );
    h.running.ctx.gate.set_up();
    listening(&h, ip, true).await;
    let port = h.running.ctx.http_port;
    let idle = TcpStream::connect((ip, port)).await.unwrap();
    let mut slow = TcpStream::connect((ip, port)).await.unwrap();
    slow.write_all(format!("GET /login HTTP/1.1\r\nHost: {ip}:{port}\r\n").as_bytes()).await.unwrap();
    let mut body = TcpStream::connect((ip, port)).await.unwrap();
    let head = format!(
        "POST /api/login HTTP/1.1\r\nHost: {ip}:{port}\r\nContent-Type: application/json\r\nContent-Length: 20\r\n\r\n"
    );
    body.write_all(head.as_bytes()).await.unwrap();
    for (mut stream, what) in
        [(idle, "a connection that sends nothing"), (slow, "a head that never ends"), (body, "a body that never comes")]
    {
        let mut rest = Vec::new();
        tokio::time::timeout(Duration::from_secs(2), stream.read_to_end(&mut rest))
            .await
            .unwrap_or_else(|_| panic!("{what} stays open"))
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&rest), "", "{what}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_signed_in_phone_gets_in_while_strangers_hold_every_connection_they_may() {
    let ip = lan();
    let h = Harness::new();
    h.running.ctx.gate.set_up();
    listening(&h, ip, true).await;
    let port = h.running.ctx.http_port;
    let phone = Browser::signed(ip, &h);
    let mut held = Vec::new();
    for _ in 0..16 {
        held.push(TcpStream::connect((ip, port)).await.unwrap());
    }
    let me = phone.get("/api/me").await;
    assert_eq!((me.status, &me.json()["user"]["name"]), (200, &json!("ada")));
    let mut rest = Vec::new();
    tokio::time::timeout(Duration::from_secs(2), held[0].read_to_end(&mut rest))
        .await
        .expect("the oldest stranger closes to make room")
        .unwrap();
    assert_eq!(mac_again(port).get("/login").await.status, 200, "the Mac gets in");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_signed_in_phone_whose_first_request_is_slow_stays_open_while_strangers_come() {
    let ip = lan();
    let h = Harness::new();
    h.running.ctx.gate.set_up();
    listening(&h, ip, true).await;
    let port = h.running.ctx.http_port;
    let body = r#"{"refs":["x"]}"#;
    let head = format!(
        "POST /api/pause HTTP/1.1\r\nHost: {ip}:{port}\r\n{}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        super::cookie(),
        body.len()
    );
    let mut slow = TcpStream::connect((ip, port)).await.unwrap();
    slow.write_all(head.as_bytes()).await.unwrap();
    // Time for the engine to read the head before the strangers come.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let mut strangers = Vec::new();
    for byte in body.bytes() {
        for _ in 0..5 {
            strangers.push(TcpStream::connect((ip, port)).await.unwrap());
        }
        let _ = slow.write_all(&[byte]).await;
    }
    let mut answer = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), slow.read_to_end(&mut answer)).await;
    let answer = String::from_utf8_lossy(&answer);
    assert!(
        answer.starts_with("HTTP/1.1 404 Not Found\r\n") && answer.contains(r#""code":"invalid_ref""#),
        "the phone's request is answered as the phone's, not closed for 70 strangers: {answer:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_whose_body_arrives_after_its_session_ends_is_refused_and_changes_nothing() {
    let ip = lan();
    let h = Harness::new();
    let film = torrent(71, "film", &[("film.mp4", MIB)]);
    h.get(h.torrent_file(&film), &[]).await.unwrap();
    h.running.ctx.gate.set_up();
    listening(&h, ip, true).await;
    let port = h.running.ctx.http_port;
    let body = format!(r#"{{"refs":["{}"]}}"#, film.info_hash.id().to_hex());
    let head = format!(
        "POST /api/remove HTTP/1.1\r\nHost: {ip}:{port}\r\n{}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        super::cookie(),
        body.len()
    );
    let mut slow = TcpStream::connect((ip, port)).await.unwrap();
    slow.write_all(head.as_bytes()).await.unwrap();
    // Time for the engine to read the head and trust the phone's connection.
    tokio::time::sleep(Duration::from_millis(300)).await;
    h.running.ctx.accounts.end("ada").unwrap();
    slow.write_all(body.as_bytes()).await.unwrap();
    let mut answer = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), slow.read_to_end(&mut answer)).await;
    let answer = String::from_utf8_lossy(&answer);
    assert!(
        answer.starts_with("HTTP/1.1 401 Unauthorized\r\n") && answer.contains(r#""code":"not_signed_in""#),
        "the phone's request is answered as a stranger's: {answer:?}"
    );
    let left: Vec<_> = h.status().await.into_iter().map(|job| job.id).collect();
    assert_eq!(left, [film.info_hash.id()], "the film is not removed");
}

/// Another program on `port` of the home network, so the engine cannot listen there. macOS lets
/// it sit on every address beside the engine's 127.0.0.1, and Linux on the home address.
pub(super) fn squatter(ip: Ipv4Addr, port: u16) -> std::net::TcpListener {
    let at = if cfg!(target_os = "macos") { Ipv4Addr::UNSPECIFIED } else { ip };
    std::net::TcpListener::bind((at, port)).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_engine_keeps_trying_the_home_network_while_another_program_holds_its_port() {
    let ip = lan();
    let h = Harness::new();
    let port = h.running.ctx.http_port;
    let squatter = squatter(ip, port);
    h.running.ctx.gate.set_up();
    let why = format!(
        "no phone or TV can reach this computer yet, because torrential cannot listen on the home network on port {port} (address in use) and keeps trying"
    );
    unreachable(&h, Some(&why)).await;
    let mac = Browser::signed(Ipv4Addr::LOCALHOST, &h);
    assert_eq!(mac.get("/api/me").await.json()["user"]["name"], "ada", "the Mac keeps 127.0.0.1");
    drop(squatter);
    listening(&h, ip, true).await;
    unreachable(&h, None).await;
}

/// Waits until the engine gives `why` no phone or TV can reach it.
async fn unreachable(h: &Harness, why: Option<&str>) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let said = h.running.ctx.gate.unreachable(h.running.ctx.http_port);
        if said.as_deref() == why {
            return;
        }
        assert!(Instant::now() < deadline, "the engine says {said:?}, not {why:?}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn loopback_keeps_its_checks() {
    let h = Harness::new();
    let port = h.running.ctx.http_port;
    let mac = || Browser::signed(Ipv4Addr::LOCALHOST, &h);
    assert_eq!(mac().get("/api/jobs").await.status, 200);
    let rebound = Browser { host: format!("rebound.example:{port}"), ..mac() };
    assert_eq!(rebound.get("/api/jobs").await.status, 403);
    let cross = mac().send("POST", "/api/pause", &["Sec-Fetch-Site: cross-site"], r#"{"refs":["x"]}"#).await;
    assert_eq!(cross.status, 403);
    let form = mac().send("POST", "/api/pause", &["Content-Type: text/plain"], "").await;
    assert_eq!(form.status, 415);
    if let Some(name) = h.running.ctx.gate.local_name() {
        let by_name = Browser { host: format!("{name}:{port}"), ..mac() };
        let search = "/api/search?q=sintel%20trailer";
        let moved = by_name.get(search).await;
        let location = format!("http://127.0.0.1:{port}{search}");
        assert_eq!(
            (moved.status, moved.header("location"), moved.body.len()),
            (307, Some(location.as_str()), 0),
            "its own .local name goes to 127.0.0.1, where browsers say which site asked"
        );
        let followed = mac().send("GET", search, &["Sec-Fetch-Site: cross-site"], "").await;
        assert_eq!(followed.status, 403, "a browser that follows it from another website says so");
        let pause = by_name.send("POST", "/api/pause", &[], r#"{"refs":["all"]}"#).await;
        assert_eq!(
            (pause.status, pause.header("location")),
            (307, Some(format!("http://127.0.0.1:{port}/api/pause").as_str()))
        );
    }
    assert_eq!(crate::exit::code(ErrorCode::LocalOnly), 6);
}

fn mac_again(port: u16) -> Browser {
    Browser { ip: IpAddr::V4(Ipv4Addr::LOCALHOST), port, host: format!("127.0.0.1:{port}"), cookie: None }
}

/// Cloudflare's siteverify as a test runs it: it answers each check with the verdict it holds
/// then, or never while it holds none, and keeps what each check sent.
struct Siteverify {
    url: String,
    verdict: Arc<Mutex<Option<Value>>>,
    asked: Arc<Mutex<Vec<Value>>>,
}

impl Siteverify {
    async fn new() -> Self {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let url = format!("http://{}/siteverify", listener.local_addr().unwrap());
        let (verdict, asked) = (Arc::new(Mutex::new(None::<Value>)), Arc::new(Mutex::new(Vec::new())));
        let (answers, kept) = (verdict.clone(), asked.clone());
        tokio::spawn(async move {
            let mut unanswered = Vec::new();
            while let Ok((mut socket, _)) = listener.accept().await {
                let mut request = Vec::new();
                let body = loop {
                    let mut buf = [0; 4096];
                    let read = socket.read(&mut buf).await.unwrap();
                    assert!(read > 0, "a whole check");
                    request.extend_from_slice(&buf[..read]);
                    let Some(at) = request.windows(4).position(|w| w == b"\r\n\r\n") else { continue };
                    let head = String::from_utf8_lossy(&request[..at]).to_ascii_lowercase();
                    let length: usize =
                        head.lines().find_map(|line| line.strip_prefix("content-length: ")?.parse().ok()).unwrap();
                    if request.len() >= at + 4 + length {
                        break serde_json::from_slice::<Value>(&request[at + 4..]).unwrap();
                    }
                };
                kept.lock().unwrap().push(body);
                let Some(verdict) = answers.lock().unwrap().clone() else {
                    unanswered.push(socket);
                    continue;
                };
                let verdict = verdict.to_string();
                let answer = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{verdict}",
                    verdict.len()
                );
                socket.write_all(answer.as_bytes()).await.unwrap();
            }
        });
        Self { url, verdict, asked }
    }

    fn answer(&self, verdict: Value) {
        *self.verdict.lock().unwrap() = Some(verdict);
    }

    fn asked(&self) -> Vec<Value> {
        self.asked.lock().unwrap().clone()
    }
}

/// An engine with Turnstile keys whose checks go to `siteverify`, set up with the admin `ada`, and
/// listening on the home network.
async fn checked(siteverify: &Siteverify) -> Harness {
    checked_showing(siteverify, Appearance::default()).await
}

/// [`checked`], with the widget shown as `turnstile.appearance` says.
async fn checked_showing(siteverify: &Siteverify, turnstile_appearance: Appearance) -> Harness {
    let env = Env::from_pairs([
        (hooks::ENGINE, "fake"),
        (hooks::TURNSTILE_ENDPOINT, siteverify.url.as_str()),
        (hooks::TURNSTILE_WAIT, "200ms"),
        (TURNSTILE_SITE_KEY, "0x4site"),
        (TURNSTILE_SECRET_KEY, "0x4secret"),
    ]);
    let outside = Outside { turnstile: env.turnstile().unwrap(), turnstile_appearance, ..Outside::default() };
    let h = Harness::with_outside(fake::Search::new(fake::isos()), outside);
    set_up(&h).await;
    listening(&h, lan(), true).await;
    h
}

#[tokio::test(flavor = "multi_thread")]
async fn the_widget_shows_always_unless_config_yaml_hides_it_until_cloudflare_asks() {
    let siteverify = Siteverify::new().await;
    for (appearance, shown, hidden) in [
        (Appearance::Always, r#"appearance: "always","#, false),
        (Appearance::Execute, r#"appearance: "execute","#, false),
        (Appearance::InteractionOnly, r#"appearance: "interaction-only","#, true),
    ] {
        let h = checked_showing(&siteverify, appearance).await;
        let page = Browser::on(lan(), &h).get("/login").await;
        let text = page.text();
        assert!(text.contains(shown), "{text}");
        assert_eq!(text.contains(r#"widget.style.display = "contents";"#), hidden, "{text}");
        assert!(text.contains("go.disabled = true;"), "{text}");
    }
}

fn signing_in(turnstile: &str) -> Value {
    json!({ "username": "ada", "password": PASSWORD, "remember": true, "turnstile": turnstile })
}

const CAPTCHA_FAILED: (u16, &str, &str) = (403, "captcha_failed", "The sign-in check failed, so try again.");

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_signs_in_once_cloudflare_passes_its_token_for_this_page() {
    let ip = lan();
    let siteverify = Siteverify::new().await;
    let h = checked(&siteverify).await;
    let mut phone = Browser::on(ip, &h);
    let page = phone.get("/login").await;
    assert!(
        page.text().contains(
            r#"<script src="https://challenges.cloudflare.com/turnstile/v0/api.js?render=explicit"></script>"#
        ) && page.text().contains(r#"sitekey: "0x4site","#)
            && page.text().contains("remember: remember, turnstile: token }")
            && !page.text().contains("{{"),
        "{}",
        page.text()
    );
    assert_eq!(
        page.header("content-security-policy"),
        Some(
            "default-src 'none'; script-src 'unsafe-inline' https://challenges.cloudflare.com; style-src 'unsafe-inline'; \
             connect-src 'self' https://challenges.cloudflare.com; frame-src https://challenges.cloudflare.com; \
             img-src data:; base-uri 'none'; form-action 'self'; frame-ancestors 'none'"
        )
    );
    siteverify.answer(json!({ "success": true, "action": "login", "hostname": ip.to_string(), "error-codes": [] }));

    let signed = phone.sign("/api/login", &[], signing_in("XXXX.DUMMY.TOKEN")).await;

    assert_eq!(signed.status, 200, "{}", signed.text());
    let [asked] = siteverify.asked().try_into().unwrap();
    assert_eq!(
        (&asked["secret"], &asked["response"], &asked["remoteip"]),
        (&json!("0x4secret"), &json!("XXXX.DUMMY.TOKEN"), &json!(ip.to_string()))
    );
    let key = asked["idempotency_key"].as_str().unwrap();
    assert_eq!(key.split('-').map(str::len).collect::<Vec<_>>(), [8, 4, 4, 4, 12], "a UUID: {key}");
    assert_eq!(phone.get("/api/me").await.json()["user"]["name"], "ada");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_cloudflare_does_not_pass_for_this_page_is_refused_before_its_password_is_read() {
    let ip = lan();
    let siteverify = Siteverify::new().await;
    let h = checked(&siteverify).await;
    let mut phone = Browser::on(ip, &h);
    let refused = phone.sign("/api/login", &[], json!({ "username": "ada", "password": PASSWORD })).await;
    assert_eq!(refused.error(), is(CAPTCHA_FAILED), "no token");
    assert!(siteverify.asked().is_empty(), "a sign-in with no token asks Cloudflare nothing");

    let host = ip.to_string();
    let wrong_password = json!({ "username": "ada", "password": "incorrect", "turnstile": "XXXX.DUMMY.TOKEN" });
    for (verdict, what) in [
        (json!({ "success": false, "error-codes": ["invalid-input-response"] }), "a failed check"),
        (json!({ "success": true, "action": "signup", "hostname": host }), "another action"),
        (json!({ "success": true, "action": "login", "hostname": "tv.example.com" }), "another site's page"),
    ] {
        siteverify.answer(verdict);
        let refused = phone.sign("/api/login", &[], signing_in("XXXX.DUMMY.TOKEN")).await;
        assert_eq!(refused.error(), is(CAPTCHA_FAILED), "{what}");
        let unread = phone.sign("/api/login", &[], wrong_password.clone()).await;
        assert_eq!(unread.error(), is(CAPTCHA_FAILED), "{what}, before the password is read");
    }
    assert_eq!(siteverify.asked().len(), 6);
    assert_eq!(phone.get("/api/jobs").await.error(), is(NOT_SIGNED_IN));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_fails_closed_when_cloudflare_does_not_answer_within_its_timeout() {
    let siteverify = Siteverify::new().await;
    let h = checked(&siteverify).await;
    let mut phone = Browser::on(lan(), &h);
    let started = Instant::now();

    let unanswered = phone.sign("/api/login", &[], signing_in("XXXX.DUMMY.TOKEN")).await;

    let message = "The sign-in check could not reach Cloudflare, so try again in a moment.";
    assert_eq!(unanswered.error(), is((503, "network_unavailable", message)));
    assert!(started.elapsed() >= Duration::from_millis(200), "{:?}", started.elapsed());
    assert_eq!(siteverify.asked().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn this_mac_signs_in_with_no_turnstile_so_it_works_with_no_internet() {
    let siteverify = Siteverify::new().await;
    let h = checked(&siteverify).await;
    let mut mac = mac_again(h.running.ctx.http_port);
    let page = mac.get("/login").await;
    assert!(!page.text().contains("cloudflare"), "{}", page.text());
    assert!(!page.header("content-security-policy").unwrap().contains("cloudflare"));

    let signed = mac.login(PASSWORD, true).await;

    assert_eq!(signed.status, 200, "{}", signed.text());
    assert!(siteverify.asked().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn with_no_turnstile_keys_the_sign_in_page_loads_nothing_from_cloudflare() {
    let ip = lan();
    let h = Harness::new();
    set_up(&h).await;
    listening(&h, ip, true).await;
    let mut phone = Browser::on(ip, &h);
    let page = phone.get("/login").await;
    assert!(!page.text().contains("cloudflare") && !page.text().contains("{{"), "{}", page.text());
    assert!(!page.header("content-security-policy").unwrap().contains("cloudflare"));
    assert_eq!(phone.login(PASSWORD, true).await.status, 200);
}

/// An engine whose config.yaml names `background` for the sign-in page.
fn with_background(background: Image) -> Harness {
    let branding = Branding { background: Some(background), ..Branding::default() };
    Harness::with_outside(fake::Search::new(fake::isos()), Outside { branding, ..Outside::default() })
}

#[tokio::test(flavor = "multi_thread")]
async fn the_sign_in_page_puts_its_form_on_a_card_over_the_background_config_yaml_names() {
    let policy = |img: &str| {
        format!(
            "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; connect-src 'self'; \
             img-src {img}; base-uri 'none'; form-action 'self'; frame-ancestors 'none'"
        )
    };
    let h = Harness::new();
    let plain = mac_again(h.running.ctx.http_port);
    let page = plain.get("/login").await;
    assert!(page.text().contains("{ display: none; }\n</style>") && !page.text().contains("{{"), "{}", page.text());
    assert_eq!(page.header("content-security-policy"), Some(policy("data:").as_str()));
    assert_eq!(plain.get("/login/background").await.status, 404);

    let picture = tempfile::Builder::new().suffix(".jpeg").tempfile().unwrap();
    std::fs::write(picture.path(), b"\xff\xd8\xff picture").unwrap();
    let h = with_background(Image::File(picture.path().into()));
    let stranger = mac_again(h.running.ctx.http_port);
    let page = stranger.get("/login").await;
    assert!(
        page.text().contains(r#"url("/login/background")"#) && page.text().contains("backdrop-filter: blur(16px)"),
        "{}",
        page.text()
    );
    assert_eq!(page.header("content-security-policy"), Some(policy("data: 'self'").as_str()));
    let served = stranger.get("/login/background?file=/etc/passwd").await;
    assert_eq!(
        (served.status, served.header("content-type"), served.header("cache-control")),
        (200, Some("image/jpeg"), Some("private, max-age=3600"))
    );
    assert_eq!(served.body, b"\xff\xd8\xff picture");
    for other in ["/login/background/..%2F..%2Fetc%2Fpasswd", "/login/backgrounds"] {
        assert_eq!(stranger.get(other).await.status, 303, "{other} goes to the sign-in page");
    }

    let h = with_background(Image::Url("https://pictures.example.com/wall.jpg?w=1920".into()));
    let stranger = mac_again(h.running.ctx.http_port);
    let page = stranger.get("/login").await;
    assert!(page.text().contains(r#"url("https://pictures.example.com/wall.jpg?w=1920")"#), "{}", page.text());
    assert_eq!(page.header("content-security-policy"), Some(policy("data: https://pictures.example.com").as_str()));
    assert_eq!(stranger.get("/login/background").await.status, 404);

    let h = with_background(Image::Url(r#"data:image/svg+xml,<svg xmlns="http://www.w3.org/2000/svg"></svg>"#.into()));
    let page = mac_again(h.running.ctx.http_port).get("/login").await;
    assert!(
        page.text()
            .contains(r#"url("data:image/svg+xml,\3c svg xmlns=\22 http://www.w3.org/2000/svg\22 \3e \3c /svg\3e ")"#),
        "{}",
        page.text()
    );
    assert_eq!(page.header("content-security-policy"), Some(policy("data:").as_str()));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_pages_carry_the_name_and_favicon_config_yaml_names_before_any_script_runs() {
    let h = Harness::new();
    let app = Browser::signed(Ipv4Addr::LOCALHOST, &h).get("/").await;
    assert!(
        app.text().contains("<title>torrential</title>") && app.text().contains(r#"href="data:,""#),
        "{}",
        app.text()
    );

    let icon = tempfile::Builder::new().suffix(".png").tempfile().unwrap();
    std::fs::write(icon.path(), b"\x89PNG icon").unwrap();
    let branding = Branding {
        name: Some("Ada & Bo's <cinema>".into()),
        favicon: Some(Image::File(icon.path().into())),
        ..Branding::default()
    };
    let h = Harness::with_outside(fake::Search::new(fake::isos()), Outside { branding, ..Outside::default() });
    let app = Browser::signed(Ipv4Addr::LOCALHOST, &h).get("/watch/9b5212").await;
    assert!(app.text().contains("<title>Ada &amp; Bo's &lt;cinema&gt;</title>"), "{}", app.text());
    assert!(app.text().contains(r#"<link rel="icon" href="/api/branding/favicon""#), "{}", app.text());
    assert!(app.header("content-security-policy").unwrap().contains("img-src 'self' data: blob:;"));
    let stranger = mac_again(h.running.ctx.http_port);
    let login = stranger.get("/login").await;
    assert!(login.text().contains("Ada &amp; Bo's &lt;cinema&gt;</title>"), "{}", login.text());
    assert!(login.text().contains(r#"<link rel="icon" href="/login/favicon">"#), "{}", login.text());
    assert!(login.header("content-security-policy").unwrap().contains("img-src data: 'self';"));
    let served = stranger.get("/login/favicon").await;
    assert_eq!((served.status, served.header("content-type")), (200, Some("image/png")));
    assert_eq!(served.body, b"\x89PNG icon");

    let favicon = "https://icons.example.com/tab.svg?v=2&dark";
    let branding = Branding { favicon: Some(Image::Url(favicon.into())), ..Branding::default() };
    let h = Harness::with_outside(fake::Search::new(fake::isos()), Outside { branding, ..Outside::default() });
    let app = Browser::signed(Ipv4Addr::LOCALHOST, &h).get("/").await;
    assert!(app.text().contains("<title>torrential</title>"), "{}", app.text());
    assert!(app.text().contains(r#"href="https://icons.example.com/tab.svg?v=2&amp;dark""#), "{}", app.text());
    assert!(
        app.header("content-security-policy")
            .unwrap()
            .contains("img-src 'self' data: blob: https://icons.example.com;")
    );
    let login = mac_again(h.running.ctx.http_port).get("/login").await;
    assert!(login.header("content-security-policy").unwrap().contains("img-src data: https://icons.example.com;"));
}

const FIREFOX: &str = "Mozilla/5.0 (X11; Linux x86_64; rv:133.0) Gecko/20100101 Firefox/133.0";
const IPHONE: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Mobile/15E148 Safari/604.1";

/// Each open session `browser` lists: person, IP, network, screen, and whether it is the browser's
/// own.
async fn sessions(browser: &Browser, person: &str) -> Vec<(String, Value, Value, Value, bool)> {
    let listed = browser.get(&format!("/api/admin/sessions?person={person}")).await;
    assert_eq!(listed.status, 200, "{}", listed.text());
    let listed = listed.json()["sessions"].as_array().unwrap().clone();
    let row = |s: &Value| {
        let person = s["person"].as_str().unwrap().to_string();
        (person, s["ip"].clone(), s["network"].clone(), s["browser"].clone(), s["this_browser"].as_bool().unwrap())
    };
    listed.iter().map(row).collect()
}

/// The ID of the session `browser` holds, which the admin page lists.
async fn own_session(browser: &Browser) -> String {
    let listed = browser.get("/api/admin/sessions").await.json();
    let own = listed["sessions"].as_array().unwrap().iter().find(|s| s["this_browser"] == json!(true)).cloned();
    own.expect("its own session is listed")["id"].as_str().unwrap().to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn an_admin_sees_each_open_session_and_ends_one_or_all_of_a_persons() {
    let ip = lan();
    let h = Harness::new();
    let mut mac = set_up(&h).await;
    let port = h.running.ctx.http_port;
    let person = json!({ "name": "bo", "password": PASSWORD, "role": "viewer" });
    assert_eq!(manage(&h, "add", person).await.status, 200);
    let bo_signs_in = json!({ "username": "bo", "password": PASSWORD, "remember": true });
    let mut phone = Browser::on(ip, &h);
    let user_agent = format!("User-Agent: {IPHONE}");
    assert_eq!(phone.sign("/api/login", &[&user_agent], bo_signs_in.clone()).await.status, 200);
    assert_eq!(phone.sign("/api/password/keep", &[], json!({})).await.status, 200);
    let mut laptop = mac_again(port);
    let user_agent = format!("User-Agent: {FIREFOX}");
    assert_eq!(laptop.sign("/api/login", &[&user_agent], bo_signs_in).await.status, 200);

    let (bo_laptop, bo_phone, ada_mac) = (
        ("bo".to_string(), json!("127.0.0.1"), json!("Home"), json!("Firefox on Linux"), false),
        ("bo".to_string(), json!(ip.to_string()), json!("Home"), json!("Safari on iPhone"), false),
        ("ada".to_string(), json!("127.0.0.1"), json!("Home"), Value::Null, true),
    );
    let everyone = [bo_laptop.clone(), bo_phone.clone(), ada_mac.clone()];
    assert_eq!(sessions(&mac, "").await, everyone, "the last seen first");
    assert_eq!(sessions(&mac, "BO").await, [bo_laptop.clone(), bo_phone], "a username matches without case");
    assert_eq!(sessions(&mac, "ada").await, [ada_mac.clone()]);
    let no_one = mac.get("/api/admin/sessions?person=cy").await;
    assert_eq!(no_one.error(), is((404, "not_found", "no one has the username cy")));

    let ada = own_session(&mac).await;
    let refused = [
        ("GET", "/api/admin/sessions".to_string(), String::new()),
        ("POST", "/api/admin/sessions/end".to_string(), json!({ "session": ada }).to_string()),
        ("POST", "/api/admin/users/sign-out".to_string(), json!({ "name": "ada" }).to_string()),
    ];
    for (method, path, body) in refused {
        let answer = phone.send(method, &path, &[], &body).await;
        assert_eq!(answer.error(), is((403, "admin_only", "only an admin can do this")), "{method} {path}");
    }
    assert_eq!(sessions(&mac, "").await.len(), 3, "a viewer ends no one's session");

    let listed = mac.get("/api/admin/sessions?person=bo").await.json();
    let phone_session = listed["sessions"][1]["id"].as_str().unwrap().to_string();
    let ended = mac.sign("/api/admin/sessions/end", &[], json!({ "session": phone_session })).await;
    assert_eq!((ended.status, ended.json()), (200, json!({ "this_browser": false })), "{}", ended.text());
    assert_eq!(phone.get("/api/me").await.error(), is(NOT_SIGNED_IN));
    assert_eq!(laptop.get("/api/me").await.status, 200, "bo's other session stays open");
    assert_eq!(sessions(&mac, "").await, [bo_laptop, ada_mac.clone()]);

    let out = mac.sign("/api/admin/users/sign-out", &[], json!({ "name": "Bo" })).await;
    assert_eq!((out.status, out.json()), (200, json!({ "this_browser": false })), "{}", out.text());
    assert_eq!(laptop.get("/api/me").await.error(), is(NOT_SIGNED_IN));
    assert_eq!(sessions(&mac, "").await, [ada_mac], "the admin stays signed in");
    let no_one = mac.sign("/api/admin/users/sign-out", &[], json!({ "name": "cy" })).await;
    assert_eq!(no_one.error(), is((404, "not_found", "no one has the username cy")));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_admin_who_ends_their_own_session_is_told_this_browser_is_signed_out() {
    let ip = lan();
    let h = Harness::new();
    let mut mac = set_up(&h).await;
    let mut phone = Browser::on(ip, &h);
    assert_eq!(phone.login(PASSWORD, true).await.status, 200);

    let own = own_session(&mac).await;
    let ended = mac.sign("/api/admin/sessions/end", &[], json!({ "session": own })).await;
    assert_eq!((ended.status, ended.json()), (200, json!({ "this_browser": true })), "{}", ended.text());
    assert_eq!(mac.get("/api/me").await.error(), is(NOT_SIGNED_IN));
    assert_eq!(phone.get("/api/me").await.status, 200, "only that session ends");
    let token = format!("Authorization: Bearer {}", h.token());
    let again = mac_again(h.running.ctx.http_port)
        .send("POST", "/api/admin/sessions/end", &[&token], &json!({ "session": own }).to_string())
        .await;
    assert_eq!((again.status, again.json()), (200, json!({ "this_browser": false })), "an ended session stays ended");

    assert_eq!(mac.login(PASSWORD, true).await.status, 200);
    let out = mac.sign("/api/admin/users/sign-out", &[], json!({ "name": "ada" })).await;
    assert_eq!((out.status, out.json()), (200, json!({ "this_browser": true })), "{}", out.text());
    assert_eq!(mac.get("/api/me").await.error(), is(NOT_SIGNED_IN));
    assert_eq!(phone.get("/api/me").await.error(), is(NOT_SIGNED_IN));
}
