//! `GET /api/admin/watching?range=24h|7d|30d|90d&offset=<minutes east of UTC>`: the time watched
//! in a range, for the admin page's Watching and Most watched sections.
//!
//! `24h` has 24 hourly buckets ending with this local hour, the others a local day or week each.
//! One offset holds for the whole range, as in `admin/watch-time`.

use std::collections::{HashMap, HashSet};

use serde::Serialize;
use serde_json::Value;
use torrential_core::{Error, ErrorCode, VideoRef};

use super::super::accounts::UserId;
use super::super::ctx::Ctx;
use super::super::http::Request;
use super::super::titles::watch_time::Hour;
use super::watch_time::{DAY, Span};
use super::{number, value};

const HOUR: i64 = 3600;
/// Titles listed under Most watched.
const TOP: usize = 5;

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(super) struct WatchBucket {
    start: i64,
    hours: f64,
}

#[derive(Serialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub(super) enum WatchKind {
    Film,
    Series,
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(super) struct WatchTop {
    title: Option<String>,
    #[cfg_attr(test, ts(type = "\"film\" | \"series\""))]
    kind: WatchKind,
    name: String,
    hours: f64,
    people: u32,
}

/// `GET /api/admin/watching`.
#[derive(Serialize)]
#[serde(tag = "tracking", rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "WatchReport"))]
pub(super) enum WatchReport {
    Off,
    On {
        /// Hours for 24h, days for 7d and 30d, weeks for 90d. Oldest first, zeros included.
        #[cfg_attr(test, ts(inline))]
        buckets: Vec<WatchBucket>,
        hours: f64,
        /// Percent against the same span before it, or null when that span has none.
        change: Option<f64>,
        /// Hours since local midnight, whatever the range.
        today: f64,
        #[cfg_attr(test, ts(inline))]
        top: Vec<WatchTop>,
    },
}

/// The range, in the browser's offset, as bucket starts and the local midnight of today.
struct Window {
    kind: Kind,
    start: i64,
    end: i64,
    midnight: i64,
}

enum Kind {
    Hours {
        /// The local hour index of the first bucket.
        first: i64,
        /// The browser's seconds east of UTC.
        shift: i64,
    },
    Days {
        span: Span,
        /// Days each bucket covers: 1 for 7d and 30d, 7 for 90d.
        step: i64,
    },
}

impl Window {
    /// Reads `range`, 30 days unless given, and `offset`, 0 unless given, at `now`.
    fn parse(request: &Request, now: i64) -> Result<Self, Error> {
        let range = request.param("range");
        let offset = number::<i64>(request, "offset")?.unwrap_or(0);
        Self::new(range.as_deref(), offset, now)
    }

    fn new(range: Option<&str>, offset: i64, now: i64) -> Result<Self, Error> {
        if offset.abs() > 18 * 60 {
            return Err(Error::new(ErrorCode::Usage, format!("offset={offset} is not minutes from UTC")));
        }
        match range {
            Some("24h") => {
                let shift = offset * 60;
                let first = (now + shift).div_euclid(HOUR) - 23;
                let day = (now + shift).div_euclid(DAY);
                Ok(Self {
                    kind: Kind::Hours { first, shift },
                    start: first * HOUR - shift,
                    end: (first + 24) * HOUR - shift,
                    midnight: day * DAY - shift,
                })
            }
            None => Ok(Self::days(Span::new(None, offset, now)?, 1)),
            Some("7d") => Ok(Self::days(Span::new(Some("7d"), offset, now)?, 1)),
            Some("30d") => Ok(Self::days(Span::new(Some("30d"), offset, now)?, 1)),
            Some("90d") => Ok(Self::days(Span::new(Some("90d"), offset, now)?, 7)),
            Some(other) => Err(Error::new(ErrorCode::Usage, format!("range={other} is not 24h, 7d, 30d or 90d"))),
        }
    }

    fn days(span: Span, step: i64) -> Self {
        Self { start: span.start(), end: span.end(), midnight: span.utc(span.today()), kind: Kind::Days { span, step } }
    }

    fn len(&self) -> usize {
        match &self.kind {
            Kind::Hours { .. } => 24,
            Kind::Days { span, step } => ((span.end() - span.start()) / (DAY * step)) as usize,
        }
    }

    fn start(&self, index: usize) -> i64 {
        match &self.kind {
            Kind::Hours { first, shift } => (first + index as i64) * HOUR - shift,
            Kind::Days { step, .. } => self.start + index as i64 * DAY * step,
        }
    }

    fn bucket(&self, hour: i64) -> Option<usize> {
        if !(self.start..self.end).contains(&hour) {
            return None;
        }
        match &self.kind {
            Kind::Hours { first, shift } => {
                let local = (hour + shift).div_euclid(HOUR) - first;
                usize::try_from(local).ok().filter(|&index| index < 24)
            }
            Kind::Days { span, .. } => span.bucket(span.day(hour)),
        }
    }

    /// The start of the span of the same length just before this one.
    fn before(&self) -> i64 {
        self.start - (self.end - self.start)
    }
}

struct Played<'a> {
    kind: WatchKind,
    people: HashSet<&'a UserId>,
    hours: f64,
}

/// What was watched in `rows`, which run from [`Window::before`] to the end of `window`.
fn summarize(window: &Window, rows: &[Hour]) -> WatchReport {
    let count = window.len();
    let mut hours = vec![0.0; count];
    let mut played: HashMap<&str, Played> = HashMap::new();
    let (mut total, mut before, mut today) = (0.0, 0.0, 0.0);
    for row in rows {
        let amount = row.seconds / HOUR as f64;
        if let Some(index) = window.bucket(row.hour) {
            hours[index] += amount;
            total += amount;
            if row.hour >= window.midnight {
                today += amount;
            }
            let Some((key, kind)) = title_of(row) else { continue };
            let entry = played.entry(key).or_insert_with(|| Played { kind, people: HashSet::new(), hours: 0.0 });
            entry.people.insert(&row.user);
            entry.hours += amount;
        } else if row.hour >= window.before() && row.hour < window.start {
            before += amount;
        }
    }
    let mut top: Vec<WatchTop> = played
        .into_iter()
        .map(|(title, played)| WatchTop {
            title: Some(title.to_string()),
            kind: played.kind,
            name: title.to_string(),
            hours: played.hours,
            people: played.people.len() as u32,
        })
        .collect();
    top.sort_by(|a, b| b.hours.total_cmp(&a.hours).then_with(|| a.title.cmp(&b.title)));
    top.truncate(TOP);
    WatchReport::On {
        buckets: (0..count).map(|index| WatchBucket { start: window.start(index), hours: hours[index] }).collect(),
        hours: total,
        change: (before > 0.0).then(|| (total - before) / before * 100.0),
        today,
        top,
    }
}

/// The catalog title `row` counts toward, with its kind: a series by its title ID, a film by its
/// video. Link and incognito plays count in the total and not in Most watched.
fn title_of(row: &Hour) -> Option<(&str, WatchKind)> {
    if row.kind != "title" {
        return None;
    }
    Some(match row.video.split_once(':') {
        Some((title, _)) => (title, WatchKind::Series),
        None => (row.video.as_str(), WatchKind::Film),
    })
}

/// Names each of `top`: its title ID, as a film, resolves to the catalog's name for it.
fn name(ctx: &Ctx, top: &mut [WatchTop]) {
    let videos: Vec<VideoRef> = top.iter().filter_map(|title| title.title.as_deref()?.parse().ok()).collect();
    if videos.is_empty() {
        return;
    }
    // The route table calls this handler synchronously, as A1 stubbed it; blocking in place keeps
    // the multi-threaded runtime's other tasks running while the catalog answers.
    let names = tokio::task::block_in_place(|| tokio::runtime::Handle::current().block_on(ctx.titles.names(videos)));
    for title in top {
        let Some(id) = title.title.as_deref() else { continue };
        let Ok(video) = id.parse::<VideoRef>() else { continue };
        if let Some(found) = names.get(&video) {
            title.name = found.clone();
        }
    }
}

/// `GET /api/admin/watching`.
pub(super) fn report(ctx: &Ctx, request: &Request) -> Result<Value, Error> {
    let watch_time = &ctx.titles.watch_time;
    if !watch_time.on() {
        return value(WatchReport::Off);
    }
    let window = Window::parse(request, torrential_core::time::now())?;
    let rows = watch_time.rows(window.before(), window.end)?;
    let mut report = summarize(&window, &rows);
    if let WatchReport::On { top, .. } = &mut report {
        name(ctx, top);
    }
    value(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tuesday, December 8 2026, 3 pm in New York, 5 hours behind UTC.
    const NOW: i64 = 1_796_760_000;
    const NEW_YORK: i64 = -300;
    /// India, 5 hours and 30 minutes east of UTC.
    const INDIA: i64 = 330;
    const HOUR: i64 = 3600;

    fn hour(user: &str, hour: i64, video: &str, kind: &str, seconds: f64) -> Hour {
        Hour { user: UserId::from(user), hour, video: video.into(), kind: kind.into(), seconds }
    }

    fn on(window: &Window, rows: &[Hour]) -> (Vec<WatchBucket>, f64, Option<f64>, f64, Vec<WatchTop>) {
        match summarize(window, rows) {
            WatchReport::On { buckets, hours, change, today, top } => (buckets, hours, change, today, top),
            WatchReport::Off => panic!("tracking was on"),
        }
    }

    #[test]
    fn ranges_have_24_hours_7_days_30_days_and_13_weeks_at_the_browsers_offset() {
        let counts = [("24h", 24), ("7d", 7), ("30d", 30), ("90d", 13)];
        for offset in [NEW_YORK, INDIA] {
            for (range, count) in counts {
                let window = Window::new(Some(range), offset, NOW).unwrap();
                let (buckets, ..) = on(&window, &[]);
                assert_eq!(buckets.len(), count, "{range} at offset {offset}");
                let step = if range == "90d" {
                    7 * DAY
                } else if range == "24h" {
                    HOUR
                } else {
                    DAY
                };
                for pair in buckets.windows(2) {
                    assert_eq!(pair[1].start - pair[0].start, step, "{range} at offset {offset}");
                }
            }
        }
        assert_eq!(Window::new(None, 0, NOW).unwrap().len(), 30, "30 days by default");
        // The last 24h bucket is this local hour, which starts at :30 UTC in India.
        let window = Window::new(Some("24h"), INDIA, NOW).unwrap();
        let (buckets, ..) = on(&window, &[]);
        let shift = INDIA * 60;
        let local_hour = (NOW + shift).div_euclid(HOUR);
        assert_eq!(buckets[23].start, local_hour * HOUR - shift);
        assert_eq!(buckets[23].start % HOUR, 1800, "India's hours start half an hour into a UTC hour");
    }

    #[test]
    fn a_half_hour_offset_puts_hours_on_the_local_hour_and_today() {
        let window = Window::new(Some("24h"), INDIA, NOW).unwrap();
        // 18:00 UTC is 11:30 pm Tuesday in India; 19:00 UTC is 12:30 am Wednesday.
        let tuesday = 1_796_752_800;
        let wednesday = tuesday + HOUR;
        let rows =
            [hour("ada", tuesday, "tt0063350", "title", 1800.0), hour("ada", wednesday, "tt0063350", "title", 3600.0)];
        let (buckets, _, _, today, _) = on(&window, &rows);
        assert_eq!(today, 1.0, "only the Wednesday row is since local midnight");
        let placed = |start: i64| buckets.iter().find(|bucket| bucket.start == start).unwrap().hours;
        assert_eq!(placed(1_796_751_000), 0.5, "11 pm local, at 5:30 pm UTC");
        assert_eq!(placed(1_796_754_600), 1.0, "midnight local, at 6:30 pm UTC");

        let week = Window::new(Some("7d"), INDIA, NOW).unwrap();
        let (buckets, _, _, today, _) = on(&week, &rows);
        assert_eq!(today, 1.0);
        assert_eq!(buckets[6].start, 1_796_754_600, "Wednesday's local midnight");
        assert_eq!((buckets[5].hours, buckets[6].hours), (0.5, 1.0));
    }

    #[test]
    fn change_compares_with_the_span_before_and_is_null_when_it_has_none() {
        let window = Window::new(Some("7d"), NEW_YORK, NOW).unwrap();
        let current = || hour("ada", window.start, "tt0063350", "title", 3600.0);
        let (_, _, change, ..) = on(&window, &[current()]);
        assert_eq!(change, None, "nothing before the range");
        let rows = [
            current(),
            hour("ada", window.start - HOUR, "tt0063350", "title", 1800.0),
            hour("ada", window.before() - HOUR, "tt0063350", "title", 3600.0),
        ];
        let (_, _, change, ..) = on(&window, &rows);
        assert_eq!(change, Some(100.0), "half an hour before the range is ignored");
        let day = Window::new(Some("24h"), 0, NOW).unwrap();
        let rows = [
            hour("ada", day.start, "tt0063350", "title", 3600.0),
            hour("ada", day.start - HOUR, "tt0063350", "title", 1800.0),
        ];
        assert_eq!(on(&day, &rows).2, Some(100.0), "the 24 hours before");
    }

    #[test]
    fn a_series_sums_its_episodes_and_links_and_incognito_stay_only_in_the_total() {
        let window = Window::new(Some("7d"), NEW_YORK, NOW).unwrap();
        let at = window.start + 2 * DAY + 10 * HOUR;
        let link = "07".repeat(20);
        let rows = [
            hour("ada", at, "tt9999901:1:1", "title", 3600.0),
            hour("ada", at + HOUR, "tt9999901:1:2", "title", 1800.0),
            hour("bo", at, "tt9999901:1:1", "title", 3600.0),
            hour("bo", at + 2 * HOUR, &link, "link", 7200.0),
            hour("ada", at + 3 * HOUR, "", "incognito", 1800.0),
        ];
        let (_, hours, _, _, top) = on(&window, &rows);
        assert_eq!(hours, 5.0, "including the link and incognito hours");
        assert_eq!(top.len(), 1);
        assert_eq!(top[0].title.as_deref(), Some("tt9999901"));
        assert_eq!(top[0].kind, WatchKind::Series);
        assert_eq!(top[0].hours, 2.5, "both episodes");
        assert_eq!(top[0].people, 2);
    }

    #[test]
    fn top_lists_five_titles_with_their_ids_most_watched_first() {
        let window = Window::new(Some("7d"), NEW_YORK, NOW).unwrap();
        let at = window.start + HOUR;
        let rows: Vec<Hour> = (0..6)
            .map(|index| {
                let video = format!("tt000000{index}");
                hour("ada", at, &video, "title", 600.0 * f64::from(index + 1))
            })
            .collect();
        let (_, _, _, _, top) = on(&window, &rows);
        let titles: Vec<(Option<&str>, WatchKind, f64)> =
            top.iter().map(|title| (title.title.as_deref(), title.kind, title.hours)).collect();
        assert_eq!(
            titles,
            [
                (Some("tt0000005"), WatchKind::Film, 1.0),
                (Some("tt0000004"), WatchKind::Film, 5.0 / 6.0),
                (Some("tt0000003"), WatchKind::Film, 10.0 / 15.0),
                (Some("tt0000002"), WatchKind::Film, 0.5),
                (Some("tt0000001"), WatchKind::Film, 1.0 / 3.0),
            ]
        );
    }

    #[test]
    fn only_the_four_ranges_and_offsets_within_a_day_are_taken() {
        assert_eq!(Window::new(Some("4w"), 0, NOW).err().map(|e| e.code), Some(ErrorCode::Usage));
        assert_eq!(Window::new(Some("year"), 0, NOW).err().map(|e| e.code), Some(ErrorCode::Usage));
        assert_eq!(Window::new(Some("24h"), 19 * 60, NOW).err().map(|e| e.code), Some(ErrorCode::Usage));
    }
}
