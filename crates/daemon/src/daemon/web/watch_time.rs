//! `GET /api/admin/watch-time?range=4w|12w|year&offset=<minutes>`: the hours watched in a range,
//! by person, for the admin page. Days and weeks are the browser's, `offset` minutes east of UTC.

use std::collections::HashMap;

use serde::Serialize;
use serde_json::Value;
use torrential_core::units::civil_from_days;
use torrential_core::{Error, ErrorCode};

use super::super::accounts::{Role, UserId};
use super::super::ctx::Ctx;
use super::super::http::Request;
use super::{number, value};

const DAY: i64 = 86_400;
const PARTS: [Part; 4] = [Part::Morning, Part::Afternoon, Part::Evening, Part::Night];

#[derive(Serialize)]
#[serde(tag = "tracking", rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "WatchTime"))]
pub(super) enum Report {
    /// `telemetry.watch_time: false` in config.yaml.
    Off,
    On {
        /// Each day of 4 weeks, week of 12 weeks, or month of a year, oldest first.
        buckets: Vec<Bucket>,
        total: Total,
        per_day: f64,
        busiest: Option<Busiest>,
        /// Films, episodes and link plays watched in the range.
        started: u32,
        /// Of those, the ones last left within 5% of their end.
        finished: u32,
        /// Everyone, in the order they were added.
        people: Vec<Watcher>,
    },
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(super) struct Bucket {
    /// Unix seconds at its first local midnight.
    start: i64,
    /// Each person's, in the order of `people`.
    hours: Vec<f64>,
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(super) struct Total {
    hours: f64,
    /// Percent more or less than in the range before, unless that has no watch time.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    change: Option<f64>,
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(super) struct Busiest {
    /// 0 is Monday.
    weekday: usize,
    part: Part,
}

/// Morning from 5:00, afternoon from 12:00, evening from 17:00, and night from 22:00.
#[derive(Serialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(super) enum Part {
    Morning,
    Afternoon,
    Evening,
    Night,
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(super) struct Watcher {
    name: String,
    role: Role,
    hours: f64,
    /// The hours of each week of the range, oldest first.
    trend: Vec<f64>,
}

pub(super) fn report(ctx: &Ctx, request: &Request) -> Result<Value, Error> {
    let watch_time = &ctx.titles.watch_time;
    if !watch_time.on() {
        return value(Report::Off);
    }
    let range = request.param("range");
    let offset = number::<i64>(request, "offset")?.unwrap_or(0);
    if offset.abs() > 18 * 60 {
        return Err(Error::new(ErrorCode::Usage, format!("offset={offset} is not minutes from UTC")));
    }
    let (now, shift) = (torrential_core::time::now(), offset * 60);
    let today = (now + shift).div_euclid(DAY);
    let edges: Vec<i64> = match range.as_deref() {
        None | Some("4w") => (today - 55..=today + 1).collect(),
        Some("12w") => {
            let monday = today - (today + 3).rem_euclid(7);
            (-23..=1).map(|week| monday + week * 7).collect()
        }
        Some("year") => months(today),
        Some(other) => return Err(Error::new(ErrorCode::Usage, format!("range={other} is not 4w, 12w or year"))),
    };
    let n = edges.len() / 2;
    let utc = |day: i64| day * DAY - shift;
    let users = ctx.accounts.users(now)?;
    let place: HashMap<&UserId, usize> = users.iter().enumerate().map(|(i, (user, _))| (&user.id, i)).collect();
    let mut buckets = vec![vec![0.0; users.len()]; n];
    let mut trends = vec![vec![0.0; ((today - edges[n]) / 7 + 1) as usize]; users.len()];
    let (mut before, mut cells) = (0.0, [0.0; 28]);
    for (user, hour, seconds) in watch_time.hours(utc(edges[0]), utc(edges[2 * n]))? {
        let Some(&person) = place.get(&user) else { continue };
        let local = hour + shift;
        let day = local.div_euclid(DAY);
        let (bucket, hours) = (edges.partition_point(|&edge| edge <= day) - 1, seconds / 3600.0);
        if bucket < n {
            before += hours;
            continue;
        }
        buckets[bucket - n][person] += hours;
        let part = match local.rem_euclid(DAY) / 3600 {
            5..12 => 0,
            12..17 => 1,
            17..22 => 2,
            _ => 3,
        };
        cells[(day + 3).rem_euclid(7) as usize * 4 + part] += hours;
        if let Some(week) = trends[person].get_mut(((day - edges[n]) / 7) as usize) {
            *week += hours;
        }
    }
    let total: f64 = buckets.iter().flatten().sum();
    let busiest = (total > 0.0).then(|| {
        let cell = (0..cells.len()).max_by(|&a, &b| cells[a].total_cmp(&cells[b])).unwrap_or_default();
        Busiest { weekday: cell / 4, part: PARTS[cell % 4] }
    });
    let (started, finished) = watch_time.videos(utc(edges[n]), utc(edges[2 * n]))?;
    let people = users
        .into_iter()
        .zip(trends)
        .enumerate()
        .map(|(i, ((user, _), trend))| Watcher {
            name: user.name,
            role: user.role,
            hours: buckets.iter().map(|hours| hours[i]).sum(),
            trend,
        })
        .collect();
    value(Report::On {
        buckets: edges[n..2 * n].iter().zip(buckets).map(|(&day, hours)| Bucket { start: utc(day), hours }).collect(),
        total: Total { hours: total, change: (before > 0.0).then(|| (total - before) / before * 100.0) },
        per_day: total / (today - edges[n] + 1) as f64,
        busiest,
        started,
        finished,
        people,
    })
}

/// The first days of the 24 months to `today`'s, and of the month after.
fn months(today: i64) -> Vec<i64> {
    let first = |day: i64| day - i64::from(civil_from_days(day).2) + 1;
    let mut edges = vec![first(first(today) + 31)];
    for _ in 0..24 {
        edges.push(first(edges[edges.len() - 1] - 1));
    }
    edges.reverse();
    edges
}
