//! Signing in: the page a stranger gets, and the routes that start, change and end a session.

use std::io;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use torrential_core::metrics::{self, AuthEvent};
use torrential_core::time::now;
use torrential_core::{Error, ErrorCode};

use super::super::accounts::turnstile::{CLOUDFLARE, Checker};
use super::super::accounts::{Refused, Role, Session, UserId};
use super::super::ctx::Ctx;
use super::super::gate::{Asker, Token};
use super::super::http::{Connection, Method, Peer, Request, split_host};
use super::preview::{self, PREVIEW_HEADERS, unfurler};
use super::{ErrorBody, allow_image, branded, branding_image, html, image_source, status, value};
use crate::config::{Appearance, Image};
use crate::log::log;

/// The sign-in page.
pub const LOGIN: &str = "/login";
pub const LOGIN_API: &str = "/api/login";
/// The picture file behind the sign-in page, which a browser loads before it signs in.
const BACKGROUND: &str = "/login/background";
/// The favicon file of the sign-in page, which a browser loads before it signs in.
const FAVICON: &str = "/login/favicon";
/// The cookie that holds a session's token over plain HTTP.
pub const SESSION: &str = "torrential_session";
/// The same over HTTPS. Browsers take a `__Host-` cookie only from this host over HTTPS, so no
/// other site under the same domain can plant one.
pub const SECURE_SESSION: &str = "__Host-torrential_session";
/// The pairing page before accounts, which old bookmarks and home-screen icons still open.
pub const PAIR: &str = "/pair";
/// The cookie a phone or TV paired before accounts still holds.
pub const PAIRED: &str = "torrential_device";
const PAGE: &str = include_str!("login.html");
/// Browsers keep a cookie at most 400 days.
const REMEMBER_SECS: u32 = 400 * 86_400;
const MOST: usize = 8 * 1024;
const PAGE_HEADERS: &str = "Cache-Control: no-store\r\n\
    Content-Security-Policy: default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; \
    connect-src 'self'; img-src data:; base-uri 'none'; form-action 'self'; frame-ancestors 'none'\r\n\
    Referrer-Policy: no-referrer\r\n";
/// The sign-in page with a picture behind it: darkened toward the page's colour, with the form on
/// a card. A browser with no `backdrop-filter` gets a solid card.
const BACKDROP: &str = r#"
  body { background-color: #14120f; background-image: linear-gradient(rgba(20, 18, 15, 0.6), rgba(20, 18, 15, 0.85)), url(PICTURE); background-position: center; background-size: cover; background-repeat: no-repeat; }
  main { background: rgba(29, 26, 22, 0.94); border: 1px solid #3b3730; border-radius: 16px; padding: 24px; box-sizing: border-box; box-shadow: 0 24px 64px rgba(0, 0, 0, 0.5); }
  @media (min-width: 480px) { main { padding: 32px; } }
  @supports ((-webkit-backdrop-filter: blur(1px)) or (backdrop-filter: blur(1px))) {
    main { background: rgba(29, 26, 22, 0.72); -webkit-backdrop-filter: blur(16px); backdrop-filter: blur(16px); }
  }"#;

/// How the sign-in page opens.
#[derive(Clone, Copy)]
enum Mode {
    SignIn,
    /// It holds the cookie of a phone or TV paired before accounts.
    Expired,
    /// No one has an account yet, and the page is open on the computer running torrential.
    Setup,
    /// No one has an account yet, and the page is open elsewhere.
    NotSetUp,
    /// No one has an account yet on a server, which may have no browser of its own.
    ServerNotSetUp,
}

impl Mode {
    /// The page's `data-mode`, title, and lead.
    fn words(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::SignIn => ("sign-in", "torrential", "Sign in to watch on this device."),
            Self::Expired => {
                ("sign-in", "torrential", "Pairing is gone. Sign in with the username and password the admin gave you.")
            }
            Self::Setup => ("setup", "Set up torrential", "Choose the username and password of the admin account."),
            Self::NotSetUp => {
                ("closed", "torrential", "This server is not set up yet. Open torrential on the computer running it.")
            }
            Self::ServerNotSetUp => (
                "closed",
                "torrential",
                "This server is not set up yet. Make the admin account on it with \
                 <code>torrential users add &lt;name&gt; --admin</code>.",
            ),
        }
    }
}

/// What a browser that is not signed in may reach: the sign-in page, and the requests that sign
/// in and set torrential up.
pub async fn stranger(conn: &mut Connection<'_>, request: &Request, expired: bool) -> io::Result<bool> {
    match (request.method, request.path.as_str()) {
        (Method::Post, LOGIN_API) => login(conn, request).await,
        (Method::Post, "/api/setup") => setup(conn, request).await,
        (Method::Get | Method::Head, BACKGROUND) => {
            let ctx = conn.ctx;
            branding_image(conn, request, &ctx.branding.background).await
        }
        (Method::Get | Method::Head, FAVICON) => {
            let ctx = conn.ctx;
            branding_image(conn, request, &ctx.branding.favicon).await
        }
        (_, path) if path.starts_with("/api/") => {
            let error = Error::new(ErrorCode::NotSignedIn, "this browser is not signed in to torrential")
                .with_hint(format!("open {LOGIN} and sign in"));
            metrics::auth_event(AuthEvent::NotSignedIn);
            super::record_api_error(request, error.code);
            conn.json("401 Unauthorized", &ErrorBody { error: &error }, request).await
        }
        (Method::Get | Method::Head, LOGIN) => {
            let mode = match conn.ctx.accounts.any() {
                Ok(true) if expired => Mode::Expired,
                Ok(true) => Mode::SignIn,
                Ok(false) if conn.peer == Peer::Loopback => Mode::Setup,
                Ok(false) if conn.ctx.gate.addressing().exposure.server => Mode::ServerNotSetUp,
                Ok(false) => Mode::NotSetUp,
                Err(error) => return failed(conn, request, &error).await,
            };
            let (mode, title, lead) = mode.words();
            let widget = checker(conn).filter(|_| mode == "sign-in").map(|c| (c.site_key(), c.appearance()));
            let site_key = widget.map(|(site_key, _)| site_key);
            let branding = &conn.ctx.branding;
            let title =
                branding.name.as_deref().map_or(title.to_string(), |name| title.replace("torrential", &html(name)));
            let page = PAGE.replace("{{mode}}", mode).replace("{{title}}", &title).replace("{{lead}}", lead);
            let page = checked(page, widget);
            let headers = match site_key {
                Some(_) => PAGE_HEADERS
                    .replace("script-src 'unsafe-inline'", &format!("script-src 'unsafe-inline' {CLOUDFLARE}"))
                    .replace("connect-src 'self'", &format!("connect-src 'self' {CLOUDFLARE}; frame-src {CLOUDFLARE}")),
                None => PAGE_HEADERS.to_string(),
            };
            let (page, headers) = backdrop(page, headers, branding.background.as_ref());
            let (page, headers) = branded(&page, &headers, branding, FAVICON);
            conn.send("200 OK", "text/html; charset=utf-8", &headers, page.as_bytes(), request).await
        }
        (Method::Get | Method::Head, path) => {
            if unfurler(request.agent.as_deref())
                && let Some(page) = preview::page(conn.ctx, request).await
            {
                return conn
                    .send("200 OK", "text/html; charset=utf-8", PREVIEW_HEADERS, page.as_bytes(), request)
                    .await;
            }
            let asked = if request.query.is_empty() { path.to_string() } else { format!("{path}?{}", request.query) };
            let location = if asked == "/" || path == PAIR {
                LOGIN.to_string()
            } else {
                format!("{LOGIN}?next={}", url::form_urlencoded::byte_serialize(asked.as_bytes()).collect::<String>())
            };
            let headers = format!("Location: {location}\r\nCache-Control: no-store\r\n");
            conn.send("303 See Other", "text/plain; charset=utf-8", &headers, b"", request).await
        }
        (Method::Post | Method::Put | Method::Delete, _) => {
            conn.send("405 Method Not Allowed", "text/plain; charset=utf-8", "", b"", request).await
        }
    }
}

/// The body of `POST /api/login` and `POST /api/setup`.
#[derive(Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(super) struct SignIn {
    username: String,
    password: String,
    /// "Keep me signed in on this device": the cookie lasts 400 days, and the session does not
    /// end after 12 hours idle.
    #[serde(default)]
    remember: bool,
    /// The Cloudflare Turnstile token, which a sign-in from the network needs when the engine has
    /// Turnstile keys.
    #[serde(default)]
    #[cfg_attr(test, ts(optional))]
    turnstile: Option<String>,
}

/// `GET /api/me`, and what signing in answers.
#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(super) struct Me<'a> {
    user: User<'a>,
    features: Features,
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(super) struct Features {
    cast: bool,
    /// Seconds a play goes on trying sources.
    play_wait: f64,
    /// Seconds a video may freeze in all before the player looks for another source.
    freeze_wait: f64,
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(super) struct User<'a> {
    #[cfg_attr(test, ts(type = "string"))]
    id: &'a UserId,
    name: &'a str,
    role: Role,
    /// An admin set the password, so the person chooses their own before anything else.
    must_change: bool,
    /// Their place in the order people were added, from 0, which picks their colour.
    color: usize,
}

impl<'a> Me<'a> {
    fn of(ctx: &Ctx, session: &'a Session) -> Result<Self, Error> {
        let users = ctx.accounts.users(now())?;
        let color = users.iter().position(|(user, _)| user.id == session.user).unwrap_or_default();
        let Session { user: id, name, role, must_change, .. } = session;
        Ok(Self {
            user: User { id, name, role: *role, must_change: *must_change, color },
            features: Features {
                cast: ctx.casts.enabled(),
                play_wait: ctx.titles.timing.budget.as_secs_f64(),
                freeze_wait: ctx.titles.timing.freeze.as_secs_f64(),
            },
        })
    }
}

/// The body of `POST /api/password`.
#[derive(Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(super) struct NewPassword {
    current: String,
    new: String,
}

pub async fn login(conn: &mut Connection<'_>, request: &Request) -> io::Result<bool> {
    let SignIn { username, password, remember, turnstile } = match read(request) {
        Ok(body) => body,
        Err(error) => return failed(conn, request, &error).await,
    };
    let (agent, from) = (request.agent.as_deref(), conn.peer.ip());
    let host = request.host().map_or("", |host| split_host(host).0);
    if let Some(checker) = checker(conn)
        && let Err(error) = checker.check(turnstile.as_deref().unwrap_or_default(), from, host).await
    {
        return failed(conn, request, &error).await;
    }
    match conn.ctx.accounts.sign_in(&username, &password, remember, agent, from, now()).await {
        Ok((session, token)) => signed_in(conn, request, &session, &token).await,
        Err(refused) => {
            let (code, error) = refusal(refused);
            super::record_api_error(request, error.code);
            conn.json(code, &ErrorBody { error: &error }, request).await
        }
    }
}

/// Makes the first account, an admin, from the computer running torrential, and signs it in.
async fn setup(conn: &mut Connection<'_>, request: &Request) -> io::Result<bool> {
    if conn.peer != Peer::Loopback {
        let error = Error::new(ErrorCode::LocalOnly, "only the computer running torrential can set it up")
            .with_hint("open torrential on that computer");
        return failed(conn, request, &error).await;
    }
    let SignIn { username, password, remember, .. } = match read(request) {
        Ok(body) => body,
        Err(error) => return failed(conn, request, &error).await,
    };
    let ctx = conn.ctx;
    let user = match ctx.accounts.add_first(&username, &password, now()).await {
        Ok(user) => user,
        Err(error) => return failed(conn, request, &error).await,
    };
    metrics::auth_event(AuthEvent::Setup);
    log(&format!("{username:?} set up torrential as its admin"));
    ctx.gate.set_up();
    match ctx.accounts.start(&user, remember, request.agent.as_deref(), conn.peer.ip(), now()) {
        Ok((session, token)) => signed_in(conn, request, &session, &token).await,
        Err(error) => failed(conn, request, &error).await,
    }
}

/// Answers a new session with its person and its cookie, and drops the cookie of the device this
/// browser was before accounts.
async fn signed_in(conn: &mut Connection<'_>, request: &Request, session: &Session, token: &Token) -> io::Result<bool> {
    let me = match Me::of(conn.ctx, session) {
        Ok(me) => me,
        Err(error) => return failed(conn, request, &error).await,
    };
    let body = serde_json::to_vec(&me).map_err(io::Error::other)?;
    let age = session.remember.then_some(REMEMBER_SECS);
    let mut headers = format!("Cache-Control: no-store\r\n{}", cookie(conn, request, &token.hex(), age));
    if request.paired {
        headers.push_str(&format!("Set-Cookie: {PAIRED}=; Path=/; Max-Age=0\r\n"));
    }
    conn.send("200 OK", "application/json", &headers, &body, request).await
}

/// `POST /api/logout`: ends this session and clears its cookie.
pub async fn logout(conn: &mut Connection<'_>, request: &Request, asker: &Asker) -> io::Result<bool> {
    if let Asker::Signed(session) = asker
        && let Err(error) = conn.ctx.accounts.end(&session.id)
    {
        return failed(conn, request, &error).await;
    }
    metrics::auth_event(AuthEvent::Logout);
    let headers = format!("Cache-Control: no-store\r\n{}", cookie(conn, request, "", Some(0)));
    conn.send("200 OK", "application/json", &headers, b"{}", request).await
}

/// `POST /api/password`: changes the password of the person signed in, and ends their other
/// sessions.
pub async fn password(conn: &mut Connection<'_>, request: &Request, asker: &Asker) -> io::Result<bool> {
    let Asker::Signed(session) = asker else {
        return failed(conn, request, &no_account()).await;
    };
    let NewPassword { current, new } = match read(request) {
        Ok(body) => body,
        Err(error) => return failed(conn, request, &error).await,
    };
    let (code, error) = match conn.ctx.accounts.change_password(session, &current, &new, conn.peer.ip(), now()).await {
        Ok(()) => {
            metrics::auth_event(AuthEvent::PasswordChanged);
            return conn.json("200 OK", &serde_json::json!({}), request).await;
        }
        Err(Refused::BadLogin) => {
            ("400 Bad Request", Error::new(ErrorCode::Usage, "That is not your current password, so try again."))
        }
        Err(refused) => refusal(refused),
    };
    super::record_api_error(request, error.code);
    conn.json(code, &ErrorBody { error: &error }, request).await
}

/// `POST /api/password/keep`: keeps the password the admin set, so the web app stops asking for a
/// new one.
pub async fn keep_password(conn: &mut Connection<'_>, request: &Request, asker: &Asker) -> io::Result<bool> {
    let Asker::Signed(session) = asker else {
        return failed(conn, request, &no_account()).await;
    };
    match conn.ctx.accounts.keep_password(&session.user) {
        Ok(()) => conn.json("200 OK", &serde_json::json!({}), request).await,
        Err(error) => failed(conn, request, &error).await,
    }
}

/// `GET /api/me`.
pub fn me(ctx: &Ctx, asker: &Asker) -> Result<Value, Error> {
    match asker {
        Asker::Signed(session) => value(Me::of(ctx, session)?),
        _ => Err(no_account()),
    }
}

/// What checks a sign-in on `conn` with Turnstile. Sign-ins from this computer skip it, so they
/// work with no internet.
fn checker<'a>(conn: &Connection<'a>) -> Option<&'a Checker> {
    conn.ctx.turnstile.as_ref().filter(|_| conn.peer != Peer::Loopback)
}

/// Fills the Turnstile marks of the sign-in page: with a site key, the widget above Sign in,
/// which stays disabled until the widget gives a token, and with none, nothing.
fn checked(page: String, widget: Option<(&str, Appearance)>) -> String {
    let (site_key, appearance) = widget.unzip();
    let appearance = appearance.unwrap_or_default();
    // No gap in the form while the widget stays hidden.
    let hidden =
        if appearance == Appearance::InteractionOnly { "\n  widget.style.display = \"contents\";" } else { "" };
    let script = format!("<script src=\"{CLOUDFLARE}/turnstile/v0/api.js?render=explicit\"></script>\n");
    let render = format!(
        r#"
  var token = "";
  var widget = document.createElement("div");{hidden}
  form.insertBefore(widget, go);
  go.disabled = true;
  turnstile.render(widget, {{
    sitekey: {site_key},
    theme: "dark",
    action: "login",
    appearance: "{appearance}",
    callback: function (given) {{
      token = given;
      go.disabled = false;
    }},
    "expired-callback": function () {{
      token = "";
      go.disabled = true;
    }},
  }});"#,
        site_key = serde_json::Value::from(site_key.unwrap_or_default()),
        appearance = appearance.as_str(),
    );
    let reset = r#"
      token = "";
      go.disabled = true;
      turnstile.reset(widget);"#;
    let parts = [
        ("{{turnstile}}", script.as_str()),
        ("{{render}}", &render),
        ("{{reset}}", reset),
        ("{{token}}", ", turnstile: token"),
    ];
    parts.into_iter().fold(page, |page, (mark, part)| page.replace(mark, if site_key.is_some() { part } else { "" }))
}

/// The page and its headers with `background` behind the form, or as they are with none.
fn backdrop(page: String, headers: String, background: Option<&Image>) -> (String, String) {
    let Some(background) = background else { return (page.replace("{{backdrop}}", ""), headers) };
    let url = match background {
        Image::File(_) => BACKGROUND,
        Image::Url(url) => url.as_str(),
    };
    let page = page.replace("{{backdrop}}", &BACKDROP.replace("PICTURE", &css_string(url)));
    // A data: URL has no origin, and `img-src data:` already lets it in.
    let headers = match image_source(background) {
        Some(source) => allow_image(&headers, &source),
        None => headers,
    };
    (page, headers)
}

/// `text` as a quoted CSS string, which cannot end itself or the page's `<style>`.
fn css_string(text: &str) -> String {
    let mut quoted = String::from("\"");
    for c in text.chars() {
        match c {
            c if matches!(c, '"' | '\\' | '<' | '>') || c.is_control() => {
                quoted.push_str(&format!("\\{:x} ", u32::from(c)));
            }
            c => quoted.push(c),
        }
    }
    quoted.push('"');
    quoted
}

fn no_account() -> Error {
    Error::new(ErrorCode::Usage, "only a browser signed in to an account has one")
}

/// The body of an auth request, which is small.
pub(super) fn read<T: DeserializeOwned>(request: &Request) -> Result<T, Error> {
    if request.body.len() > MOST {
        return Err(Error::new(ErrorCode::TooLarge, "the request body is over 8 KiB"));
    }
    super::body(request)
}

fn refusal(refused: Refused) -> (&'static str, Error) {
    let error = |message: String| Error::new(ErrorCode::BadLogin, message);
    match refused {
        Refused::TooManyTries | Refused::Wait(_) => ("429 Too Many Requests", error(refused.to_string())),
        Refused::BadLogin => ("401 Unauthorized", error(refused.to_string())),
        Refused::Failed(error) => (status(error.code), error),
    }
}

async fn failed(conn: &mut Connection<'_>, request: &Request, error: &Error) -> io::Result<bool> {
    super::record_api_error(request, error.code);
    conn.json(status(error.code), &ErrorBody { error }, request).await
}

/// The header that sets the session cookie to `value`, which only requests to this engine carry,
/// and only over HTTPS when the browser reached it at the HTTPS public address. Without `max_age`
/// the browser drops it when it closes.
fn cookie(conn: &Connection<'_>, request: &Request, value: &str, max_age: Option<u32>) -> String {
    let secure = conn.ctx.gate.addressing().exposure.secure(request.host());
    let (name, flag) = if secure { (SECURE_SESSION, "; Secure") } else { (SESSION, "") };
    let age = max_age.map(|secs| format!("; Max-Age={secs}")).unwrap_or_default();
    format!("Set-Cookie: {name}={value}; Path=/{age}; HttpOnly; SameSite=Strict{flag}\r\n")
}
