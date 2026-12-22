use std::path::PathBuf;
use std::time::Duration;

use serde::Serialize;
use torrential_core::protocol::{FilesReply, PlayReply, PlayRequest, Request, TitlePlayed};
use torrential_core::text::sanitize;
use torrential_core::{Error, ErrorCode, Plays, Target};
use torrential_daemon::playback::stream;

use super::connect::Conn;
use super::rows::short_ref;
use torrential_daemon::config::{self, Config};
use torrential_daemon::env::Env;
use torrential_daemon::paths::{MAX_SOCKET_PATH, Paths};
use torrential_daemon::player::{self, Launch, Player};

#[derive(Serialize)]
pub struct Playing {
    pub name: String,
    #[serde(flatten)]
    pub reply: PlayReply,
    /// For a film or an episode, the source that plays and those that did not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<TitlePlayed>,
}

/// Refuses up front: players cannot read a play from the engine, so playback is in the web app.
pub fn run() -> Result<u8, Error> {
    Err(Error::new(ErrorCode::Usage, "torrential play no longer opens a media player, as playback is in the web app")
        .with_hint("run torrential web to watch, or torrential tv play when TV casting is enabled"))
}

/// The player config.yaml names, or the first one installed. Without one, the error names `url`
/// for any other player.
pub fn player(config: &Config, paths: &Paths, env: &Env, url: &str) -> Result<Player, Error> {
    let choice = config.player.as_ref();
    match player::find(choice, env) {
        Some(player) => Ok(player),
        None => Err(player::missing(choice, url, &config::file(paths)?)),
    }
}

/// Where a title play resumes the video, unless it starts from the beginning.
fn resume_at(playing: &Playing) -> Option<Duration> {
    Duration::try_from_secs_f64(playing.title.as_ref()?.resume_at?).ok()
}

/// Opens the video and its subtitles in `player`, titled with the release name, showing subtitles in
/// the system language first, and starting where a title play resumes. The engine follows a film or
/// an episode in a player that says where it is, and keeps its place as it keeps a browser's.
pub fn open(conn: &mut Conn, player: &Player, playing: &Playing, env: &Env, paths: &Paths) -> Result<(), Error> {
    let [video, subtitles @ ..] = playing.reply.streams.as_slice() else {
        return Err(Error::internal("the engine streams no file to play"));
    };
    let language = torrential_daemon::machine::system_language(env);
    let hears = playing.title.as_ref().map_or(&[][..], |title| &title.hears);
    let followed = playing.title.as_ref().filter(|_| player.says_where());
    let socket = followed.map(|_| paths.player_socket()).filter(|path| path.as_os_str().len() <= MAX_SOCKET_PATH);
    player.launch(&Launch {
        video: &video.url,
        subtitles: subtitles.iter().map(|s| s.url.as_str()).collect(),
        audio: hears.iter().flat_map(|language| language.track_codes()).collect(),
        language: language.as_ref().map(|l| l.code()),
        title: &sanitize(&playing.name),
        start: resume_at(playing),
        socket: socket.as_deref(),
    })?;
    if let (Some(title), Some(socket)) = (followed, socket) {
        // An engine that cannot follow the player leaves the place to the browser and the TV.
        let follow = Request::Follow { video: title.video.clone(), release: Some(title.release.id), socket };
        let _ = conn.ask::<()>(&follow);
    }
    Ok(())
}

/// Picks the video and its subtitles from `listing` and asks the engine to stream them.
pub fn start(conn: &mut Conn, target: Target, listing: &FilesReply, dir: Option<PathBuf>) -> Result<PlayReply, Error> {
    let Some(playable) = stream::pick(&listing.files, Plays::ANY) else {
        let id = short_ref(&listing.id);
        let name = listing.name.clone().unwrap_or_else(|| id.clone());
        return Err(Error::new(ErrorCode::NoSelection, format!("{name} has no video file"))
            .with_hint(format!("run torrential files {id} to list its files"))
            .with_next(format!("torrential files {id}")));
    };
    let files = [playable.video].into_iter().chain(playable.subtitles).collect();
    let reply: Box<PlayReply> = conn.ask(&Request::Play(PlayRequest { target, dir, files }))?;
    Ok(*reply)
}
