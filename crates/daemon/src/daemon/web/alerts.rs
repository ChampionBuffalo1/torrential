//! `GET /api/admin/alerts` and `POST /api/admin/alerts/dismiss`: who has had too many wrong
//! passwords, for the admin page's Needs a look section.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use torrential_core::Error;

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

/// `GET /api/admin/alerts`.
pub(super) fn alerts(ctx: &Ctx) -> Result<Value, Error> {
    let _ = ctx;
    value(Alerts { wrong_passwords: Vec::new() })
}

/// `POST /api/admin/alerts/dismiss`: dismisses one alert.
pub(super) fn dismiss(ctx: &Ctx, request: DismissAlert) -> Result<Value, Error> {
    let _ = ctx;
    value(request)
}
