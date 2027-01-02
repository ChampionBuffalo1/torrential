//! The web app's API: `/api/*` on the engine's HTTP server. web/src/api.ts is the same contract
//! from the browser's side.
//!
//! A route that starts work or changes anything takes a JSON POST. Any website can make a browser
//! send a GET here, and an old browser does not say which, but a JSON POST from another website
//! waits for a preflight the engine never grants.

pub mod accounts;
mod activity;
mod alerts;
pub mod assets;
mod cast;
mod explore;
mod live;
pub(super) mod online;
pub mod play;
mod playing;
mod plays;
mod preview;
pub mod report;
mod segments;
mod sessions;
mod storage;
mod sync;
pub(super) mod titles;
mod users;
pub mod watch;
mod watch_time;
mod watching;
#[cfg(test)]
mod wire;

use std::future::Future;
use std::io;
use std::sync::{Arc, Mutex};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use torrential_core::metrics;
use torrential_core::protocol::Change;
use torrential_core::{
    Category, Error, ErrorCode, Job, Profile, Release, SearchQuery, SearchResult, Target, TorrentId,
};

use super::accounts::{Role, UserId};
use super::book::Hidden;
use super::ctx::Ctx;
use super::downloads::{self, Answer, Searching};
use super::gate::Asker;
use super::http::{Connection, Method, Request};
use super::media::{self, Kept, Made};
use super::owner::Command;
use super::owner::deleter::Disposal;
use super::search_port::Progress;
use super::segment_port::{Cached, SegmentPort};
use super::subtitle_port::SubtitlePort;
use crate::config::{Branding, Image};
use crate::ffmpeg::fetch::{Fetching, Stage};
use torrential_core::protocol::METADATA_WAIT;

const NDJSON: &str = "application/x-ndjson";
const VTT: &str = "text/vtt; charset=utf-8";
/// Converted subtitles kept in memory. One film's is some tens of kilobytes.
const SUBTITLES_KEPT: usize = 64;
/// Files whose online subtitles are kept. Each is a short list.
const FOUND_KEPT: usize = 64;
const SEARCH_LIMIT: u16 = 50;
const MOST_RESULTS: u16 = 200;
/// The routes only an admin may use, besides every `admin/` one.
const ADMIN_ROUTES: [&str; 5] = ["get", "storage", "pause", "resume", "remove"];

/// What the API reads from outside the engine, and what it remembers between requests.
pub struct State {
    pub subtitles: Arc<dyn SubtitlePort>,
    pub segments: Cached,
    /// What the online sources have for each file asked about, with where each subtitle is.
    found: Mutex<Kept<(TorrentId, u32), Arc<online::Searched>>>,
    /// Online subtitles as WebVTT, by file and subtitle ID.
    converted: Mutex<Kept<(TorrentId, u32, String), Made>>,
    /// How many lines each play's player wrote to the log lately.
    pub reports: report::Reports,
}

impl State {
    pub fn new(subtitles: Arc<dyn SubtitlePort>, segments: Arc<dyn SegmentPort>) -> Self {
        Self {
            subtitles,
            segments: Cached::new(segments),
            found: Mutex::new(Kept::new(FOUND_KEPT)),
            converted: Mutex::new(Kept::new(SUBTITLES_KEPT)),
            reports: report::Reports::default(),
        }
    }
}

/// Answers the request for `/api/{route}` from a signed-in browser or this user's torrential.
pub async fn answer(conn: &mut Connection<'_>, request: &Request, route: &str, asker: &Asker) -> io::Result<bool> {
    if let Asker::Signed(session) = asker
        && session.must_change
        && !matches!(route, "me" | "password" | "password/keep" | "logout" | "branding")
        && !route.starts_with("branding/")
    {
        let error = Error::new(ErrorCode::Usage, "choose your own password first")
            .with_hint("the admin set this one, so the web app asks for a new one");
        return fail(conn, request, &error).await;
    }
    if (ADMIN_ROUTES.contains(&route) || route.starts_with("admin/"))
        && let Err(error) = admin_only(asker)
    {
        return fail(conn, request, &error).await;
    }
    match (request.method, route) {
        (Method::Post, "search") => return search(conn, request).await,
        (Method::Get, "events") => return watch::events(conn, request, sees(asker)).await,
        (Method::Get, stream) if stream.starts_with("stream/") => {
            return watch::hls(conn, request, &stream["stream/".len()..]).await;
        }
        (Method::Get, "subtitles") => return watch::subtitles(conn, request).await,
        (Method::Post, "player/report") => return report::report(conn, request).await,
        (Method::Get, "title/sources") => return titles::sources(conn, request, asker).await,
        (Method::Post, "title/play") => return titles::play(conn, request, asker).await,
        (Method::Get, "title/art") => return titles::art(conn, request).await,
        (Method::Post, "ffmpeg") => return ffmpeg(conn, request).await,
        (Method::Post, "logout") => return accounts::logout(conn, request, asker).await,
        (Method::Post, "password") => return accounts::password(conn, request, asker).await,
        (Method::Post, "password/keep") => return accounts::keep_password(conn, request, asker).await,
        _ => {}
    }
    let ctx = conn.ctx;
    match (request.method, route) {
        (Method::Get, "subtitles/online/fetch") => return whole(conn, request, VTT, online::vtt(ctx, request)).await,
        (Method::Get, "thumbnail") => return whole(conn, request, "image/jpeg", thumbnail(ctx, request)).await,
        (Method::Get, "branding/favicon") => return branding_image(conn, request, &ctx.branding.favicon).await,
        (Method::Get, "branding/icon") => return branding_image(conn, request, &ctx.branding.icon).await,
        _ => {}
    }
    // A browser that leaves, or stops a request, closes the connection. The work stops with it.
    let reply = tokio::select! {
        reply = respond(ctx, request, route, asker) => reply,
        gone = conn.gone() => return Err(gone),
    };
    match reply {
        Ok(body) => conn.json("200 OK", &body, request).await,
        Err(error) => fail(conn, request, &told(viewer(asker), error)).await,
    }
}

async fn respond(ctx: &Ctx, request: &Request, route: &str, asker: &Asker) -> Result<Value, Error> {
    if matches!(route, "tvs" | "cast" | "cast/switch" | "cast/control") && !ctx.casts.enabled() {
        return Err(super::cast::disabled());
    }
    let owner = &ctx.owner;
    match (request.method, route) {
        (Method::Get, "me") => accounts::me(ctx, asker),
        (Method::Get, "admin/users") => users::list(ctx).await,
        (Method::Post, "admin/users/add") => users::add(ctx, accounts::read(request)?).await,
        (Method::Post, "admin/users/remove") => users::remove(ctx, body(request)?).await,
        (Method::Post, "admin/users/password") => users::password(ctx, accounts::read(request)?).await,
        (Method::Post, "admin/users/role") => users::role(ctx, body(request)?).await,
        (Method::Post, "admin/users/rename") => users::rename(ctx, body(request)?).await,
        (Method::Post, "admin/users/sign-out") => users::sign_out(ctx, body(request)?, asker),
        (Method::Get, "admin/sessions") => sessions::list(ctx, request, asker),
        (Method::Post, "admin/sessions/end") => sessions::end(ctx, body(request)?, asker),
        (Method::Get, "admin/watch-time") => watch_time::report(ctx, request).await,
        (Method::Get, "admin/activity") => activity::activity(ctx, request).await,
        (Method::Get, "admin/live") => live::live(ctx).await,
        (Method::Get, "admin/plays") => plays::plays(ctx, request).await,
        (Method::Post, "admin/plays/delete") => plays::delete(ctx, body(request)?).await,
        (Method::Get, "admin/watching") => watching::report(ctx, request).await,
        (Method::Get, "admin/alerts") => alerts::alerts(ctx),
        (Method::Post, "admin/alerts/dismiss") => alerts::dismiss(ctx, body(request)?),
        (Method::Post, "playing") => playing::beat(ctx, body(request)?, &person(ctx, asker)?, request.agent.as_deref()),
        (Method::Get, "storage") => storage::storage(ctx).await,
        (Method::Get, "tvs") => value(ctx.casts.list()?),
        (Method::Post, "tvs") => cast::search(ctx, body(request)?).await,
        (Method::Post, "cast") => cast::start(ctx, body(request)?, person(ctx, asker)?).await,
        (Method::Post, "cast/switch") => cast::switch(ctx, body(request)?).await,
        (Method::Post, "cast/control") => cast::control(ctx, body(request)?).await,
        (Method::Post, "play") => value(play::play(ctx, body(request)?, &person(ctx, asker)?).await?),
        (Method::Get, "titles") => titles::search(ctx, request).await,
        (Method::Get, "titles/by") => titles::by_person(ctx, request).await,
        (Method::Get, "title") => titles::page(ctx, request, &person(ctx, asker)?).await,
        (Method::Post, "watched") => titles::watched(ctx, body(request)?, &person(ctx, asker)?).await,
        (Method::Post, "played") => titles::played(ctx, body(request)?, &person(ctx, asker)?),
        (Method::Post, "watched/forget") => titles::forget(ctx, body(request)?, &person(ctx, asker)?).await,
        (Method::Post, "library") => titles::library(ctx, body(request)?, person(ctx, asker)?).await,
        (Method::Get, "home") => titles::home(ctx, &person(ctx, asker)?).await,
        (Method::Get, "home/trending") => explore::trending(ctx).await,
        (Method::Get, "explore") => explore::browse(ctx, request).await,
        (Method::Get, "explore/options") => explore::options(ctx),
        (Method::Post, "history/clear") => {
            ctx.titles.shelf.clear(&person(ctx, asker)?)?;
            Ok(serde_json::json!({}))
        }
        (Method::Get, "branding") => value(BrandingReply::of(&ctx.branding)),
        (Method::Get, "version") => value(VersionReply { version: &ctx.version, notice: ctx.news.line() }),
        (Method::Get, "media") => {
            let (id, file) = file_of(request)?;
            let media = match request.param("ends") {
                Some(_) => media::probe_ends(ctx, id, file).await?,
                None => media::probe(ctx, id, file).await?,
            };
            value(&*media)
        }
        (Method::Get, "subtitles/sync") => sync::find(ctx, request).await,
        (Method::Get, "subtitles/sync/better") => sync::better(ctx, request).await,
        (Method::Post, "subtitles/sync/corrected") => sync::corrected(body(request)?),
        (Method::Get, "subtitles/online") => {
            let (id, file) = file_of(request)?;
            online::list(ctx, id, file).await
        }
        (Method::Get, "segments") => segments::find(ctx, request).await,
        (Method::Get, "pieces") => {
            let (id, file) = file_of(request)?;
            let (pieces, verified) = downloads::pieces(ctx, id, file).await?;
            value(Pieces { pieces, verified })
        }
        (Method::Get, "jobs") => {
            let mut jobs = owner.ask(|reply| Command::Status { refs: Vec::new(), reply }).await?;
            if let Some((user, everyone)) = sees(asker) {
                let seen = ctx.titles.shelf.jobs(user, everyone)?;
                jobs.retain(|job| seen.contains(&job.id));
            }
            value(Jobs { jobs })
        }
        (Method::Post, "files") => {
            let Ref { reference } = body(request)?;
            value(downloads::files(ctx, target(&reference)?, METADATA_WAIT).await?)
        }
        (Method::Post, "get") => {
            let Get { reference, unlisted, incognito } = body(request)?;
            let (hidden, user) = (Hidden::new(unlisted, incognito), person(ctx, asker)?);
            let job = downloads::start_unwatched(ctx, target(&reference)?, hidden).await?;
            ctx.titles.shelf.join(&user, job.id, torrential_core::time::now())?;
            value(Got { job })
        }
        (Method::Post, "incognito/end") => {
            let Session { session } = body(request)?;
            let changes = owner.ask(|reply| Command::EndIncognito { session, reply }).await?;
            value(Changes { changes })
        }
        (Method::Post, "pause" | "resume" | "remove") => {
            let Refs { refs, delete } = body(request)?;
            if refs.is_empty() {
                return Err(Error::new(ErrorCode::Usage, "refs names no download"));
            }
            let changes = match route {
                "pause" => downloads::pause(ctx, refs).await?,
                "resume" => downloads::resume(ctx, refs, false).await?,
                // The web app's Remove deletes for good, even in a folder the person chose.
                _ => downloads::remove(ctx, refs, if delete { Disposal::Delete } else { Disposal::Keep }).await?,
            };
            value(Changes { changes })
        }
        _ => Err(Error::new(ErrorCode::NotFound, format!("the engine has no {} /api/{route}", method(request)))),
    }
}

/// Whose history and library a request reads and changes: the person signed in, and for this
/// user's torrential the oldest admin.
fn person(ctx: &Ctx, asker: &Asker) -> Result<UserId, Error> {
    match asker {
        Asker::Signed(session) => Ok(session.user.clone()),
        _ => ctx.accounts.oldest_admin()?.ok_or_else(|| {
            Error::new(ErrorCode::Usage, "torrential has no admin yet, so it keeps no history")
                .with_hint("set torrential up in the web app, or run torrential users add <name> --admin")
        }),
    }
}

/// Whose downloads `asker` sees: a viewer those they played, an admin also every download no one
/// plays in incognito, and this user's torrential every download.
fn sees(asker: &Asker) -> Option<(&UserId, bool)> {
    match asker {
        Asker::Signed(session) => Some((&session.user, session.role == Role::Admin)),
        _ => None,
    }
}

fn viewer(asker: &Asker) -> bool {
    matches!(asker, Asker::Signed(session) if session.role == Role::Viewer)
}

fn admin_only(asker: &Asker) -> Result<(), Error> {
    if !viewer(asker) {
        return Ok(());
    }
    Err(Error::new(ErrorCode::AdminOnly, "only an admin can do this").with_hint("ask the admin of this server"))
}

/// `error` as a viewer reads it when `viewer`: with no figures about the server's disk.
fn told(viewer: bool, error: Error) -> Error {
    if !viewer || error.code != ErrorCode::DiskFull {
        return error;
    }
    Error::new(ErrorCode::DiskFull, "this server is out of storage, so ask the admin to free some up")
}

/// `GET /api/version`.
#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "Version"))]
struct VersionReply<'a> {
    version: &'a str,
    /// What the update board says, if anything.
    notice: Option<String>,
}

/// `GET /api/branding`.
#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "Branding"))]
struct BrandingReply<'a> {
    name: Option<&'a str>,
    favicon: Option<&'a str>,
    icon: Option<&'a str>,
}

impl<'a> BrandingReply<'a> {
    fn of(branding: &'a Branding) -> Self {
        let url = |image: &'a Option<Image>, route: &'static str| {
            image.as_ref().map(|image| match image {
                Image::Url(url) => url.as_str(),
                Image::File(_) => route,
            })
        };
        Self {
            name: branding.name.as_deref(),
            favicon: url(&branding.favicon, "/api/branding/favicon"),
            icon: url(&branding.icon, "/api/branding/icon"),
        }
    }
}

/// `page` with the name and favicon config.yaml names in place of torrential's, and its
/// Content-Security-Policy `policy` letting that favicon in. The page carries them from its first
/// byte, so the browser's history keeps them too. `file` is where the page serves a favicon file.
pub fn branded(page: &str, policy: &str, branding: &Branding, file: &str) -> (String, String) {
    let page = match &branding.name {
        Some(name) => page.replace("<title>torrential</title>", &format!("<title>{}</title>", html(name))),
        None => page.to_string(),
    };
    let Some(favicon) = &branding.favicon else { return (page, policy.to_string()) };
    let href = match favicon {
        Image::Url(url) => url.as_str(),
        Image::File(_) => file,
    };
    let page = page.replace(r#"href="data:,""#, &format!(r#"href="{}""#, html(href)));
    let policy = image_source(favicon).map_or_else(|| policy.to_string(), |source| allow_image(policy, &source));
    (page, policy)
}

/// Where a browser loads `image` from, as a Content-Security-Policy source. A data: URL needs none.
pub(super) fn image_source(image: &Image) -> Option<String> {
    match image {
        Image::File(_) => Some("'self'".to_string()),
        Image::Url(url) => {
            let origin = url::Url::parse(url).ok().map(|url| url.origin());
            origin.filter(url::Origin::is_tuple).map(|origin| origin.ascii_serialization())
        }
    }
}

/// `policy` with `source` in its `img-src`.
pub(super) fn allow_image(policy: &str, source: &str) -> String {
    let Some(start) = policy.find("img-src ") else { return policy.to_string() };
    let end = policy[start..].find(';').map_or(policy.len(), |end| start + end);
    if policy[start..end].split_whitespace().any(|allowed| allowed == source) {
        return policy.to_string();
    }
    format!("{} {source}{}", &policy[..end], &policy[end..])
}

/// `text` safe in HTML text and quoted attributes.
pub(super) fn html(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// `GET /api/branding/favicon` and `/api/branding/icon`: the image file config.yaml names.
async fn branding_image(conn: &mut Connection<'_>, request: &Request, image: &Option<Image>) -> io::Result<bool> {
    let file = match image {
        Some(Image::File(file)) => Some(file),
        _ => None,
    };
    let content_type = file.map_or("", |file| assets::content_type(&file.to_string_lossy()));
    whole(conn, request, content_type, image_file(file)).await
}

async fn image_file(file: Option<&std::path::PathBuf>) -> Result<Arc<Vec<u8>>, Error> {
    let file = file.ok_or_else(|| Error::new(ErrorCode::NotFound, "config.yaml names no file for this image"))?;
    let bytes = tokio::fs::read(file)
        .await
        .map_err(|e| Error::new(ErrorCode::NotFound, format!("cannot read {}: {e}", file.display())))?;
    Ok(Arc::new(bytes))
}

/// `GET /api/pieces`: one character a run of the file, as `downloads::pieces` writes them.
#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "FilePieces"))]
struct Pieces {
    pieces: String,
    /// Bytes of the file in pieces that passed their hash check.
    verified: u64,
}

/// `GET /api/jobs`.
#[derive(Serialize)]
struct Jobs {
    jobs: Vec<Job>,
}

/// `POST /api/pause`, `/api/resume` and `/api/remove`.
#[derive(Serialize)]
struct Changes {
    changes: Vec<Change>,
}

/// The body of `POST /api/get`.
#[derive(Deserialize)]
struct Get {
    #[serde(rename = "ref")]
    reference: String,
    /// Keeps a download this starts off the Downloads page.
    #[serde(default)]
    unlisted: bool,
    /// The incognito session that asks, whose end deletes a download this starts.
    incognito: Option<String>,
}

/// The body of `POST /api/incognito/end`.
#[derive(Deserialize)]
struct Session {
    session: String,
}

/// `POST /api/get`.
#[derive(Serialize)]
struct Got {
    job: Job,
}

/// The body of every failed request.
#[derive(Serialize)]
pub struct ErrorBody<'a> {
    pub error: &'a Error,
}

/// A line of `POST /api/search`: the results so far as each source answers or a check lands, then
/// the last.
#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "SearchMessage"))]
enum SearchLine {
    Update { result: SearchResult, pending: Vec<String> },
    Done { result: SearchResult },
    Error { error: Error },
}

/// A line of `POST /api/ffmpeg`.
#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "FfmpegMessage"))]
enum FfmpegLine {
    Progress { done: u64, size: u64 },
    Ready,
    Error { error: Error },
}

/// `GET /api/thumbnail`: a JPEG of the frame at `t` seconds.
async fn thumbnail(ctx: &Ctx, request: &Request) -> Result<Made, Error> {
    let (id, index) = file_of(request)?;
    let t = number::<f64>(request, "t")?.filter(|t| t.is_finite() && *t >= 0.0);
    let t = t.ok_or_else(|| Error::new(ErrorCode::Usage, "the request has no t parameter of zero or more seconds"))?;
    media::thumbnail::jpeg(ctx, id, index, t).await
}

#[derive(Deserialize)]
struct Refs {
    refs: Vec<String>,
    /// With `remove`, deletes the files of a download in a folder the person chose too.
    #[serde(default)]
    delete: bool,
}

#[derive(Deserialize)]
struct Ref {
    #[serde(rename = "ref")]
    reference: String,
}

fn method(request: &Request) -> &'static str {
    match request.method {
        Method::Get => "GET",
        Method::Head => "HEAD",
        Method::Post => "POST",
        Method::Put => "PUT",
        Method::Delete => "DELETE",
    }
}

fn value(body: impl serde::Serialize) -> Result<Value, Error> {
    serde_json::to_value(body).map_err(|e| Error::internal(format!("cannot write the answer as JSON: {e}")))
}

fn body<T: DeserializeOwned>(request: &Request) -> Result<T, Error> {
    serde_json::from_slice(&request.body)
        .map_err(|e| Error::new(ErrorCode::Usage, format!("the request body is not the JSON this route takes: {e}")))
}

fn required(request: &Request, name: &str) -> Result<String, Error> {
    request.param(name).ok_or_else(|| Error::new(ErrorCode::Usage, format!("the request has no {name} parameter")))
}

fn number<T: std::str::FromStr>(request: &Request, name: &str) -> Result<Option<T>, Error> {
    let invalid =
        |value: String| Error::new(ErrorCode::Usage, format!("{name}={value} is not a number this route takes"));
    request.param(name).map(|value| value.parse().map_err(|_| invalid(value))).transpose()
}

/// The `id` and `file` parameters: a download and the index of one of its files.
fn file_of(request: &Request) -> Result<(TorrentId, u32), Error> {
    let id = required(request, "id")?;
    let id = id.parse().map_err(|_| Error::new(ErrorCode::InvalidRef, format!("{id} is not a download's full ID")))?;
    let file =
        number(request, "file")?.ok_or_else(|| Error::new(ErrorCode::Usage, "the request has no file parameter"))?;
    Ok((id, file))
}

/// What a page may name: a download or search result ID, an infohash, a magnet link, or the URL of
/// a .torrent file on the public internet. Never a file on this machine.
fn target(reference: &str) -> Result<Target, Error> {
    match Target::parse(reference, std::path::Path::new("/"))? {
        Target::TorrentFile(_) => {
            Err(Error::new(ErrorCode::InvalidRef, "the web app cannot open a .torrent file by its path")
                .with_hint("use the torrent's magnet link, or run torrential get with the file"))
        }
        Target::Title(video) => {
            Err(Error::new(ErrorCode::InvalidRef, format!("{video} is a film or a series, not a torrent"))
                .with_hint("play a film or a series with POST /api/title/play"))
        }
        Target::TorrentUrl(url) => Ok(Target::PublicTorrentUrl(url)),
        target => Ok(target),
    }
}

/// The HTTP status that goes with each error code.
fn status(code: ErrorCode) -> &'static str {
    use ErrorCode::*;
    match code {
        Usage | ConfirmationRequired => "400 Bad Request",
        NotSignedIn | BadLogin => "401 Unauthorized",
        LocalOnly | AdminOnly | CaptchaFailed => "403 Forbidden",
        InvalidRef | InvalidTorrent | NotFound | NoSelection => "404 Not Found",
        AmbiguousRef | JobConflict | PathConflict => "409 Conflict",
        TooLarge => "413 Content Too Large",
        FetchFailed => "502 Bad Gateway",
        MetadataTimeout => "504 Gateway Timeout",
        ProvidersUnavailable | NetworkUnavailable | NoSource | Interrupted => "503 Service Unavailable",
        SandboxNetworkBlocked | SandboxWriteBlocked | DaemonUnavailable | DaemonVersion => "503 Service Unavailable",
        DiskFull => "507 Insufficient Storage",
        StorageError | StateCorrupt | VerificationFailed | Internal => "500 Internal Server Error",
    }
}

pub(super) fn record_api_error(request: &Request, code: ErrorCode) {
    metrics::api_error(super::http::classify_route(&request.path), code);
}

async fn fail(conn: &mut Connection<'_>, request: &Request, error: &Error) -> io::Result<bool> {
    record_api_error(request, error.code);
    conn.json(status(error.code), &ErrorBody { error }, request).await
}

/// Answers with a whole file the engine made, which the browser may keep for an hour: the same
/// request gives the same bytes. The work stops if the browser leaves first.
async fn whole(
    conn: &mut Connection<'_>,
    request: &Request,
    content_type: &str,
    work: impl Future<Output = Result<Arc<Vec<u8>>, Error>>,
) -> io::Result<bool> {
    let made = tokio::select! {
        made = work => made,
        gone = conn.gone() => return Err(gone),
    };
    match made {
        Ok(bytes) => {
            conn.send("200 OK", content_type, "Cache-Control: private, max-age=3600\r\n", &bytes, request).await
        }
        Err(error) => fail(conn, request, &error).await,
    }
}

async fn search(conn: &mut Connection<'_>, request: &Request) -> io::Result<bool> {
    match search_query(conn.ctx, request) {
        Ok(query) => results(conn, request, query, |releases| releases).await,
        Err(error) => fail(conn, request, &error).await,
    }
}

/// Sends the results so far as a line of JSON each time a source answers, then the final results,
/// with the releases in the order `order` puts them.
async fn results(
    conn: &mut Connection<'_>,
    request: &Request,
    query: SearchQuery,
    order: impl Fn(Vec<Release>) -> Vec<Release>,
) -> io::Result<bool> {
    conn.begin(NDJSON, request).await?;
    let mut search = Searching::start(conn.ctx, query);
    let last = loop {
        let answer = tokio::select! {
            biased;
            answer = search.next() => answer,
            gone = conn.gone() => return Err(gone),
        };
        match answer {
            Answer::SoFar(Progress { mut result, pending, .. }) => {
                result.releases = order(result.releases);
                line(conn, &SearchLine::Update { result, pending }).await?;
            }
            Answer::Done(Ok(snapshot)) => {
                let mut result = snapshot.result;
                result.releases = order(result.releases);
                break SearchLine::Done { result };
            }
            Answer::Done(Err(error)) => {
                record_api_error(request, error.code);
                break SearchLine::Error { error };
            }
        }
    };
    line(conn, &last).await?;
    conn.end().await
}

/// `POST /api/ffmpeg`: fetches ffmpeg when the engine has none, with a line of JSON as the download
/// goes and a last line `ready` or `error`. The fetch carries on when the browser leaves.
async fn ffmpeg(conn: &mut Connection<'_>, request: &Request) -> io::Result<bool> {
    let running = match conn.ctx.media.ffmpeg.fetch() {
        Ok(Fetching::Running(stage)) => Some(stage),
        Ok(Fetching::Here) => None,
        Err(error) => return fail(conn, request, &error).await,
    };
    conn.begin(NDJSON, request).await?;
    let last = match running {
        Some(stage) => follow(conn, stage).await?,
        None => FfmpegLine::Ready,
    };
    if let FfmpegLine::Error { error } = &last {
        record_api_error(request, error.code);
    }
    line(conn, &last).await?;
    conn.end().await
}

/// Sends a line for each step of a fetch, and answers its last line.
async fn follow(conn: &mut Connection<'_>, mut stage: tokio::sync::watch::Receiver<Stage>) -> io::Result<FfmpegLine> {
    loop {
        let now = stage.borrow_and_update().clone();
        match now {
            Stage::Downloading { done, size } => {
                line(conn, &FfmpegLine::Progress { done, size }).await?;
            }
            Stage::Done(Ok(())) => return Ok(FfmpegLine::Ready),
            Stage::Done(Err(error)) => return Ok(FfmpegLine::Error { error }),
        }
        tokio::select! {
            changed = stage.changed() => if changed.is_err() {
                let error = Error::internal("the ffmpeg fetch stopped before it finished");
                return Ok(FfmpegLine::Error { error });
            },
            gone = conn.gone() => return Err(gone),
        }
    }
}

/// What `POST /api/search` takes. A search can fetch .torrent files and keep fetching after it
/// answers, so it is a JSON POST, which another website cannot make without a preflight.
#[derive(Deserialize)]
struct Search {
    q: String,
    category: Option<String>,
    limit: Option<u16>,
    #[serde(default)]
    fresh: bool,
}

fn search_query(ctx: &Ctx, request: &Request) -> Result<SearchQuery, Error> {
    let Search { q, category, limit, fresh } = body(request)?;
    let text = q.trim();
    if text.is_empty() {
        return Err(Error::new(ErrorCode::Usage, "the search has no words: q is empty"));
    }
    let category = match category {
        Some(name) => Some(
            Category::ALL
                .into_iter()
                .find(|category| category.as_str() == name)
                .ok_or_else(|| Error::new(ErrorCode::Usage, format!("{name} is not a category")))?,
        ),
        None => None,
    };
    Ok(SearchQuery {
        category,
        limit: limit.unwrap_or(SEARCH_LIMIT).clamp(1, MOST_RESULTS),
        fresh,
        profile: Profile { preferences: (ctx.preferences)(), ..Profile::default() },
        ..SearchQuery::new(text.to_string())
    })
}

async fn line(conn: &mut Connection<'_>, message: &impl Serialize) -> io::Result<()> {
    let mut line = serde_json::to_vec(message).map_err(io::Error::other)?;
    line.push(b'\n');
    conn.chunk(&line).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_cannot_name_a_file_on_this_machine() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("film.torrent");
        std::fs::write(&file, "d4:infod4:name1:aee").unwrap();
        let path = file.display().to_string();
        assert_eq!(target(&path).unwrap_err().code, ErrorCode::InvalidRef);
        assert_eq!(target("9b5212").unwrap(), Target::Prefix("9b5212".into()));
        assert!(matches!(target("magnet:?xt=urn:btih:9b5212").unwrap(), Target::Magnet(_)));
        assert!(matches!(target("https://example.org/a.torrent").unwrap(), Target::PublicTorrentUrl(_)));
        assert_eq!(target("film").unwrap_err().code, ErrorCode::InvalidRef);
        let title = target("tt0063350").unwrap_err();
        assert_eq!(
            (title.code, title.message, title.hint),
            (
                ErrorCode::InvalidRef,
                "tt0063350 is a film or a series, not a torrent".into(),
                Some("play a film or a series with POST /api/title/play".into())
            )
        );
    }

    #[test]
    fn only_the_newest_values_are_kept() {
        let mut kept = Kept::new(2);
        kept.put("a", 1);
        kept.put("b", 2);
        kept.put("a", 3);
        assert_eq!((kept.get(&"a"), kept.get(&"b")), (Some(3), Some(2)));
        kept.put("c", 4);
        assert_eq!((kept.get(&"a"), kept.get(&"b"), kept.get(&"c")), (None, Some(2), Some(4)));
    }
}
