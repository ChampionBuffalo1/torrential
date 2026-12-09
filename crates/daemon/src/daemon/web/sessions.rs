//! The sessions people hold open, which the admin page lists and ends.

use std::net::IpAddr;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use torrential_core::Error;
use torrential_core::time::now;

use super::super::accounts::{LiveSession, screen};
use super::super::ctx::Ctx;
use super::super::gate::Asker;
use super::super::http::Request;
use super::super::names::tailnet_range;
use super::{users, value};
use crate::log::log;

/// `GET /api/admin/sessions`.
#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(super) struct OpenSessions<'a> {
    sessions: Vec<OpenSession<'a>>,
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(super) struct OpenSession<'a> {
    id: &'a str,
    /// Whose it is.
    person: &'a str,
    /// The address of its last request.
    ip: Option<&'a str>,
    /// Where `ip` is.
    network: Option<Network>,
    /// The screen it signed in on, such as `Firefox on Linux`, from its User-Agent.
    browser: Option<String>,
    /// When it signed in.
    added_at: i64,
    /// Its last request, to the minute.
    seen_at: i64,
    /// It is the session of the browser that asks.
    this_browser: bool,
}

/// Where an address is, from the address alone: no lookup leaves the machine.
#[derive(Serialize, Clone, Copy, PartialEq, Eq, Debug)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(super) enum Network {
    /// A private, link-local or loopback address.
    Home,
    /// 100.64.0.0/10 or fd7a:115c:a1e0::/48.
    Tailscale,
    Outside,
}

/// The body of `POST /api/admin/sessions/end`.
#[derive(Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(super) struct EndSession {
    session: String,
}

/// What ending sessions answers.
#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(super) struct Ended {
    /// The browser that asked was signed out with them, so it goes to the sign-in page.
    pub(super) this_browser: bool,
}

/// The sessions still open, the last seen first: everyone's, or those of the person `person`
/// names.
pub(super) fn list(ctx: &Ctx, request: &Request, asker: &Asker) -> Result<Value, Error> {
    let user = request.param("person").map(|name| users::named(ctx, &name)).transpose()?;
    let open = ctx.accounts.sessions(user.as_ref().map(|user| &user.id), now())?;
    let sessions = open
        .iter()
        .map(|LiveSession { id, name, agent, added_at, seen_at, seen_from }| OpenSession {
            id,
            person: name,
            ip: seen_from.as_deref(),
            network: seen_from.as_deref().and_then(|ip| ip.parse().ok()).map(network),
            browser: agent.as_deref().and_then(screen),
            added_at: *added_at,
            seen_at: *seen_at,
            this_browser: asks_from(asker, id),
        })
        .collect();
    value(OpenSessions { sessions })
}

/// Ends one session. One that has ended already stays ended.
pub(super) fn end(ctx: &Ctx, EndSession { session }: EndSession, asker: &Asker) -> Result<Value, Error> {
    if let Some(name) = ctx.accounts.end(&session)? {
        log(&format!("ended a session of {name:?}"));
    }
    value(Ended { this_browser: asks_from(asker, &session) })
}

fn asks_from(asker: &Asker, session: &str) -> bool {
    matches!(asker, Asker::Signed(signed) if signed.id == session)
}

fn network(ip: IpAddr) -> Network {
    match ip.to_canonical() {
        IpAddr::V4(ip) if ip.is_private() || ip.is_link_local() || ip.is_loopback() => Network::Home,
        IpAddr::V4(ip) if tailnet_range(ip) => Network::Tailscale,
        IpAddr::V6(ip) if ip.segments()[..3] == [0xfd7a, 0x115c, 0xa1e0] => Network::Tailscale,
        IpAddr::V6(ip) if ip.is_unique_local() || ip.is_unicast_link_local() || ip.is_loopback() => Network::Home,
        _ => Network::Outside,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_home_tailscale_or_outside() {
        let at = |ip: &str| network(ip.parse().unwrap());
        for home in ["10.0.0.4", "172.16.0.1", "172.31.255.254", "192.168.1.20", "169.254.3.3", "127.0.0.1"] {
            assert_eq!(at(home), Network::Home, "{home}");
        }
        for home in ["::1", "fd12:3456::1", "fe80::1c2b:3cff:fe4d:5e6f", "::ffff:192.168.1.20", "fd7a:115c:a1e1::1"] {
            assert_eq!(at(home), Network::Home, "{home}");
        }
        for tailnet in ["100.64.0.1", "100.101.102.103", "100.127.255.254", "fd7a:115c:a1e0::1", "::ffff:100.64.0.9"] {
            assert_eq!(at(tailnet), Network::Tailscale, "{tailnet}");
        }
        for outside in
            ["8.8.8.8", "172.32.0.1", "100.128.0.1", "100.63.255.255", "2001:4860:4860::8888", "::ffff:203.0.113.9"]
        {
            assert_eq!(at(outside), Network::Outside, "{outside}");
        }
    }
}
