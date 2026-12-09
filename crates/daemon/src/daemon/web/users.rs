//! The people with an account, which `torrential users` and the admin page manage.

use qrcodegen::{QrCode, QrCodeEcc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use torrential_core::time::now;
use torrential_core::{Error, ErrorCode};

use super::super::accounts::{Role, User, UserId};
use super::super::ctx::Ctx;
use super::super::gate::Asker;
use super::super::owner::Command;
use super::super::owner::plays::Room;
use super::sessions::Ended;
use super::{storage, value};
use crate::log::log;

/// `GET /api/admin/users`, and what each change to them answers.
#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(super) struct People<'a> {
    users: Vec<Person<'a>>,
    /// `plays.max` in config.yaml, which everyone's plays share, or `None` for none.
    max: Option<u64>,
    /// Where another phone or computer signs in, unless this machine has no address to give.
    reach: Option<Reach>,
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(super) struct Reach {
    address: String,
    /// A QR code of `address`, as an SVG document.
    qr_svg: String,
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(super) struct Person<'a> {
    #[cfg_attr(test, ts(type = "string"))]
    id: &'a UserId,
    name: &'a str,
    role: Role,
    added_at: i64,
    /// The last request from any of their sessions.
    seen_at: Option<i64>,
    /// Sessions still open.
    sessions: u32,
    /// The IP addresses their open sessions last came from.
    ips: u32,
    /// Films and episodes they have a place in.
    in_history: u32,
    /// The bytes of the plays they started.
    space: u64,
}

/// The body of `POST /api/admin/users/add`.
#[derive(Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(super) struct AddPerson {
    name: String,
    /// A temporary password, which the person replaces at their first sign-in, unless this is the
    /// first account.
    password: String,
    role: Role,
}

/// The body of `POST /api/admin/users/remove`.
#[derive(Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(super) struct RemovePerson {
    name: String,
}

/// The body of `POST /api/admin/users/password`.
#[derive(Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(super) struct ResetPassword {
    name: String,
    password: String,
}

/// The body of `POST /api/admin/users/role`.
#[derive(Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(super) struct SetRole {
    name: String,
    role: Role,
}

/// The body of `POST /api/admin/users/sign-out`.
#[derive(Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(super) struct SignOut {
    name: String,
}

/// The body of `POST /api/admin/users/rename`.
#[derive(Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(super) struct Rename {
    name: String,
    to: String,
}

pub(super) async fn list(ctx: &Ctx) -> Result<Value, Error> {
    let Room { max, plays, .. } = ctx.owner.ask(|reply| Command::Room { reply }).await?;
    let played_by = ctx.titles.shelf.players()?;
    let users = ctx.accounts.users(now())?;
    let users = users
        .iter()
        .map(|(user, counts)| {
            Ok(Person {
                id: &user.id,
                name: &user.name,
                role: user.role,
                added_at: user.added_at,
                seen_at: user.seen_at,
                sessions: counts.sessions,
                ips: counts.ips,
                in_history: ctx.titles.shelf.in_history(&user.id)?,
                space: storage::started(&plays, &played_by, &user.id),
            })
        })
        .collect::<Result<_, Error>>()?;
    let reach = ctx.gate.address(ctx.http_port).and_then(|address| Some(Reach { qr_svg: qr_svg(&address)?, address }));
    value(People { users, max: (max != u64::MAX).then_some(max), reach })
}

/// Adds an account. The first one is the admin's, who chose its password and is let in on the
/// network from now on.
pub(super) async fn add(ctx: &Ctx, AddPerson { name, password, role }: AddPerson) -> Result<Value, Error> {
    let first = !ctx.accounts.any()?;
    if first && role != Role::Admin {
        return Err(Error::new(ErrorCode::Usage, "the first account must be an admin's")
            .with_hint(format!("add it as an admin, as torrential users add {name} --admin does")));
    }
    ctx.accounts.add(&name, &password, role, !first, now()).await?;
    log(&format!("added {name:?} as {}", role.as_str()));
    if first {
        ctx.gate.set_up();
    }
    list(ctx).await
}

/// Removes an account, unless it is the only admin's. The downloads it started become the oldest
/// admin's.
pub(super) async fn remove(ctx: &Ctx, RemovePerson { name }: RemovePerson) -> Result<Value, Error> {
    ctx.accounts.remove(&named(ctx, &name)?.id, now())?;
    log(&format!("removed {name:?}"));
    list(ctx).await
}

/// Makes someone an admin or a viewer, unless that leaves no admin, and ends their sessions.
pub(super) async fn role(ctx: &Ctx, SetRole { name, role }: SetRole) -> Result<Value, Error> {
    ctx.accounts.set_role(&named(ctx, &name)?.id, role, now())?;
    log(&format!("made {name:?} {}", role.as_str()));
    list(ctx).await
}

pub(super) async fn rename(ctx: &Ctx, Rename { name, to }: Rename) -> Result<Value, Error> {
    ctx.accounts.rename(&named(ctx, &name)?.id, &to)?;
    log(&format!("renamed {name:?} to {to:?}"));
    list(ctx).await
}

/// Sets a temporary password, which the person replaces at their next sign-in, and ends their
/// sessions.
pub(super) async fn password(ctx: &Ctx, ResetPassword { name, password }: ResetPassword) -> Result<Value, Error> {
    let user = named(ctx, &name)?;
    ctx.accounts.set_password(&user.id, &password, true, now()).await?;
    ctx.accounts.end_all(&user.id)?;
    log(&format!("reset the password of {name:?}"));
    list(ctx).await
}

/// Ends every session of theirs.
pub(super) fn sign_out(ctx: &Ctx, SignOut { name }: SignOut, asker: &Asker) -> Result<Value, Error> {
    let user = named(ctx, &name)?;
    if ctx.accounts.end_all(&user.id)? > 0 {
        log(&format!("signed {name:?} out everywhere"));
    }
    value(Ended { this_browser: matches!(asker, Asker::Signed(session) if session.user == user.id) })
}

/// The person with the username `name`, in any case.
pub(super) fn named(ctx: &Ctx, name: &str) -> Result<User, Error> {
    ctx.accounts.find(name)?.ok_or_else(|| Error::new(ErrorCode::NotFound, format!("no one has the username {name}")))
}

/// Dark modules on white, with the quiet zone of four modules around them.
fn qr_svg(text: &str) -> Option<String> {
    let code = QrCode::encode_text(text, QrCodeEcc::Medium).ok()?;
    let modules = (0..code.size()).flat_map(|y| (0..code.size()).map(move |x| (x, y)));
    let path: String =
        modules.filter(|&(x, y)| code.get_module(x, y)).map(|(x, y)| format!("M{} {}h1v1h-1z", x + 4, y + 4)).collect();
    let size = code.size() + 8;
    Some(format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {size} {size}\" shape-rendering=\"crispEdges\">\
         <rect width=\"{size}\" height=\"{size}\" fill=\"#fff\"/><path d=\"{path}\"/></svg>"
    ))
}
