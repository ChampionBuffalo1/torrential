use std::net::Ipv4Addr;

use argon2::{Algorithm, Argon2, Params, PasswordHasher, Version};
use sha2::{Digest, Sha256};

use super::*;
use crate::daemon::db;

const NOW: i64 = 1_800_000_000;
const HOUR: i64 = 60 * 60;
const DAY: i64 = 24 * HOUR;
const PHONE: IpAddr = IpAddr::V4(Ipv4Addr::new(192, 168, 1, 40));
const LAPTOP: IpAddr = IpAddr::V4(Ipv4Addr::new(192, 168, 1, 41));
const PASSWORD: &str = "correct horse battery";
const WRONG: &str = "incorrect horse battery";
const OWASP: &str = "$argon2id$v=19$m=19456,t=2,p=1$";

struct Home {
    dir: tempfile::TempDir,
    accounts: Accounts,
}

impl Home {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let accounts = Accounts::open(&db::connect(&dir.path().join("state.db")).unwrap()).unwrap();
        Self { dir, accounts }
    }

    async fn add(&self, name: &str, role: Role, now: i64) -> User {
        self.accounts.add(name, PASSWORD, role, false, now).await.unwrap()
    }

    async fn sign_in(&self, name: &str, password: &str, now: i64) -> Result<(Session, Token), Refused> {
        self.accounts.sign_in(name, password, false, None, PHONE, now).await
    }

    async fn refused(&self, name: &str, password: &str, now: i64) -> Refused {
        self.sign_in(name, password, now).await.err().expect("signed in")
    }

    fn sql(&self) -> rusqlite::Connection {
        rusqlite::Connection::open(self.dir.path().join("state.db")).unwrap()
    }

    fn stored(&self, name: &str) -> String {
        self.sql().query_row("SELECT password FROM users WHERE name = ?1", [name], |r| r.get(0)).unwrap()
    }

    fn open(&self, token: &Token, now: i64) -> Option<Session> {
        self.accounts.session(&token.hex(), PHONE, now).unwrap()
    }

    /// A download, started in the incognito session `incognito` if any.
    fn job(&self, id: &str, incognito: Option<&str>) {
        let sql = "INSERT INTO jobs (id, info_hash, dir, selection, max_size, intent, added_at, incognito) \
                   VALUES (?1, 'h', x'', '[]', 0, 'running', 1, ?2)";
        self.sql().execute(sql, params![id, incognito]).unwrap();
    }

    /// Each download's players, such as `j1 ada started`.
    fn players(&self) -> Vec<String> {
        let sql = self.sql();
        let mut rows = sql
            .prepare(
                "SELECT job || ' ' || users.name || iif(first, ' started', '') FROM job_users \
                 JOIN users ON users.id = user ORDER BY job, name",
            )
            .unwrap();
        rows.query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap()
    }
}

fn usage(result: Result<impl fmt::Debug, Error>) -> String {
    let error = result.unwrap_err();
    assert_eq!(error.code, ErrorCode::Usage, "{error:?}");
    error.message
}

const TOO_COMMON: &str = "That password is too common, so choose another.";
const ONLY_ADMIN: &str = "this is the only admin, so make another person an admin first";

#[tokio::test]
async fn passwords_are_kept_as_argon2id_at_owasps_parameters() {
    let home = Home::new();
    home.add("maya", Role::Admin, NOW).await;
    let stored = home.stored("maya");
    assert!(stored.starts_with(OWASP), "{stored}");
    assert!(password::DUMMY.starts_with(OWASP), "a missing user costs as much as one who is there");
}

#[tokio::test]
async fn a_weaker_hash_is_replaced_at_the_next_sign_in() {
    let home = Home::new();
    home.add("maya", Role::Admin, NOW).await;
    let weak = Argon2::new(Algorithm::Argon2id, Version::V0x13, Params::new(8 * 1024, 1, 1, None).unwrap())
        .hash_password(PASSWORD.as_bytes())
        .unwrap()
        .to_string();
    home.sql().execute("UPDATE users SET password = ?1", [&weak]).unwrap();
    home.sign_in("maya", PASSWORD, NOW).await.unwrap();
    let rehashed = home.stored("maya");
    assert!(rehashed.starts_with(OWASP), "{rehashed}");
    home.sign_in("maya", PASSWORD, NOW).await.unwrap();
    assert_eq!(home.stored("maya"), rehashed, "a current hash is kept");
}

#[tokio::test]
async fn a_missing_user_and_a_wrong_password_are_refused_alike() {
    let home = Home::new();
    home.add("maya", Role::Admin, NOW).await;
    assert_eq!(home.refused("maya", WRONG, NOW).await, Refused::BadLogin);
    assert_eq!(home.refused("theo", PASSWORD, NOW).await, Refused::BadLogin);
}

#[tokio::test(start_paused = true)]
async fn a_missing_user_waits_for_a_hash_like_anyone_and_gives_up_after_five_seconds() {
    let home = Home::new();
    home.add("maya", Role::Admin, NOW).await;
    let _all = home.accounts.hashing.clone().acquire_many_owned(HASHES as u32).await.unwrap();
    for name in ["maya", "theo"] {
        let started = tokio::time::Instant::now();
        let Refused::Failed(error) = home.refused(name, WRONG, NOW).await else {
            panic!("{name} was not kept waiting")
        };
        assert_eq!(error.message, "torrential is busy, so try again in a moment");
        assert_eq!(started.elapsed(), Duration::from_secs(5));
    }
}

#[tokio::test]
async fn five_wrong_passwords_make_a_username_wait_a_minute_doubling_up_to_fifteen() {
    let home = Home::new();
    home.add("maya", Role::Admin, NOW).await;
    for _ in 0..5 {
        assert_eq!(home.refused("maya", WRONG, NOW).await, Refused::BadLogin);
    }
    let mut now = NOW;
    for wait in [60, 120, 240, 480, 900, 900] {
        let early = home.refused("maya", PASSWORD, now + wait - 1).await;
        assert_eq!(early, Refused::Wait(1), "even the right password waits {wait} s");
        now += wait;
        assert_eq!(home.refused("maya", WRONG, now).await, Refused::BadLogin);
    }
    assert_eq!(
        Refused::Wait(61).to_string(),
        "Too many wrong passwords for that username, so wait 2 minutes and try again."
    );
}

#[tokio::test]
async fn a_right_password_starts_the_count_again() {
    let home = Home::new();
    home.add("maya", Role::Admin, NOW).await;
    for round in 0..2 {
        for _ in 0..4 {
            assert_eq!(home.refused("maya", WRONG, NOW + round * 60).await, Refused::BadLogin);
        }
        home.sign_in("maya", PASSWORD, NOW + round * 60).await.unwrap();
    }
}

#[tokio::test]
async fn usernames_no_one_has_wait_too() {
    let home = Home::new();
    for _ in 0..5 {
        assert_eq!(home.refused("ghost", WRONG, NOW).await, Refused::BadLogin);
    }
    assert_eq!(home.refused("GHOST", WRONG, NOW).await, Refused::Wait(60));
}

#[tokio::test]
async fn an_address_gets_ten_tries_a_minute() {
    let home = Home::new();
    for n in 0..10 {
        assert_eq!(home.refused(&format!("guess{n}"), WRONG, NOW).await, Refused::BadLogin);
    }
    assert_eq!(home.refused("guess", WRONG, NOW + 59).await, Refused::TooManyTries);
    let other = home.accounts.sign_in("guess", WRONG, false, None, LAPTOP, NOW + 59).await;
    assert_eq!(other.err(), Some(Refused::BadLogin));
    assert_eq!(home.refused("guess", WRONG, NOW + 60).await, Refused::BadLogin);
}

#[tokio::test]
async fn common_passwords_and_the_username_are_refused() {
    let home = Home::new();
    for (name, password) in [("maya", "sunshine"), ("maya", "SunShine"), ("maya.rivers", "Maya.Rivers")] {
        assert_eq!(usage(home.accounts.add(name, password, Role::Admin, false, NOW).await), TOO_COMMON, "{password}");
    }
    let maya = home.add("maya", Role::Admin, NOW).await;
    assert_eq!(usage(home.accounts.set_password(&maya.id, "trustno1", false, NOW).await), TOO_COMMON);
}

#[tokio::test]
async fn a_new_password_is_8_to_256_characters() {
    let home = Home::new();
    let add = |password: String| {
        let accounts = &home.accounts;
        async move { accounts.add("maya", &password, Role::Admin, false, NOW).await }
    };
    let too = "A password needs 8 to 256 characters, so choose another.";
    assert_eq!(usage(add("q7#kLm2".into()).await), too);
    assert_eq!(usage(add("é".repeat(257)).await), too);
    let maya = add("é".repeat(256)).await.unwrap();
    home.accounts.set_password(&maya.id, "q7#kLm2x", false, NOW).await.unwrap();
}

#[tokio::test]
async fn passwords_are_compared_after_nfkc() {
    let home = Home::new();
    let maya = home.accounts.add("maya", "cafe\u{301} society", Role::Admin, false, NOW).await.unwrap();
    home.sign_in("maya", "caf\u{e9} society", NOW).await.unwrap();
    home.accounts.set_password(&maya.id, "Ｓｅｃｒｅｔ ｇａｒｄｅｎ", false, NOW).await.unwrap();
    home.sign_in("maya", "Secret garden", NOW).await.unwrap();
}

#[tokio::test]
async fn a_password_an_admin_set_must_be_changed() {
    let home = Home::new();
    let maya = home.add("maya", Role::Admin, NOW).await;
    home.accounts.set_password(&maya.id, "temporary horse", true, NOW + 5).await.unwrap();
    let found = home.accounts.find("maya").unwrap().unwrap();
    assert_eq!((found.password_at, found.must_change), (NOW + 5, true));
    assert!(home.sign_in("maya", "temporary horse", NOW + 5).await.unwrap().0.must_change);
}

#[tokio::test]
async fn usernames_match_without_case_and_are_listed_with_their_open_sessions_and_addresses() {
    let home = Home::new();
    let maya = home.add("Maya", Role::Admin, NOW).await;
    home.add("theo", Role::Viewer, NOW + 1).await;
    assert_eq!(home.accounts.find("MAYA").unwrap().map(|user| user.id), Some(maya.id));
    assert_eq!(
        usage(home.accounts.add("maya", "another horse", Role::Viewer, false, NOW).await),
        "someone already has the username maya"
    );
    home.sign_in("maya", PASSWORD, NOW + 10).await.unwrap();
    home.sign_in("maya", PASSWORD, NOW + 10).await.unwrap();
    home.accounts.sign_in("maya", PASSWORD, false, None, LAPTOP, NOW + 10).await.unwrap();
    let listed = |now| {
        let users = home.accounts.users(now).unwrap();
        users.into_iter().map(|(user, counts)| (user.name, user.role, user.seen_at, counts)).collect::<Vec<_>>()
    };
    assert_eq!(
        listed(NOW + 10),
        [
            ("Maya".into(), Role::Admin, Some(NOW + 10), SessionCounts { sessions: 3, ips: 2 }),
            ("theo".into(), Role::Viewer, None, SessionCounts { sessions: 0, ips: 0 })
        ]
    );
    assert_eq!(
        listed(NOW + 10 + 12 * HOUR)[0].3,
        SessionCounts { sessions: 0, ips: 0 },
        "a session idle for 12 hours is not open"
    );
}

#[tokio::test]
async fn the_database_keeps_only_a_hash_of_the_token() {
    let home = Home::new();
    home.add("maya", Role::Admin, NOW).await;
    let (_, token) = home.sign_in("maya", PASSWORD, NOW).await.unwrap();
    let stored: Vec<u8> = home.sql().query_row("SELECT token_hash FROM sessions", [], |r| r.get(0)).unwrap();
    assert_eq!(stored, Sha256::digest(token.0).to_vec());
}

#[tokio::test]
async fn without_keep_me_signed_in_a_session_ends_after_12_hours_idle() {
    let home = Home::new();
    home.add("maya", Role::Admin, NOW).await;
    let (session, token) = home.sign_in("maya", PASSWORD, NOW).await.unwrap();
    assert_eq!(home.open(&token, NOW + 11 * HOUR), Some(session.clone()));
    assert_eq!(home.open(&token, NOW + 23 * HOUR - 1), Some(session), "each request starts the 12 hours again");
    assert_eq!(home.open(&token, NOW + 35 * HOUR - 1), None);
}

#[tokio::test]
async fn keep_me_signed_in_lasts_400_days_from_sign_in() {
    let home = Home::new();
    home.add("maya", Role::Admin, NOW).await;
    let (session, token) = home.accounts.sign_in("maya", PASSWORD, true, None, PHONE, NOW).await.unwrap();
    assert!(session.remember);
    assert_eq!(home.open(&token, NOW + 399 * DAY), Some(session.clone()));
    assert_eq!(home.open(&token, NOW + 400 * DAY - 1), Some(session));
    assert_eq!(home.open(&token, NOW + 400 * DAY), None);
}

#[tokio::test]
async fn sessions_end_one_all_but_one_or_all() {
    let home = Home::new();
    let maya = home.add("maya", Role::Admin, NOW).await;
    home.add("theo", Role::Viewer, NOW).await;
    let mut tokens = Vec::new();
    for _ in 0..3 {
        tokens.push(home.sign_in("maya", PASSWORD, NOW).await.unwrap());
    }
    let (_, theo) = home.sign_in("theo", PASSWORD, NOW).await.unwrap();
    let open = |tokens: &[(Session, Token)]| {
        tokens.iter().map(|(_, token)| home.open(token, NOW).is_some()).collect::<Vec<_>>()
    };
    home.accounts.end(&tokens[0].0.id).unwrap();
    assert_eq!(open(&tokens), [false, true, true]);
    home.accounts.end_others(&maya.id, &tokens[1].0.id).unwrap();
    assert_eq!(open(&tokens), [false, true, false]);
    home.accounts.end_all(&maya.id).unwrap();
    assert_eq!(open(&tokens), [false, false, false]);
    assert!(home.open(&theo, NOW).is_some(), "another person's session stays open");
}

#[tokio::test]
async fn the_only_admin_cannot_be_removed_or_made_a_viewer() {
    let home = Home::new();
    let maya = home.add("maya", Role::Admin, NOW).await;
    assert_eq!(usage(home.accounts.remove(&maya.id, NOW)), ONLY_ADMIN);
    assert_eq!(usage(home.accounts.set_role(&maya.id, Role::Viewer, NOW)), ONLY_ADMIN);
    let theo = home.add("theo", Role::Viewer, NOW).await;
    home.accounts.set_role(&theo.id, Role::Admin, NOW).unwrap();
    home.accounts.set_role(&maya.id, Role::Viewer, NOW).unwrap();
    assert_eq!(usage(home.accounts.remove(&theo.id, NOW)), ONLY_ADMIN);
    home.accounts.remove(&maya.id, NOW).unwrap();
    assert_eq!(home.accounts.find("maya").unwrap(), None);
    assert_eq!(home.accounts.remove(&maya.id, NOW).unwrap_err().code, ErrorCode::NotFound);
}

#[tokio::test]
async fn the_oldest_admin_is_chosen_by_role_not_by_who_came_first() {
    let home = Home::new();
    assert_eq!(home.accounts.oldest_admin().unwrap(), None);
    home.add("theo", Role::Viewer, NOW).await;
    let maya = home.add("maya", Role::Admin, NOW + 1).await;
    let ines = home.add("ines", Role::Admin, NOW + 2).await;
    assert_eq!(home.accounts.oldest_admin().unwrap(), Some(maya.id.clone()));
    home.accounts.remove(&maya.id, NOW).unwrap();
    assert_eq!(home.accounts.oldest_admin().unwrap(), Some(ines.id));
}

#[tokio::test]
async fn making_an_admin_gives_the_downloads_no_one_has_to_the_oldest_admin() {
    let home = Home::new();
    home.job("j1", None);
    home.add("ada", Role::Admin, NOW).await;
    home.job("j2", None);
    home.add("bo", Role::Viewer, NOW + 1).await;
    assert_eq!(home.players(), ["j1 ada started"], "a viewer is given nothing");
    home.add("cy", Role::Admin, NOW + 2).await;
    assert_eq!(home.players(), ["j1 ada started", "j2 ada started"]);
}

#[tokio::test]
async fn making_a_viewer_an_admin_gives_the_downloads_no_one_has_to_the_oldest_admin() {
    let home = Home::new();
    let bo = home.add("bo", Role::Viewer, NOW).await;
    home.job("j1", None);
    home.job("j2", Some("tab"));
    home.accounts.set_role(&bo.id, Role::Admin, NOW).unwrap();
    assert_eq!(home.players(), ["j1 bo started"], "an incognito download stays no one's");
}

#[tokio::test]
async fn removing_someone_gives_the_downloads_they_started_to_the_oldest_admin() {
    let home = Home::new();
    let ada = home.add("ada", Role::Admin, NOW).await;
    let bo = home.add("bo", Role::Viewer, NOW).await;
    let cy = home.add("cy", Role::Viewer, NOW).await;
    let sql = home.sql();
    let played = |job: &str, user: &User, first: bool| {
        sql.execute("INSERT INTO job_users VALUES (?1, ?2, ?3, 0)", params![job, user.id, first]).unwrap();
    };
    home.job("j1", None);
    played("j1", &bo, true);
    played("j1", &cy, false);
    home.job("j2", None);
    played("j2", &bo, true);
    played("j2", &ada, false);
    home.job("j3", Some("tab"));
    played("j3", &bo, true);
    sql.execute("INSERT INTO watched VALUES (?1, 'tt0063350', 'tt0063350', 1, NULL, NULL, 0)", [&bo.id]).unwrap();
    let (_, token) = home.sign_in("bo", PASSWORD, NOW).await.unwrap();

    home.accounts.remove(&bo.id, NOW).unwrap();
    assert_eq!(home.players(), ["j1 ada started", "j1 cy", "j2 ada started"]);
    assert_eq!(home.open(&token, NOW), None);
    let left: i64 = sql.query_row("SELECT count(*) FROM watched", [], |r| r.get(0)).unwrap();
    let jobs: i64 = sql.query_row("SELECT count(*) FROM jobs", [], |r| r.get(0)).unwrap();
    assert_eq!((left, jobs), (0, 3), "their history goes and every download stays");
}

#[tokio::test]
async fn screens_name_each_persons_open_sessions_once() {
    let home = Home::new();
    let maya = home.add("maya", Role::Admin, NOW - DAY).await;
    let lg = "mozilla/5.0 (web0s; linux/smarttv) applewebkit/537.36 (khtml, like gecko) chrome/87.0 safari/537.36";
    home.accounts.sign_in("maya", PASSWORD, false, Some(lg), LAPTOP, NOW - 13 * HOUR).await.unwrap();
    let firefox = "mozilla/5.0 (x11; linux x86_64; rv:133.0) gecko/20100101 firefox/133.0";
    for agent in [firefox, firefox, "curl/8.5.0"] {
        home.accounts.sign_in("maya", PASSWORD, false, Some(agent), PHONE, NOW).await.unwrap();
    }
    let screens = home.accounts.screens(NOW).unwrap();
    assert_eq!(screens[&maya.id].iter().collect::<Vec<_>>(), ["Firefox on Linux"], "the TV's session is closed");
}
