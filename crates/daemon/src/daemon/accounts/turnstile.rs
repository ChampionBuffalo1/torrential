//! Cloudflare Turnstile, which checks that a sign-in from the network comes from a person.

use std::net::IpAddr;
use std::time::Duration;

use serde::Deserialize;
use torrential_core::metrics::{self, AuthEvent};
use torrential_core::{Error, ErrorCode};

use super::super::gate::{hex, random};
use crate::config::Appearance;
use crate::env::Turnstile;
use crate::log::log;

/// Where the sign-in page loads Turnstile from, and where the engine checks its tokens.
pub(crate) const CLOUDFLARE: &str = "https://challenges.cloudflare.com";
const WITHIN: Duration = Duration::from_secs(5);

pub(crate) struct Checker {
    keys: Turnstile,
    appearance: Appearance,
    http: reqwest::Client,
}

#[derive(Deserialize)]
struct Verdict {
    success: bool,
    #[serde(default)]
    action: String,
    #[serde(default)]
    hostname: String,
}

impl Checker {
    pub(crate) fn new(keys: Turnstile, appearance: Appearance) -> Result<Self, Error> {
        let http = reqwest::Client::builder()
            .timeout(keys.siteverify_wait.unwrap_or(WITHIN))
            .build()
            .map_err(|e| Error::internal(format!("cannot make the Turnstile client: {e}")))?;
        Ok(Self { keys, appearance, http })
    }

    pub(crate) fn site_key(&self) -> &str {
        &self.keys.site_key
    }

    pub(crate) fn appearance(&self) -> Appearance {
        self.appearance
    }

    /// Passes `token` only if Cloudflare says it came from the sign-in page served on `host`.
    pub(crate) async fn check(&self, token: &str, from: IpAddr, host: &str) -> Result<(), Error> {
        let refused = || {
            metrics::auth_event(AuthEvent::TurnstileFailed);
            Error::new(ErrorCode::CaptchaFailed, "The sign-in check failed, so try again.")
        };
        if token.is_empty() {
            return Err(refused());
        }
        let unreachable = |why: String| {
            metrics::auth_event(AuthEvent::TurnstileUnreachable);
            log(&format!("cannot check a sign-in with Turnstile: {why}"));
            Error::new(
                ErrorCode::NetworkUnavailable,
                "The sign-in check could not reach Cloudflare, so try again in a moment.",
            )
        };
        let mut key = [0; 16];
        random(&mut key)?;
        key[6] = key[6] & 0x0f | 0x40;
        key[8] = key[8] & 0x3f | 0x80;
        let key = hex(&key);
        let body = serde_json::json!({
            "secret": self.keys.secret_key,
            "response": token,
            "remoteip": from.to_string(),
            "idempotency_key": format!("{}-{}-{}-{}-{}", &key[..8], &key[8..12], &key[12..16], &key[16..20], &key[20..]),
        });
        let default = format!("{CLOUDFLARE}/turnstile/v0/siteverify");
        let answer = self
            .http
            .post(self.keys.siteverify.as_deref().unwrap_or(&default))
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body.to_string())
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|e| unreachable(e.to_string()))?;
        let bytes = answer.bytes().await.map_err(|e| unreachable(e.to_string()))?;
        let verdict: Verdict = serde_json::from_slice(&bytes).map_err(|e| unreachable(e.to_string()))?;
        let passed = verdict.success && verdict.action == "login" && verdict.hostname.eq_ignore_ascii_case(host);
        if passed { Ok(()) } else { Err(refused()) }
    }
}
