//! What is inside a video and what ffmpeg makes of it: its tracks, the video as HLS and its
//! subtitles converted for a browser, and thumbnails for the seek bar. The web routes and casts reach it
//! through `ctx.media`.

pub mod ffmpeg;
pub mod hls;
pub mod keyframes;
pub mod scan;
mod speech;
pub mod sync;
pub mod thumbnail;
pub mod tracks;
mod written;

use std::collections::{HashMap, VecDeque};
use std::hash::Hash;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::io::AsyncWriteExt;
use torrential_sync::Line;

use torrential_core::filetype::Container;
use torrential_core::metrics::{
    self, KeyframeIndexOutcome, MediaProbeOutcome, MediaProbeSource, SubtitleConversionOutcome,
    SubtitleConversionSource,
};
use torrential_core::{Error, ErrorCode, TorrentId};

use super::ctx::Ctx;
use super::gate::CastGrant;
use super::http;
use super::owner::{Command, StreamFile};
use crate::ffmpeg::fetch::{Ffmpeg, Found};
use ffmpeg::Pacing;
pub use tracks::Media;

/// Files whose tracks are kept. Each is about a kilobyte.
const PROBES_KEPT: usize = 256;
/// Files whose keyframe times are kept. A two-hour film has a few thousand, tens of kilobytes.
const KEYFRAMES_KEPT: usize = 64;
/// How long one request waits for a file's keyframe index, which a Matroska file keeps at its end.
/// Under a minute, as many proxies end a request there. The web player then moves to another source,
/// or asks again when there is none.
const INDEX_WAIT: std::time::Duration =
    if cfg!(test) { std::time::Duration::from_secs(1) } else { std::time::Duration::from_secs(25) };
/// ffmpeg prints its version at once. One that has not in this long converts unpaced this time
/// and is asked again the next.
const VERSION_WITHIN: std::time::Duration = std::time::Duration::from_secs(2);
/// A subtitle file is text. Anything larger is something else with a subtitle's name.
const LARGEST_SUBTITLE_FILE: u64 = 16 * 1024 * 1024;
/// How long converting a subtitle file to WebVTT may take.
const SUBTITLE_WITHIN: Duration = Duration::from_secs(10);

/// A whole file the engine made and keeps: a converted subtitle, or a thumbnail.
pub type Made = Arc<Vec<u8>>;

/// A program to run, its arguments, what to write to its stdin, and the grant it reads the file
/// through while it runs.
pub struct Conversion {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub input: Option<Vec<u8>>,
    pub grant: Option<CastGrant>,
    pub operation: SubtitleConversionSource,
}

/// Counts and times a subtitle conversion. One dropped before `finish` counts as failed.
pub struct ConversionMetric {
    operation: SubtitleConversionSource,
    started: Instant,
    finished: bool,
}

impl ConversionMetric {
    pub fn start(operation: SubtitleConversionSource) -> Self {
        Self { operation, started: Instant::now(), finished: false }
    }

    pub fn finish(&mut self, ok: bool) {
        if self.finished {
            return;
        }
        self.finished = true;
        let outcome = if ok { SubtitleConversionOutcome::Ok } else { SubtitleConversionOutcome::Failed };
        metrics::subtitle_conversion(self.operation, outcome, self.started.elapsed().as_secs_f64());
    }
}

impl Drop for ConversionMetric {
    fn drop(&mut self) {
        self.finish(false);
    }
}

/// Bytes at the end of a Matroska file where its Tags usually are.
const TAIL: u64 = 64 * 1024;

/// What ffprobe said of a file.
#[derive(Clone)]
struct Probed {
    media: Arc<Media>,
    /// It read only the front, as the file was still downloading, so chapters and tags at the end are missing.
    front: bool,
}

/// ffmpeg, and what the engine remembers of the videos it has read.
pub struct State {
    /// ffmpeg and ffprobe, installed or fetched.
    pub ffmpeg: Ffmpeg,
    probes: Mutex<Kept<(TorrentId, u32), Probed>>,
    /// Keyframe times by file, `None` for a file without an index this engine reads.
    keyframes: Mutex<Kept<(TorrentId, u32), Option<Arc<[f64]>>>>,
    /// Whether the last read of a file's keyframe index ran out of time.
    late: Mutex<Kept<(TorrentId, u32), bool>>,
    pub scans: scan::Scans,
    /// Thumbnails, by file and the start of the seconds each stands for.
    thumbnails: Mutex<Kept<(TorrentId, u32, u32), Made>>,
    thumbnailing: tokio::sync::Semaphore,
    /// How each ffmpeg run here can pace its reading.
    paces: Mutex<HashMap<PathBuf, Pacing>>,
    /// What the web player streams over HLS now.
    pub hls: hls::Plays,
    pub syncs: sync::Syncs,
}

impl State {
    pub fn new(ffmpeg: Ffmpeg, scans: scan::Scans) -> Self {
        hls::forget(ffmpeg.state().join("hls"));
        Self {
            ffmpeg,
            probes: Mutex::new(Kept::new(PROBES_KEPT)),
            keyframes: Mutex::new(Kept::new(KEYFRAMES_KEPT)),
            late: Mutex::new(Kept::new(KEYFRAMES_KEPT)),
            scans,
            thumbnails: Mutex::new(Kept::new(thumbnail::KEPT)),
            thumbnailing: tokio::sync::Semaphore::new(thumbnail::AT_ONCE),
            paces: Mutex::default(),
            hls: hls::Plays::new(),
            syncs: sync::Syncs::new(),
        }
    }

    /// Whether a play of file `index` of a download waited for its keyframe index and did not get it.
    pub fn index_late(&self, id: TorrentId, index: u32) -> bool {
        self.late.lock().expect("no holder panics").get(&(id, index)) == Some(true)
    }

    /// How the ffmpeg at `program` paces its reading. Each program is asked until it answers.
    async fn paces(&self, program: &Path) -> Pacing {
        if let Some(known) = self.paces.lock().expect("no holder panics").get(program) {
            return *known;
        }
        let Some(version) = ask(program, &["-version"]).await else { return Pacing::Unpaced };
        let pacing = match version {
            Ok(version) if ffmpeg::paces(&version) => match ask(program, &["-hide_banner", "-h", "long"]).await {
                Some(Ok(help)) if ffmpeg::catches_up(&help) => Pacing::CatchesUp,
                Some(_) => Pacing::Paced,
                None => return Pacing::Paced,
            },
            _ => Pacing::Unpaced,
        };
        self.paces.lock().expect("no holder panics").insert(program.to_path_buf(), pacing);
        pacing
    }
}

/// What `program` prints to stdout for `args`, or nothing when it does not answer in time.
async fn ask(program: &Path, args: &[&str]) -> Option<std::io::Result<String>> {
    let output = tokio::process::Command::new(program).args(args).stdin(Stdio::null()).kill_on_drop(true).output();
    let output = tokio::time::timeout(VERSION_WITHIN, output).await.ok()?;
    Some(output.map(|output| String::from_utf8_lossy(&output.stdout).into_owned()))
}

/// The last `most` values put in, by key. Putting one more drops the oldest.
pub struct Kept<K, V> {
    most: usize,
    values: HashMap<K, V>,
    order: VecDeque<K>,
}

impl<K: Clone + Eq + Hash, V: Clone> Kept<K, V> {
    pub fn new(most: usize) -> Self {
        Self { most, values: HashMap::new(), order: VecDeque::new() }
    }

    pub fn get(&self, key: &K) -> Option<V> {
        self.values.get(key).cloned()
    }

    pub fn put(&mut self, key: K, value: V) {
        if self.values.insert(key.clone(), value).is_none() {
            self.order.push_back(key);
        }
        while self.order.len() > self.most {
            if let Some(oldest) = self.order.pop_front() {
                self.values.remove(&oldest);
            }
        }
    }
}

/// What is inside file `index` of a download. ffprobe reads the file from the engine's own HTTP
/// server, which fetches the pieces it asks for first.
pub async fn probe(ctx: &Ctx, id: TorrentId, index: u32) -> Result<Arc<Media>, Error> {
    probe_as_far(ctx, id, index, false).await
}

/// `probe`, and what the end of a Matroska file adds once that is on disk, which `probe` learns only
/// when the whole file is.
pub async fn probe_ends(ctx: &Ctx, id: TorrentId, index: u32) -> Result<Arc<Media>, Error> {
    probe_as_far(ctx, id, index, true).await
}

async fn probe_as_far(ctx: &Ctx, id: TorrentId, index: u32, ends: bool) -> Result<Arc<Media>, Error> {
    let started = std::time::Instant::now();
    let cached = ctx.media.probes.lock().expect("no holder panics").get(&(id, index));
    if let Some(Probed { media, front }) = cached
        && !(front && (downloaded(ctx, id, index).await || (ends && tail_on_disk(ctx, id, index).await)))
    {
        metrics::media_probe(MediaProbeSource::Cache, MediaProbeOutcome::Ok, started.elapsed().as_secs_f64());
        return Ok(media);
    }
    let file = match ctx.owner.ask(|reply| Command::StreamFile { id, index, reply }).await {
        Ok(file) => file,
        Err(error) => {
            metrics::media_probe(MediaProbeSource::Ffprobe, MediaProbeOutcome::Failed, started.elapsed().as_secs_f64());
            return Err(error);
        }
    };
    let name = name(&file);
    let ffprobe = match ctx.media.ffmpeg.found() {
        Found::Installed(programs) | Found::Fetched(programs) => programs.ffprobe,
        missing => {
            let end = file.size.min(crate::playback::media::RUNTIME_BYTES);
            let head = http::read(ctx, id, index, &file, 0, end).await.unwrap_or_default();
            let tail = http::read(ctx, id, index, &file, file.size - end, file.size).await.unwrap_or_default();
            let duration = crate::playback::media::duration(&head, &tail).map(|d| d.as_secs_f64());
            let media = Media::without_ffprobe(&name, duration, missing.readiness());
            metrics::media_probe(MediaProbeSource::NoFfprobe, MediaProbeOutcome::Ok, started.elapsed().as_secs_f64());
            return Ok(Arc::new(media));
        }
    };
    let (url, _grant) = match lent(ctx, id, index, &name) {
        Ok(lent) => lent,
        Err(error) => {
            metrics::media_probe(MediaProbeSource::Ffprobe, MediaProbeOutcome::Failed, started.elapsed().as_secs_f64());
            return Err(error);
        }
    };
    let front = match reads_from_front(&file) && !(ends && tail_on_disk(ctx, id, index).await) {
        true => tokio::select! {
            output = run_ffprobe(&ffprobe, ffmpeg::probe_front(&url)) => output.ok().filter(|o| o.status.success()),
            () = is_not_matroska(ctx, id, index, &file) => None,
        },
        false => None,
    };
    let only_front = front.is_some();
    let output = match front {
        Some(output) => output,
        None => run_ffprobe(&ffprobe, ffmpeg::probe(&url)).await.map_err(|e| {
            metrics::media_probe(MediaProbeSource::Ffprobe, MediaProbeOutcome::Failed, started.elapsed().as_secs_f64());
            crate::ffmpeg::cannot_run(&ffprobe, &e)
        })?,
    };
    if !output.status.success() {
        let complaint = crate::ffmpeg::complaint(&String::from_utf8_lossy(&output.stderr));
        metrics::media_probe(MediaProbeSource::Ffprobe, MediaProbeOutcome::Failed, started.elapsed().as_secs_f64());
        return Err(Error::internal(format!("ffprobe cannot read {name}: {complaint}"))
            .with_hint("the file may not be a video, or its download may be damaged"));
    }
    let media = match Media::from_ffprobe(&output.stdout, &name) {
        Ok(media) => Arc::new(media),
        Err(error) => {
            metrics::media_probe(MediaProbeSource::Ffprobe, MediaProbeOutcome::Failed, started.elapsed().as_secs_f64());
            return Err(error);
        }
    };
    metrics::media_probe(MediaProbeSource::Ffprobe, MediaProbeOutcome::Ok, started.elapsed().as_secs_f64());
    ctx.media
        .probes
        .lock()
        .expect("no holder panics")
        .put((id, index), Probed { media: media.clone(), front: only_front });
    Ok(media)
}

/// Whether all of file `index` of a download is here.
async fn downloaded(ctx: &Ctx, id: TorrentId, index: u32) -> bool {
    ctx.owner.ask(|reply| Command::StreamFile { id, index, reply }).await.is_ok_and(|file| file.complete)
}

async fn tail_on_disk(ctx: &Ctx, id: TorrentId, index: u32) -> bool {
    let Ok(file) = ctx.owner.ask(|reply| Command::StreamFile { id, index, reply }).await else {
        return false;
    };
    let length = file.size.min(TAIL);
    on_disk(ctx, id, index, file.size - length, length).await
}

/// Whether `length` bytes from `from` of a file are verified and on disk. Asks peers for nothing.
pub async fn on_disk(ctx: &Ctx, id: TorrentId, index: u32, from: u64, length: u64) -> bool {
    ctx.engine
        .ask(move |e| e.written(id, index, from, length, 1))
        .await
        .is_ok_and(|written| written.iter().all(|run| run.is_complete()))
}

async fn run_ffprobe(ffprobe: &Path, args: Vec<String>) -> std::io::Result<std::process::Output> {
    tokio::process::Command::new(ffprobe).args(args).stdin(Stdio::null()).kill_on_drop(true).output().await
}

/// Whether ffprobe should read only the front of a file: one named as Matroska and still downloading.
fn reads_from_front(file: &StreamFile) -> bool {
    !file.complete && matches!(Container::of_path(&file.inside), Some(Container::Mkv | Container::WebM))
}

/// Ends once the first bytes of a file are here and are not Matroska's, whatever its name says. Such
/// a file may keep what ffprobe needs at its end.
async fn is_not_matroska(ctx: &Ctx, id: TorrentId, index: u32, file: &StreamFile) {
    let magic = keyframes::EBML_MAGIC;
    match http::read(ctx, id, index, file, 0, magic.len() as u64).await {
        Ok(start) if start != magic => {}
        _ => std::future::pending().await,
    }
}

/// A file of a download, read through the engine, which fetches the pieces it asks for first.
struct Torrent<'a> {
    ctx: &'a Ctx,
    id: TorrentId,
    index: u32,
    file: StreamFile,
}

impl keyframes::ReadAt for Torrent<'_> {
    fn size(&self) -> u64 {
        self.file.size
    }

    fn read_at(&self, start: u64, end: u64) -> impl std::future::Future<Output = std::io::Result<Vec<u8>>> + Send {
        http::read(self.ctx, self.id, self.index, &self.file, start, end)
    }
}

/// Records how long a wait for a keyframe index took once it is over, or dropped with its request.
struct IndexWait {
    started: std::time::Instant,
    outcome: KeyframeIndexOutcome,
}

impl Drop for IndexWait {
    fn drop(&mut self) {
        metrics::keyframe_index_wait(self.outcome, self.started.elapsed().as_secs_f64());
    }
}

/// The keyframe times of file `index` of a download, read from its own index, or `None` when it
/// has none this engine reads. Fails with `NoSource` when its pieces don't come within `INDEX_WAIT`,
/// and is read again by the next play.
pub async fn keyframes(ctx: &Ctx, id: TorrentId, index: u32) -> Result<Option<Arc<[f64]>>, Error> {
    if let Some(known) = ctx.media.keyframes.lock().expect("no holder panics").get(&(id, index)) {
        return Ok(known);
    }
    // The lease keeps the download running while a player waits for the index, and resumes a paused one.
    let (file, lease) = ctx.owner.ask(|reply| Command::Stream { id, index, reply }).await?;
    lease.waiting(0);
    let torrent = Torrent { ctx, id, index, file };
    let mut wait = IndexWait { started: std::time::Instant::now(), outcome: KeyframeIndexOutcome::Abandoned };
    let Ok(found) = tokio::time::timeout(INDEX_WAIT, keyframes::read(&torrent)).await else {
        wait.outcome = KeyframeIndexOutcome::Late;
        ctx.media.late.lock().expect("no holder panics").put((id, index), true);
        return Err(Error::new(
            ErrorCode::NoSource,
            format!("{} is not ready to play yet: its keyframe index has not arrived", name(&torrent.file)),
        )
        .with_hint("try again in a minute, or pick another source"));
    };
    wait.outcome = if found.is_some() { KeyframeIndexOutcome::Ok } else { KeyframeIndexOutcome::None };
    let found: Option<Arc<[f64]>> = found.map(Arc::from);
    ctx.media.late.lock().expect("no holder panics").put((id, index), false);
    ctx.media.keyframes.lock().expect("no holder panics").put((id, index), found.clone());
    Ok(found)
}

/// What `probe` has already read about the file, without reading it now.
pub fn probed(ctx: &Ctx, id: TorrentId, index: u32) -> Option<Arc<Media>> {
    ctx.media.probes.lock().expect("no holder panics").get(&(id, index)).map(|probed| probed.media)
}

/// The command that writes WebVTT of the subtitle track at `stream` inside file `index` of a
/// download from `t` seconds on, or with no stream, of that file itself, a subtitle file.
pub async fn subtitles(ctx: &Ctx, id: TorrentId, index: u32, stream: Option<u32>, t: f64) -> Result<Conversion, Error> {
    let program = ctx.media.ffmpeg.now()?.ffmpeg;
    let file = ctx.owner.ask(|reply| Command::StreamFile { id, index, reply }).await?;
    let name = name(&file);
    let Some(stream) = stream else {
        subtitle_size(&name, file.size)?;
        let bytes = http::read(ctx, id, index, &file, 0, file.size)
            .await
            .map_err(|e| Error::new(ErrorCode::StorageError, format!("cannot read {name}: {e}")))?;
        let text = crate::playback::subtitle::decode(&bytes).into_bytes();
        return Ok(Conversion {
            program,
            args: ffmpeg::subtitle_file(ffmpeg::subtitle_format(&name)),
            input: Some(text),
            grant: None,
            operation: SubtitleConversionSource::File,
        });
    };
    let media = probe(ctx, id, index).await?;
    match media.subtitles.iter().find(|track| track.stream == stream) {
        None => {
            return Err(Error::new(ErrorCode::NotFound, format!("{name} has no subtitle track at stream {stream}")));
        }
        Some(track) if !track.text => {
            return Err(Error::new(ErrorCode::Usage, format!("stream {stream} of {name} holds pictures, not text"))
                .with_hint("picture subtitles cannot be shown in the web player yet"));
        }
        Some(_) => {}
    }
    let (url, grant) = lent(ctx, id, index, &name)?;
    let pacing = ctx.media.paces(&program).await;
    Ok(Conversion {
        program,
        args: ffmpeg::embedded_subtitles(&url, stream, t, pacing),
        input: None,
        grant: Some(grant),
        operation: SubtitleConversionSource::Embedded,
    })
}

/// Refuses a subtitle file larger than any real one, which is something else with a subtitle's name.
fn subtitle_size(name: &str, size: u64) -> Result<(), Error> {
    if size > LARGEST_SUBTITLE_FILE {
        return Err(Error::new(ErrorCode::Usage, format!("{name} is too large to be a subtitle file")));
    }
    Ok(())
}

/// When the lines of file `index` of a download, a subtitle file, are spoken. `None` until all of
/// it is on disk: this never asks peers for a piece.
pub async fn spoken(ctx: &Ctx, id: TorrentId, index: u32) -> Result<Option<Vec<Line>>, Error> {
    let file = ctx.owner.ask(|reply| Command::StreamFile { id, index, reply }).await?;
    let name = name(&file);
    subtitle_size(&name, file.size)?;
    if file.size == 0 {
        return Ok(Some(Vec::new()));
    }
    let size = file.size;
    let complete = file.complete
        || on_disk(ctx, id, index, 0, size).await
        // A download that finishes leaves the engine a moment before it is marked done.
        || downloaded(ctx, id, index).await;
    if !complete {
        return Ok(None);
    }
    let bytes = tokio::fs::read(&file.path)
        .await
        .map_err(|e| Error::new(ErrorCode::StorageError, format!("cannot read {name}: {e}")))?;
    let text = crate::playback::subtitle::decode(&bytes);
    let vtt = match crate::playback::subtitle::to_vtt(&text) {
        Some(vtt) => vtt,
        None => convert_subtitle(ctx, &name, &text).await?,
    };
    Ok(Some(crate::playback::subtitle::spoken(&vtt)))
}

/// WebVTT of a subtitle file's text in any format ffmpeg reads.
async fn convert_subtitle(ctx: &Ctx, name: &str, text: &str) -> Result<String, Error> {
    let program = ctx.media.ffmpeg.now()?.ffmpeg;
    let mut metric = ConversionMetric::start(SubtitleConversionSource::File);
    let mut command = tokio::process::Command::new(&program);
    command
        .args(ffmpeg::subtitle_file(ffmpeg::subtitle_format(name)))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    crate::process::lowest_priority(&mut command);
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(e) => return Err(crate::ffmpeg::cannot_run(&program, &e)),
    };
    let input = text.as_bytes().to_vec();
    if let Some(mut stdin) = child.stdin.take() {
        tokio::spawn(async move {
            let _ = stdin.write_all(&input).await;
        });
    }
    let output = match tokio::time::timeout(SUBTITLE_WITHIN, child.wait_with_output()).await {
        Ok(Ok(output)) => output,
        Ok(Err(e)) => return Err(crate::ffmpeg::cannot_run(&program, &e)),
        Err(_) => return Err(Error::internal(format!("ffmpeg cannot convert {name}: it took too long"))),
    };
    if !output.status.success() {
        let printed = String::from_utf8_lossy(&output.stderr);
        return Err(Error::internal(format!("ffmpeg cannot convert {name}: {}", crate::ffmpeg::complaint(&printed))));
    }
    metric.finish(true);
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The URL ffmpeg reads file `index` of a download at, which works while the grant lives.
fn lent(ctx: &Ctx, id: TorrentId, index: u32, name: &str) -> Result<(String, CastGrant), Error> {
    let grant = ctx.gate.lend(id, index, name)?;
    Ok((format!("http://127.0.0.1:{}{}", ctx.http_port, grant.path()), grant))
}

/// The file's name, which gives ffmpeg its extension.
pub fn name(file: &StreamFile) -> String {
    Path::new(&file.path).file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()
}
