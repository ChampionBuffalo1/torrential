//! What the web player asks for while a video plays: the video as HLS of what the browser
//! decodes, its subtitles, and the progress of every download.

use std::collections::BTreeSet;
use std::io;
use std::process::Stdio;
use std::time::Instant;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use torrential_core::metrics::{self, SubtitleConversionOutcome, SubtitleConversionSource};
use torrential_core::protocol::Event;
use torrential_core::{Error, TorrentId};

use super::super::accounts::UserId;
use super::super::ctx::Ctx;
use super::super::downloads::JobEvents;
use super::super::http::{Connection, Request};
use super::super::media::hls::{self, Answer, Opening};
use super::super::media::{self, Conversion};
use super::{fail, file_of, number};
use crate::log::log;

const PIPE: usize = 64 * 1024;
const PLAYLIST: &str = "application/vnd.apple.mpegurl";
/// How much of what ffmpeg prints about a failure the engine keeps.
const COMPLAINT: usize = 4 * 1024;

/// Follows the downloads `sees` names, or every download, as server-sent events. The first is a
/// snapshot.
pub async fn events(conn: &mut Connection<'_>, request: &Request, sees: Option<(&UserId, bool)>) -> io::Result<bool> {
    let ctx = conn.ctx;
    let (mut events, snapshot) = match JobEvents::start(ctx, Vec::new()).await {
        Ok(started) => started,
        Err(error) => return fail(conn, request, &error).await,
    };
    let mut mine = sees.map(|(user, everyone)| Mine { ctx, user, everyone, jobs: BTreeSet::new() });
    let mut shown = move |event| match &mut mine {
        Some(mine) => mine.shown(event),
        None => Some(event),
    };
    conn.begin("text/event-stream", request).await?;
    let _client = SseClient::open();
    let mut event = snapshot;
    loop {
        if let Some(event) = shown(event) {
            send(conn, &event).await?;
        }
        event = tokio::select! {
            event = events.next() => match event {
                Some(event) => event,
                None => return conn.end().await,
            },
            gone = conn.gone() => return Err(gone),
        };
    }
}

struct SseClient;

impl SseClient {
    fn open() -> Self {
        metrics::sse_clients(1);
        Self
    }
}

impl Drop for SseClient {
    fn drop(&mut self) {
        metrics::sse_clients(-1);
    }
}

/// The downloads a person sees, as last read.
struct Mine<'a> {
    ctx: &'a Ctx,
    user: &'a UserId,
    everyone: bool,
    jobs: BTreeSet<TorrentId>,
}

impl Mine<'_> {
    fn read(&mut self) {
        if let Ok(jobs) = self.ctx.titles.shelf.jobs(self.user, self.everyone) {
            self.jobs = jobs;
        }
    }

    /// `event` as the person sees it, if at all.
    fn shown(&mut self, event: Event) -> Option<Event> {
        match event {
            Event::Snapshot { mut jobs } => {
                self.read();
                jobs.retain(|job| self.jobs.contains(&job.id));
                Some(Event::Snapshot { jobs })
            }
            Event::Job { job } => {
                if !self.jobs.contains(&job.id) {
                    self.read();
                }
                self.jobs.contains(&job.id).then_some(Event::Job { job })
            }
            Event::Removed { id } => self.jobs.iter().any(|job| job.to_hex() == id).then_some(Event::Removed { id }),
            event => Some(event),
        }
    }
}

async fn send(conn: &mut Connection<'_>, event: &Event) -> io::Result<()> {
    let json = serde_json::to_string(event).map_err(io::Error::other)?;
    conn.chunk(format!("data: {json}\n\n").as_bytes()).await
}

/// The video as HLS for the web player, at `stream/<route>`. See `media::hls::parse`.
pub async fn hls(conn: &mut Connection<'_>, request: &Request, route: &str) -> io::Result<bool> {
    let ctx = conn.ctx;
    let asked = match hls::parse(route) {
        Ok(asked) => asked,
        Err(error) => return fail(conn, request, &error).await,
    };
    let opening = match (number::<f64>(request, "t"), number::<u32>(request, "audio")) {
        (Ok(t), Ok(audio)) => Opening { t: t.unwrap_or(0.0), audio },
        (Err(error), _) | (_, Err(error)) => return fail(conn, request, &error).await,
    };
    let answer = tokio::select! {
        answer = ctx.media.hls.answer(ctx, &asked, opening) => answer,
        gone = conn.gone() => return Err(gone),
    };
    let fresh = "Cache-Control: no-store\r\n";
    match answer {
        Ok(Answer::Playlist(text)) => conn.send("200 OK", PLAYLIST, fresh, text.as_bytes(), request).await,
        Ok(Answer::Media(bytes)) => conn.send("200 OK", "video/mp4", fresh, &bytes, request).await,
        Err(error) => fail(conn, request, &error).await,
    }
}

/// WebVTT of a subtitle track inside a video, or of a subtitle file of the torrent.
pub async fn subtitles(conn: &mut Connection<'_>, request: &Request) -> io::Result<bool> {
    let ctx = conn.ctx;
    let conversion = tokio::select! {
        conversion = subtitle_conversion(ctx, request) => conversion,
        gone = conn.gone() => return Err(gone),
    };
    match conversion {
        Ok(conversion) => pipe(conn, request, conversion, super::VTT).await,
        Err(error) => fail(conn, request, &error).await,
    }
}

async fn subtitle_conversion(ctx: &Ctx, request: &Request) -> Result<Conversion, Error> {
    let (id, index) = file_of(request)?;
    let stream = number::<u32>(request, "stream")?;
    let t = number::<f64>(request, "t")?.unwrap_or(0.0);
    media::subtitles(ctx, id, index, stream, t).await
}

/// Runs a conversion and sends what it writes as it writes it. The program stops when the browser
/// stops reading: it is killed once this returns.
struct ConversionMetric {
    operation: SubtitleConversionSource,
    started: Instant,
    finished: bool,
}

impl ConversionMetric {
    fn finish(&mut self, ok: bool) {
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

async fn pipe(
    conn: &mut Connection<'_>,
    request: &Request,
    conversion: Conversion,
    content_type: &str,
) -> io::Result<bool> {
    let Conversion { program, args, input, grant: _grant, operation } = conversion;
    let mut metric = ConversionMetric { operation, started: Instant::now(), finished: false };
    let mut command = tokio::process::Command::new(&program);
    command
        .args(args)
        .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(e) => {
            metric.finish(false);
            return fail(conn, request, &crate::ffmpeg::cannot_run(&program, &e)).await;
        }
    };
    if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
        tokio::spawn(async move {
            let _ = stdin.write_all(&input).await;
        });
    }
    let (mut stdout, mut stderr) =
        (child.stdout.take().expect("stdout is piped"), child.stderr.take().expect("stderr is piped"));
    let complaints = tokio::spawn(async move {
        let (mut kept, mut buf) = (Vec::new(), [0; 1024]);
        while let Ok(read @ 1..) = stderr.read(&mut buf).await {
            if kept.len() < COMPLAINT {
                kept.extend_from_slice(&buf[..read]);
            }
        }
        String::from_utf8_lossy(&kept).into_owned()
    });
    let mut buf = vec![0; PIPE];
    let mut begun = false;
    loop {
        let read = tokio::select! {
            read = stdout.read(&mut buf) => read?,
            gone = conn.gone() => return Err(gone),
        };
        if read == 0 {
            break;
        }
        if !begun {
            conn.begin(content_type, request).await?;
            begun = true;
        }
        conn.chunk(&buf[..read]).await?;
    }
    let succeeded = child.wait().await?.success();
    let complaint = crate::ffmpeg::complaint(&complaints.await.unwrap_or_default());
    match (begun, succeeded) {
        (true, true) => {
            metric.finish(true);
            conn.end().await
        }
        (false, true) => {
            metric.finish(true);
            conn.begin(content_type, request).await?;
            conn.end().await
        }
        (true, false) => {
            metric.finish(false);
            log(&format!("ffmpeg stopped while converting for the web player: {complaint}"));
            Err(io::ErrorKind::ConnectionAborted.into())
        }
        (false, false) => {
            metric.finish(false);
            let error = Error::internal(format!("ffmpeg cannot convert this file: {complaint}"));
            super::record_api_error(request, error.code);
            conn.json("502 Bad Gateway", &super::ErrorBody { error: &error }, request).await
        }
    }
}
