//! `GET /api/admin/watch-time?range=7d|30d|90d|year&offset=<minutes>&person=<name>`: the time
//! watched in a range, for the admin page's Watching section. Days, weeks, months and hours are
//! the browser's, `offset` minutes east of UTC. With `person`, every figure is theirs.
//!
//! One offset holds for the whole range, so across a daylight-saving change the hours on the
//! other side of it are off by one.

use std::collections::{HashMap, HashSet};

use serde::Serialize;
use serde_json::Value;
use torrential_core::units::civil_from_days;
use torrential_core::{Error, ErrorCode, VideoRef};

use super::super::accounts::UserId;
use super::super::ctx::Ctx;
use super::super::http::Request;
use super::super::owner::Command;
use super::super::titles::watch_time::Hour;
use super::{number, users, value};

pub(super) const DAY: i64 = 86_400;
/// Titles listed under What was watched.
const TOP: usize = 5;

#[derive(Serialize)]
#[serde(tag = "tracking", rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "WatchTime"))]
pub(super) enum Report {
    /// `telemetry.watch_time: false` in config.yaml.
    Off,
    On {
        /// Each day of 7 or 30 days, week of 13 weeks, or month of 12 months, oldest first.
        buckets: Vec<Bucket>,
        /// The whole range's.
        kinds: Kinds,
        /// Percent more or less than in as long a time before the range, unless that has no watch
        /// time.
        #[serde(skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        change: Option<f64>,
        /// Hours a day, over the days of the range so far.
        per_day: f64,
        /// Hours in each hour of each weekday from midnight, Monday first.
        heat: Vec<Vec<f64>>,
        /// The 2 hours in a row with the most watch time, unless there is none.
        #[serde(skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        busiest: Option<Busiest>,
        /// The films, series and link plays watched most, most first.
        titles: Vec<TopTitle>,
        /// Films, episodes and link plays watched in the range, each counted once a person.
        started: u32,
        /// Films and episodes last left in the credits in the range, each counted once a person.
        finished: u32,
        /// Everyone who watched in the range, whoever `person` is.
        watching: u32,
        /// With `person`: their percent of everyone's time.
        #[serde(skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        share: Option<f64>,
    },
}

#[derive(Serialize, Debug, PartialEq)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(super) struct Bucket {
    /// Unix seconds at its first local midnight.
    start: i64,
    hours: Kinds,
    /// With `person`: everyone's hours, theirs included.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    everyone: Option<f64>,
}

/// Hours of titles from the catalog, of magnet links, and in incognito.
#[derive(Serialize, Default, Debug, PartialEq, Clone, Copy)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(super) struct Kinds {
    title: f64,
    link: f64,
    incognito: f64,
}

impl Kinds {
    fn add(&mut self, kind: &str, hours: f64) {
        match kind {
            "title" => self.title += hours,
            "link" => self.link += hours,
            _ => self.incognito += hours,
        }
    }

    fn sum(self) -> f64 {
        self.title + self.link + self.incognito
    }
}

#[derive(Serialize, Debug, PartialEq)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(super) struct Busiest {
    /// 0 is Monday.
    weekday: u8,
    /// The first of the 2 hours, from 0 at midnight. At 23 the second is the next day's first.
    hour: u8,
}

#[derive(Serialize, Debug, PartialEq)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(super) struct TopTitle {
    /// From the catalog, with the year, or its IMDb ID when the catalog has none. A link play's
    /// download's name, or its infohash once the download is gone.
    name: String,
    kind: TopKind,
    /// The series' episodes watched.
    episodes: u32,
    people: u32,
    hours: f64,
}

#[derive(Serialize, Debug, PartialEq, Clone, Copy)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(super) enum TopKind {
    Film,
    Series,
    Link,
}

pub(super) async fn report(ctx: &Ctx, request: &Request) -> Result<Value, Error> {
    let watch_time = &ctx.titles.watch_time;
    if !watch_time.on() {
        return value(Report::Off);
    }
    let span = Span::parse(request, torrential_core::time::now())?;
    let person = request.param("person").map(|name| users::named(ctx, &name)).transpose()?.map(|user| user.id);
    let rows = watch_time.rows(span.before(), span.end())?;
    let Tally { buckets, kinds, change, heat, busiest, mut titles, watching, share } =
        tally(&span, &rows, person.as_ref());
    name(ctx, &mut titles).await?;
    let started = watch_time.started(span.start(), span.end(), person.as_ref())?;
    let finished = ctx.history.finished(span.start(), span.end())?;
    let finished = match &person {
        Some(person) => finished.get(person).copied().unwrap_or(0),
        None => finished.values().sum(),
    };
    value(Report::On {
        buckets,
        kinds,
        change,
        per_day: kinds.sum() / span.days() as f64,
        heat,
        busiest,
        titles,
        started,
        finished,
        watching,
        share,
    })
}

/// The `range` and `offset` of an admin request: its buckets, as the local days each starts on
/// and the day after the last.
pub(super) struct Span {
    edges: Vec<i64>,
    /// The browser's seconds east of UTC.
    shift: i64,
    now: i64,
}

impl Span {
    /// Reads `range`, 30 days unless given, and `offset`, 0 unless given, at `now`.
    pub(super) fn parse(request: &Request, now: i64) -> Result<Self, Error> {
        Self::new(request.param("range").as_deref(), number(request, "offset")?.unwrap_or(0), now)
    }

    pub(super) fn new(range: Option<&str>, offset: i64, now: i64) -> Result<Self, Error> {
        if offset.abs() > 18 * 60 {
            return Err(Error::new(ErrorCode::Usage, format!("offset={offset} is not minutes from UTC")));
        }
        let shift = offset * 60;
        let today = (now + shift).div_euclid(DAY);
        let edges = match range {
            Some("7d") => (today - 6..=today + 1).collect(),
            None | Some("30d") => (today - 29..=today + 1).collect(),
            Some("90d") => {
                let monday = today - (today + 3).rem_euclid(7);
                (-12..=1).map(|week| monday + week * 7).collect()
            }
            Some("year") => months(today),
            Some(other) => {
                return Err(Error::new(ErrorCode::Usage, format!("range={other} is not 7d, 30d, 90d or year")));
            }
        };
        Ok(Self { edges, shift, now })
    }

    /// Unix seconds at the start of the local day `day`.
    pub(super) fn utc(&self, day: i64) -> i64 {
        day * DAY - self.shift
    }

    /// Unix seconds at the range's first midnight.
    pub(super) fn start(&self) -> i64 {
        self.utc(self.edges[0])
    }

    /// Unix seconds at the midnight after the range's last day.
    pub(super) fn end(&self) -> i64 {
        self.utc(self.edges[self.edges.len() - 1])
    }

    /// The start of the time before the range that is as long as the range so far.
    pub(super) fn before(&self) -> i64 {
        2 * self.start() - self.now
    }

    /// The range's days so far, today included.
    pub(super) fn days(&self) -> i64 {
        self.today() - self.edges[0] + 1
    }

    /// The local day it is, counted from January 1 1970.
    pub(super) fn today(&self) -> i64 {
        (self.now + self.shift).div_euclid(DAY)
    }

    /// The local day `at`, in Unix seconds, falls on.
    pub(super) fn day(&self, at: i64) -> i64 {
        (at + self.shift).div_euclid(DAY)
    }

    /// The bucket of the local day `day`, if the range has it.
    pub(super) fn bucket(&self, day: i64) -> Option<usize> {
        let after = self.edges.partition_point(|&edge| edge <= day);
        (1..self.edges.len()).contains(&after).then(|| after - 1)
    }
}

/// The first days of the 12 months to `today`'s, and of the month after.
fn months(today: i64) -> Vec<i64> {
    let first = |day: i64| day - i64::from(civil_from_days(day).2) + 1;
    let mut edges = vec![first(first(today) + 31)];
    for _ in 0..12 {
        edges.push(first(edges[edges.len() - 1] - 1));
    }
    edges.reverse();
    edges
}

/// Every figure of a report that comes from the hours watched.
#[derive(Debug)]
struct Tally {
    buckets: Vec<Bucket>,
    kinds: Kinds,
    change: Option<f64>,
    heat: Vec<Vec<f64>>,
    busiest: Option<Busiest>,
    /// Named by their IMDb ID or infohash until [`name`] looks them up.
    titles: Vec<TopTitle>,
    watching: u32,
    share: Option<f64>,
}

/// A film, series or link play's watch time, as it adds up.
struct Played<'a> {
    kind: TopKind,
    videos: HashSet<&'a str>,
    people: HashSet<&'a UserId>,
    hours: f64,
}

/// Adds up `rows`, from the start of [`Span::before`], for `person` or everyone.
fn tally(span: &Span, rows: &[Hour], person: Option<&UserId>) -> Tally {
    let n = span.edges.len() - 1;
    let mine = |user: &UserId| person.is_none_or(|person| person == user);
    let mut hours = vec![Kinds::default(); n];
    let mut kinds = Kinds::default();
    let mut everyone = vec![0.0; n];
    let mut heat = vec![vec![0.0; 24]; 7];
    let mut before = 0.0;
    let mut watchers = HashSet::new();
    let mut played: HashMap<&str, Played> = HashMap::new();
    for row in rows {
        let amount = row.seconds / 3600.0;
        let day = span.day(row.hour);
        let Some(bucket) = (row.hour >= span.start()).then(|| span.bucket(day)).flatten() else {
            if mine(&row.user) && (span.before()..span.start()).contains(&row.hour) {
                before += amount;
            }
            continue;
        };
        everyone[bucket] += amount;
        watchers.insert(&row.user);
        if !mine(&row.user) {
            continue;
        }
        hours[bucket].add(&row.kind, amount);
        kinds.add(&row.kind, amount);
        heat[(day + 3).rem_euclid(7) as usize][((row.hour - span.utc(day)) / 3600) as usize] += amount;
        // A `VideoRef` is the title's ID, then `:season:episode` for an episode.
        let (key, kind) = match (row.kind.as_str(), row.video.split_once(':')) {
            ("title", Some((title, _))) => (title, TopKind::Series),
            ("title", None) => (row.video.as_str(), TopKind::Film),
            ("link", _) => (row.video.as_str(), TopKind::Link),
            _ => continue,
        };
        let entry = played.entry(key).or_insert_with(|| Played {
            kind,
            videos: HashSet::new(),
            people: HashSet::new(),
            hours: 0.0,
        });
        entry.videos.insert(&row.video);
        entry.people.insert(&row.user);
        entry.hours += amount;
    }
    let (total, all): (f64, f64) = (kinds.sum(), everyone.iter().sum());
    let mut titles: Vec<TopTitle> = played
        .into_iter()
        .map(|(key, played)| TopTitle {
            name: key.to_string(),
            kind: played.kind,
            episodes: if played.kind == TopKind::Series { played.videos.len() as u32 } else { 0 },
            people: played.people.len() as u32,
            hours: played.hours,
        })
        .collect();
    titles.sort_by(|a, b| b.hours.total_cmp(&a.hours).then_with(|| a.name.cmp(&b.name)));
    titles.truncate(TOP);
    Tally {
        buckets: (0..n)
            .map(|i| Bucket {
                start: span.utc(span.edges[i]),
                hours: hours[i],
                everyone: person.is_some().then_some(everyone[i]),
            })
            .collect(),
        kinds,
        change: (before > 0.0).then(|| (total - before) / before * 100.0),
        busiest: busiest(&heat),
        heat,
        titles,
        watching: watchers.len() as u32,
        share: person.and((all > 0.0).then(|| total / all * 100.0)),
    }
}

/// The weekday and hour that start the 2 hours in a row with the most of `heat`, the earliest of
/// any tie.
fn busiest(heat: &[Vec<f64>]) -> Option<Busiest> {
    let at = |cell: usize| heat[cell / 24 % 7][cell % 24];
    let most = (0..7 * 24).map(|cell| (cell, at(cell) + at(cell + 1))).fold(None, |most, (cell, sum)| match most {
        Some((_, top)) if top >= sum => most,
        _ => Some((cell, sum)),
    })?;
    (most.1 > 0.0).then(|| Busiest { weekday: (most.0 / 24) as u8, hour: (most.0 % 24) as u8 })
}

/// Names each of `titles`: a film or series as [`Titles::names`] does, a link play by its
/// download's name.
///
/// [`Titles::names`]: super::super::titles::Titles::names
async fn name(ctx: &Ctx, titles: &mut [TopTitle]) -> Result<(), Error> {
    let jobs = match titles.iter().any(|title| title.kind == TopKind::Link) {
        true => ctx.owner.ask(|reply| Command::Status { refs: Vec::new(), reply }).await?,
        false => Vec::new(),
    };
    let videos = titles.iter().filter(|title| title.kind != TopKind::Link).filter_map(|title| title.name.parse().ok());
    let names = ctx.titles.names(videos.collect::<Vec<VideoRef>>()).await;
    for title in titles {
        let found = match title.kind {
            TopKind::Link => jobs.iter().find(|job| job.id.to_hex() == title.name).and_then(|job| job.name.clone()),
            TopKind::Film | TopKind::Series => {
                title.name.parse::<VideoRef>().ok().and_then(|video| names.get(&video).cloned())
            }
        };
        if let Some(found) = found {
            title.name = found;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tuesday, December 8 2026, at 3 pm in New York, 5 hours behind UTC.
    const NOW: i64 = 1_796_760_000;
    const NEW_YORK: i64 = -300;
    const HOUR: i64 = 3600;

    fn hour(user: &str, hour: i64, video: &str, kind: &str, seconds: f64) -> Hour {
        Hour { user: UserId::from(user), hour, video: video.into(), kind: kind.into(), seconds }
    }

    fn starts(range: &str) -> Vec<i64> {
        let span = Span::new(Some(range), NEW_YORK, NOW).unwrap();
        tally(&span, &[], None).buckets.iter().map(|bucket| bucket.start).collect()
    }

    /// The bucket that `at`, a UTC hour, counts in, and the cell of the heat map.
    fn placed(range: &str, at: i64) -> (usize, (usize, usize)) {
        let span = Span::new(Some(range), NEW_YORK, NOW).unwrap();
        let report = tally(&span, &[hour("ada", at, "tt0063350", "title", 1800.0)], None);
        let bucket = report.buckets.iter().position(|bucket| bucket.hours.title > 0.0).unwrap();
        let day = report.heat.iter().position(|day| day.iter().any(|&h| h > 0.0)).unwrap();
        (bucket, (day, report.heat[day].iter().position(|&h| h > 0.0).unwrap()))
    }

    #[test]
    fn each_range_has_its_days_weeks_or_months_from_the_browsers_midnights() {
        // Local midnights, 5:00 UTC.
        let (dec_2, nov_9, sep_14, jan_1) = (1_796_187_600, 1_794_200_400, 1_789_362_000, 1_767_243_600);
        let days = |first: i64, n: i64| (0..n).map(|i| first + i * 24 * HOUR).collect::<Vec<_>>();
        assert_eq!(starts("7d"), days(dec_2, 7));
        assert_eq!(starts("30d"), days(nov_9, 30));
        assert_eq!(starts("90d"), (0..13).map(|i| sep_14 + i * 7 * 24 * HOUR).collect::<Vec<_>>());
        let year = starts("year");
        assert_eq!((year.len(), year[0], year[11]), (12, jan_1, 1_796_101_200), "Jan 1 to Dec 1");
    }

    #[test]
    fn an_hour_counts_on_the_browsers_day_and_weekday() {
        // 3:00 UTC on Tuesday, December 8 is 10 pm on Monday, December 7 in New York.
        let monday_night = 1_796_698_800;
        assert_eq!(placed("7d", monday_night), (5, (0, 22)));
        assert_eq!(placed("30d", monday_night), (28, (0, 22)));
        // 3:00 UTC on Monday, December 7 is Sunday night, the week before.
        assert_eq!(placed("90d", monday_night - 24 * HOUR), (11, (6, 22)));
        // 3:00 UTC on December 1 is still November.
        assert_eq!(placed("year", 1_796_094_000), (10, (0, 22)));
    }

    #[test]
    fn a_half_hour_offset_moves_the_midnights_with_it() {
        let span = Span::new(Some("7d"), 330, NOW).unwrap();
        // It is 1:30 am on Wednesday, December 9 in India, a day that began at 6:30 pm UTC.
        assert_eq!(span.utc(span.edges[6]), 1_796_754_600);
        assert_eq!(span.days(), 7);
    }

    #[test]
    fn change_compares_as_long_a_time_before_the_range() {
        let span = Span::new(Some("7d"), NEW_YORK, NOW).unwrap();
        let rows = [
            hour("ada", span.start(), "tt0063350", "title", 3600.0),
            hour("ada", span.start() - HOUR, "tt0063350", "title", 1800.0),
            hour("ada", span.before() - HOUR, "tt0063350", "title", 3600.0),
        ];
        assert_eq!(tally(&span, &rows, None).change, Some(100.0));
        assert_eq!(tally(&span, &rows[..1], None).change, None, "none before");
    }

    #[test]
    fn a_person_filters_every_figure() {
        let span = Span::new(Some("7d"), NEW_YORK, NOW).unwrap();
        let tuesday = span.start() + 6 * 24 * HOUR + 10 * HOUR;
        let link = "07".repeat(20);
        let rows = [
            hour("ada", tuesday, "tt9999901:1:1", "title", 3600.0),
            hour("ada", tuesday + HOUR, "tt9999901:1:2", "title", 1800.0),
            hour("ada", tuesday - 24 * HOUR, "", "incognito", 1800.0),
            hour("bo", tuesday, "tt9999901:1:1", "title", 3600.0),
            hour("bo", tuesday - 48 * HOUR, &link, "link", 7200.0),
            hour("bo", tuesday - 2 * 24 * HOUR - HOUR, "tt0063350", "title", 1800.0),
            hour("bo", span.before(), "tt0063350", "title", 3600.0),
        ];
        let everyone = tally(&span, &rows, None);
        let ada = tally(&span, &rows, Some(&UserId::from("ada")));

        assert_eq!(everyone.kinds, Kinds { title: 3.0, link: 2.0, incognito: 0.5 });
        assert_eq!(ada.kinds, Kinds { title: 1.5, link: 0.0, incognito: 0.5 });
        assert_eq!(everyone.change, Some(450.0));
        assert_eq!(ada.change, None, "Ada watched nothing before");
        assert_eq!((everyone.share, ada.share), (None, Some(4.0 / 11.0 * 100.0)));
        assert_eq!((everyone.watching, ada.watching), (2, 2));

        let last = |tally: &Tally| (tally.buckets[6].hours.sum(), tally.buckets[6].everyone);
        assert_eq!(last(&everyone), (2.5, None));
        assert_eq!(last(&ada), (1.5, Some(2.5)));
        assert_eq!(ada.buckets[5].hours, Kinds { incognito: 0.5, ..Kinds::default() });
        assert_eq!(ada.buckets[4].everyone, Some(2.5), "Bo's link and film, though Ada watched nothing");

        let heat = |tally: &Tally| tally.heat.iter().flatten().sum::<f64>();
        assert_eq!((heat(&everyone), heat(&ada)), (5.5, 2.0));
        assert_eq!(everyone.busiest, Some(Busiest { weekday: 1, hour: 10 }), "ties Sunday at 9, and comes first");
        assert_eq!(ada.busiest, Some(Busiest { weekday: 1, hour: 10 }));

        let titles = |tally: &Tally| {
            tally.titles.iter().map(|t| (t.name.clone(), t.kind, t.episodes, t.people, t.hours)).collect::<Vec<_>>()
        };
        assert_eq!(
            titles(&everyone),
            [
                ("tt9999901".into(), TopKind::Series, 2, 2, 2.5),
                (link.clone(), TopKind::Link, 0, 1, 2.0),
                ("tt0063350".into(), TopKind::Film, 0, 1, 0.5),
            ]
        );
        assert_eq!(titles(&ada), [("tt9999901".into(), TopKind::Series, 2, 1, 1.5)]);
    }

    #[test]
    fn the_busiest_two_hours_may_run_past_midnight_into_monday() {
        let mut heat = vec![vec![0.0; 24]; 7];
        heat[6][23] = 1.0;
        heat[0][0] = 1.0;
        heat[3][12] = 1.5;
        assert_eq!(busiest(&heat), Some(Busiest { weekday: 6, hour: 23 }));
        assert_eq!(busiest(&vec![vec![0.0; 24]; 7]), None);
    }

    #[test]
    fn only_the_four_ranges_and_offsets_within_a_day_are_taken() {
        assert_eq!(Span::new(Some("4w"), 0, NOW).err().map(|e| e.code), Some(ErrorCode::Usage));
        assert_eq!(Span::new(Some("7d"), 19 * 60, NOW).err().map(|e| e.code), Some(ErrorCode::Usage));
        assert_eq!(Span::new(None, 0, NOW).unwrap().edges.len(), 31, "30 days by default");
    }
}
