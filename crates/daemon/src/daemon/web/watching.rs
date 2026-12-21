//! `GET /api/admin/watching?range=24h|7d|30d|90d&offset=<minutes east of UTC>`: the time watched
//! in a range, for the admin page's Watching and Most watched sections.

use serde::Serialize;
use serde_json::Value;
use torrential_core::Error;

use super::super::ctx::Ctx;
use super::super::http::Request;
use super::value;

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

/// `GET /api/admin/watching`.
pub(super) fn report(ctx: &Ctx, request: &Request) -> Result<Value, Error> {
    let _ = (ctx, request);
    value(WatchReport::On { buckets: Vec::new(), hours: 0.0, change: None, today: 0.0, top: Vec::new() })
}
