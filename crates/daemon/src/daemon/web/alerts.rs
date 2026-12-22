//! `GET /api/admin/alerts` and `POST /api/admin/alerts/dismiss`: who has had too many wrong
//! passwords, for the admin page's Needs a look section.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use torrential_core::Error;
use torrential_core::time::now;

use super::super::accounts::wrong_passwords::Alert as Stored;
use super::super::ctx::Ctx;
use super::value;

/// One person's wrong passwords that need a look.
#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "WrongPasswords"))]
pub(super) struct Alert {
    id: String,
    person: String,
    count: u32,
    first: i64,
    last: i64,
    /// The address most of them came from.
    from: Option<String>,
    /// They came from more than one address.
    several: bool,
    /// One of these addresses signed in as this person afterwards.
    got_in: bool,
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(super) struct Alerts {
    wrong_passwords: Vec<Alert>,
}

/// The body and answer of `POST /api/admin/alerts/dismiss`.
#[derive(Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(super) struct DismissAlert {
    id: String,
}

impl From<Stored> for Alert {
    fn from(alert: Stored) -> Self {
        Self {
            id: alert.id,
            person: alert.person,
            count: alert.count,
            first: alert.first,
            last: alert.last,
            from: alert.from,
            several: alert.several,
            got_in: alert.got_in,
        }
    }
}

/// `GET /api/admin/alerts`.
pub(super) fn alerts(ctx: &Ctx) -> Result<Value, Error> {
    let found = ctx.accounts.wrong_passwords().alerts(now())?;
    value(Alerts { wrong_passwords: found.into_iter().map(Alert::from).collect() })
}

/// `POST /api/admin/alerts/dismiss`: dismisses one alert.
pub(super) fn dismiss(ctx: &Ctx, request: DismissAlert) -> Result<Value, Error> {
    ctx.accounts.wrong_passwords().dismiss(&request.id, now())?;
    alerts(ctx)
}
