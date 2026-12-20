//! What the web player says about its stream: each error hls.js met and each step it took to
//! recover. Each report becomes one line of the engine's log under the play's ID, so one `grep` on
//! the ID gives the player's side of a play next to the engine's.

use std::collections::HashMap;
use std::io;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Deserialize;
use torrential_core::metrics::{self, PlayerProblemCategory, PlayerProblemSeverity, PlayerReportResult};
use torrential_core::{Error, ErrorCode};

use super::super::http::{Connection, Request};
use super::{body, fail};
use crate::log::log;

/// Lines one play may write in a `WINDOW`. A player stuck in a loop stops here, not the log.
const LINES: u32 = 20;
/// The stretch `LINES` counts over.
const WINDOW: Duration = Duration::from_secs(60);
/// A play that reported nothing this long is forgotten. A player reports within seconds of a
/// failure, so a play this quiet has ended or plays fine.
const IDLE: Duration = Duration::from_secs(600);
/// Plays remembered at most, so a page that makes up play IDs cannot grow the engine's memory.
const PLAYS: usize = 1024;
/// Characters of a message kept. An hls.js error with its reason and URL fits well inside.
const MESSAGE: usize = 500;

/// `POST /api/player/report`.
#[derive(Deserialize)]
struct Report {
    /// The play ID in the stream's URL.
    play: String,
    message: String,
}

/// How many lines each play wrote lately.
#[derive(Default)]
pub struct Reports {
    plays: Mutex<HashMap<String, Count>>,
}

/// One play's lines in its current window.
struct Count {
    /// When the window began.
    since: Instant,
    /// Reports in the window, written or not.
    lines: u32,
    /// The latest report, for forgetting quiet plays.
    last: Instant,
}

/// What to do with one report.
enum Admit {
    Write,
    /// The first report over the limit: say once that the rest of the window is dropped.
    Mute,
    Drop,
}

impl Reports {
    /// The line a report from `play` at `now` writes to the log, or none once the play wrote its
    /// `LINES` in this window. An invalid play ID is an error, as in a stream's URL.
    pub fn line(&self, play: &str, message: &str, now: Instant) -> Result<Option<String>, Error> {
        if !is_play_id(play) {
            metrics::player_report(PlayerReportResult::Invalid);
            return Err(Error::new(ErrorCode::Usage, format!("{play} is not a play ID")));
        }
        Ok(match self.admit(play, now) {
            Admit::Write => {
                metrics::player_report(PlayerReportResult::Logged);
                let (severity, category) = classify_problem(message);
                metrics::player_problem(severity, category);
                Some(format!("player {play}: {}", one_line(message)))
            }
            Admit::Mute => {
                metrics::player_report(PlayerReportResult::Muted);
                Some(format!("player {play}: over {LINES} reports in a minute, dropping the rest of this minute"))
            }
            Admit::Drop => {
                metrics::player_report(PlayerReportResult::Dropped);
                None
            }
        })
    }

    fn admit(&self, play: &str, now: Instant) -> Admit {
        let mut plays = self.plays.lock().expect("no holder panics");
        if !plays.contains_key(play) {
            plays.retain(|_, count| now.saturating_duration_since(count.last) < IDLE);
            if plays.len() >= PLAYS
                && let Some(oldest) = plays.iter().min_by_key(|(_, count)| count.last).map(|(play, _)| play.clone())
            {
                plays.remove(&oldest);
            }
        }
        let count = plays.entry(play.to_string()).or_insert(Count { since: now, lines: 0, last: now });
        count.last = now;
        if now.saturating_duration_since(count.since) >= WINDOW {
            count.since = now;
            count.lines = 0;
        }
        count.lines = count.lines.saturating_add(1);
        match count.lines {
            n if n <= LINES => Admit::Write,
            n if n == LINES + 1 => Admit::Mute,
            _ => Admit::Drop,
        }
    }
}

/// Writes a report to the log and answers 204 No Content, or 204 without a line once the play
/// is over its limit, since the player has nothing to do about that.
pub async fn report(conn: &mut Connection<'_>, request: &Request) -> io::Result<bool> {
    let ctx = conn.ctx;
    let line = body::<Report>(request)
        .and_then(|Report { play, message }| ctx.web.reports.line(&play, &message, Instant::now()));
    match line {
        Ok(line) => {
            if let Some(line) = line {
                log(&line);
            }
            conn.no_content(request, "").await
        }
        Err(error) => fail(conn, request, &error).await,
    }
}

/// 8 to 64 letters, digits, `-` and `_`, as `media::hls::parse` takes in a stream's URL.
fn is_play_id(play: &str) -> bool {
    let named = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
    (8..=64).contains(&play.len()) && play.bytes().all(named)
}

fn classify_problem(message: &str) -> (PlayerProblemSeverity, PlayerProblemCategory) {
    let severity = match message.split_whitespace().next() {
        Some("fatal") => PlayerProblemSeverity::Fatal,
        Some("retried") => PlayerProblemSeverity::Retried,
        _ => PlayerProblemSeverity::Unknown,
    };
    let text = message.to_ascii_lowercase();
    let category = if text.contains("keysystem")
        || text.contains("keyload")
        || text.contains("fragdecrypt")
        || text.contains("keyerror")
    {
        PlayerProblemCategory::Key
    } else if text.contains("manifest")
        || text.contains("levelload")
        || text.contains("levelparsing")
        || text.contains("levelswitch")
        || text.contains("levelempty")
        || text.contains("audiotrack")
        || text.contains("subtitletrack")
    {
        PlayerProblemCategory::Manifest
    } else if text.contains("frag") || text.contains("segment") {
        PlayerProblemCategory::Segment
    } else if text.contains("native error")
        || text.contains("mediaerror")
        || text.contains("muxerror")
        || text.contains("buffer")
        || text.contains("mediasource")
        || text.contains("recover media")
    {
        PlayerProblemCategory::Media
    } else if text.contains("networkerror") || text.contains("http error") || text.contains("timeout") {
        PlayerProblemCategory::Network
    } else {
        PlayerProblemCategory::Other
    };
    (severity, category)
}

/// The first `MESSAGE` characters of `message`, with each control character, newlines included,
/// as a space, so one report is one line of the log.
fn one_line(message: &str) -> String {
    let kept: String = message.chars().take(MESSAGE).map(|c| if c.is_control() { ' ' } else { c }).collect();
    kept.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAY: &str = "3f9a01c2d4e5b6a7";

    #[test]
    fn a_report_is_one_line_under_its_play() {
        let reports = Reports::default();
        let line = reports.line(PLAY, "fatal mediaError: fragParsingError\nsegment 41\r\t", Instant::now());
        assert_eq!(
            line.unwrap().as_deref(),
            Some("player 3f9a01c2d4e5b6a7: fatal mediaError: fragParsingError segment 41")
        );
    }

    #[test]
    fn a_long_message_is_cut_to_500_characters() {
        let line = Reports::default().line(PLAY, &"é".repeat(800), Instant::now()).unwrap().unwrap();
        assert_eq!(line.strip_prefix("player 3f9a01c2d4e5b6a7: ").unwrap().chars().count(), 500);
    }

    #[test]
    fn a_play_id_is_8_to_64_letters_digits_dashes_and_underscores() {
        let reports = Reports::default();
        let now = Instant::now();
        assert!(reports.line("tab_1-play", "x", now).is_ok());
        let long = "a".repeat(65);
        for play in ["short", long.as_str(), "3f9a01c2 d4e5", "3f9a01c2/../x", "3f9a01c2\nd4e5"] {
            let error = reports.line(play, "x", now).unwrap_err();
            assert_eq!(error.code, ErrorCode::Usage, "{play:?}");
        }
    }

    #[test]
    fn a_play_writes_20_lines_a_minute_then_says_once_that_it_drops_the_rest() {
        let reports = Reports::default();
        let start = Instant::now();
        for n in 0..20 {
            let at = start + Duration::from_millis(n * 100);
            assert!(reports.line(PLAY, "fatal", at).unwrap().is_some(), "report {n}");
        }
        let muted = reports.line(PLAY, "fatal", start + Duration::from_secs(10)).unwrap();
        assert_eq!(
            muted.as_deref(),
            Some("player 3f9a01c2d4e5b6a7: over 20 reports in a minute, dropping the rest of this minute")
        );
        assert_eq!(reports.line(PLAY, "fatal", start + Duration::from_secs(59)).unwrap(), None);
        assert!(reports.line("another-play", "fatal", start + Duration::from_secs(59)).unwrap().is_some());
        assert!(reports.line(PLAY, "fatal", start + Duration::from_secs(60)).unwrap().is_some(), "a new minute");
    }

    #[test]
    fn player_reports_map_to_bounded_severity_and_category() {
        let classify = |message| {
            let (severity, category) = classify_problem(message);
            (severity.as_str(), category.as_str())
        };
        assert_eq!(classify("fatal mediaError fragParsingError: no moof (segment 41)"), ("fatal", "segment"));
        assert_eq!(classify("retried networkError manifestLoadError: HTTP Error 503"), ("retried", "manifest"));
        assert_eq!(classify("fatal networkError keyLoadError: HTTP Error 403"), ("fatal", "key"));
        assert_eq!(classify("retried networkError fragLoadError: HTTP Error 503 (segment 7)"), ("retried", "segment"));
        assert_eq!(classify("fatal networkError levelLoadError: HTTP Error 500"), ("fatal", "manifest"));
        assert_eq!(classify("fatal mediaError bufferAppendError: bad"), ("fatal", "media"));
        assert_eq!(classify("fatal networkError manifestLoadError at /api/x"), ("fatal", "manifest"));
        assert_eq!(classify("fatal otherError internalException: boom"), ("fatal", "other"));
        assert_eq!(classify("audio to stream 2"), ("unknown", "other"));
    }

    #[test]
    fn quiet_plays_are_forgotten_and_the_count_of_plays_stays_bounded() {
        let reports = Reports::default();
        let start = Instant::now();
        for n in 0..PLAYS + 10 {
            reports.line(&format!("play-{n:06}"), "x", start).unwrap();
        }
        assert_eq!(reports.plays.lock().expect("no holder panics").len(), PLAYS);
        reports.line(PLAY, "x", start + IDLE).unwrap();
        assert_eq!(reports.plays.lock().expect("no holder panics").len(), 1);
    }
}
