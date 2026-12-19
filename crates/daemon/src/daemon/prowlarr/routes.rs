//! Prowlarr's calls to torrential's two apps, `/prowlarr/{radarr,sonarr}/api/v3/...`, answered as
//! Radarr and Sonarr answer them. Saving a tracker never tests it: Sonarr's own test search refuses
//! a tracker with nothing in its categories yet, and Prowlarr then gives up on it.

use std::io;

use serde_json::{Value, json};
use torrential_core::Error;

use super::super::ctx::Ctx;
use super::super::http::{Connection, Method, Request};
use super::{App, Entry, resync, taken};
use crate::log::log;

const JSON: &str = "application/json; charset=utf-8";

enum Reply {
    Json(&'static str, Value),
    Empty(&'static str),
}

impl App {
    /// The version the app says it is, which Prowlarr reads from the reply to its Test alone. It
    /// refuses a Radarr older than 4.0.4 and a Sonarr older than 3.0.5; these are the versions its
    /// sync was recorded against.
    fn version(self) -> &'static str {
        match self {
            Self::Radarr => "7.0.3.10918",
            Self::Sonarr => "4.0.20.3014",
        }
    }

    /// The reply to Prowlarr's Test, whose body Prowlarr ignores.
    fn tested(self) -> Reply {
        match self {
            Self::Radarr => Reply::Empty("204 No Content"),
            Self::Sonarr => Reply::Json("200 OK", json!({})),
        }
    }

    /// The indexer kinds the app offers, with the fields Prowlarr fills in: `Newznab` for its Test,
    /// `Torznab` for trackers. Without the seeding fields a sync fails inside Prowlarr.
    fn schema(self) -> Value {
        let mut fields = vec![
            json!({"name": "baseUrl"}),
            json!({"name": "apiPath", "value": "/api"}),
            json!({"name": "apiKey"}),
            json!({"name": "categories", "value": []}),
        ];
        if self == Self::Sonarr {
            fields.extend([
                json!({"name": "animeCategories", "value": []}),
                json!({"name": "animeStandardFormatSearch", "value": false}),
            ]);
        }
        fields.extend(
            ["minimumSeeders", "seedCriteria.seedRatio", "seedCriteria.seedTime"].map(|name| json!({"name": name})),
        );
        if self == Self::Sonarr {
            fields.push(json!({"name": "seedCriteria.seasonPackSeedTime"}));
        }
        let kind = |implementation: &str| json!({"implementation": implementation, "configContract": format!("{implementation}Settings"), "fields": fields});
        json!([kind("Newznab"), kind("Torznab")])
    }
}

/// Answers a call Prowlarr made with Prowlarr's key.
pub async fn answer(conn: &mut Connection<'_>, request: &Request) -> io::Result<bool> {
    let ctx = conn.ctx;
    let Some((app, route)) = App::of(&request.path).and_then(|(app, rest)| Some((app, rest.strip_prefix("api/v3/")?)))
    else {
        return conn.empty("404 Not Found", "", request.keep_alive).await;
    };
    let version = format!("X-Application-Version: {}\r\n", app.version());
    let reply = reply(ctx, app, request, route).await.unwrap_or_else(|e| {
        log(&format!("cannot answer Prowlarr at {}: {}", request.path, e.message));
        Reply::Json("500 Internal Server Error", json!({"message": e.message}))
    });
    match reply {
        Reply::Json(status, body) => {
            let headers = format!("{version}Cache-Control: no-store\r\n");
            conn.send(status, JSON, &headers, body.to_string().as_bytes(), request).await
        }
        Reply::Empty("204 No Content") => conn.no_content(request, &version).await,
        Reply::Empty(status) => conn.empty(status, &version, request.keep_alive).await,
    }
}

async fn reply(ctx: &Ctx, app: App, request: &Request, route: &str) -> Result<Reply, Error> {
    let id = route.strip_prefix("indexer/").and_then(|id| id.parse::<i64>().ok());
    Ok(match (request.method, route, id) {
        (Method::Post, "indexer/test", _) => app.tested(),
        (Method::Get, "indexer/schema", _) => Reply::Json("200 OK", app.schema()),
        (Method::Get, "indexer", _) => Reply::Json("200 OK", Value::Array(ctx.prowlarr.listed(app)?)),
        (Method::Get, _, Some(id)) => match ctx.prowlarr.shown(app, id)? {
            Some(entry) => Reply::Json("200 OK", entry),
            None => Reply::Empty("404 Not Found"),
        },
        (Method::Post, "indexer", _) => save(ctx, app, None, &request.body).await?,
        (Method::Put, _, Some(id)) => save(ctx, app, Some(id), &request.body).await?,
        (Method::Delete, _, Some(id)) => {
            {
                let _writing = ctx.indexers.writing.lock().await;
                ctx.prowlarr.delete(app, id)?;
                resync(ctx)?;
            }
            ctx.prowlarr.wake();
            log(&format!("Prowlarr's {} app took out its entry {id}", app.as_str()));
            Reply::Json("200 OK", json!({}))
        }
        _ => Reply::Empty("404 Not Found"),
    })
}

/// Saves the entry in `body`: a new one, or entry `id`, and answers with it as saved.
async fn save(ctx: &Ctx, app: App, id: Option<i64>, body: &[u8]) -> Result<Reply, Error> {
    let sent: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    let entry = match Entry::read(&sent) {
        Ok(entry) => entry,
        Err(why) => {
            return Ok(Reply::Json(
                "400 Bad Request",
                json!([{"propertyName": "", "errorMessage": why, "severity": "error"}]),
            ));
        }
    };
    let (saved, source) = {
        let _writing = ctx.indexers.writing.lock().await;
        let base = ctx.indexers.search()?;
        let Some(saved) = ctx.prowlarr.put(app, id, &sent, &entry, &taken(&base))? else {
            return Ok(Reply::Empty("404 Not Found"));
        };
        resync(ctx)?;
        saved
    };
    ctx.prowlarr.wake();
    if id.is_none() {
        log(&format!("Prowlarr's {} app sent {}, searched as {source}", app.as_str(), entry.name));
    }
    let status = if id.is_some() { "202 Accepted" } else { "201 Created" };
    Ok(Reply::Json(status, super::answered(sent, saved)))
}
