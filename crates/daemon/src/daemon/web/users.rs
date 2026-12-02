//! The people with an account, which `torrential users` and the admin page manage.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use torrential_core::time::now;
use torrential_core::{Error, ErrorCode};

use super::super::accounts::{Role, User, UserId};
use super::super::ctx::Ctx;
use super::value;
use crate::log::log;

/// `GET /api/admin/users`, and what each change to them answers.
#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(super) struct People<'a> {
    users: Vec<Person<'a>>,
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

pub(super) fn list(ctx: &Ctx) -> Result<Value, Error> {
    let users = ctx.accounts.users(now())?;
    let users = users
        .iter()
        .map(|(user, sessions)| Person {
            id: &user.id,
            name: &user.name,
            role: user.role,
            added_at: user.added_at,
            seen_at: user.seen_at,
            sessions: *sessions,
        })
        .collect();
    value(People { users })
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
    list(ctx)
}

/// Removes an account, unless it is the only admin's, and ends its sessions.
pub(super) fn remove(ctx: &Ctx, RemovePerson { name }: RemovePerson) -> Result<Value, Error> {
    ctx.accounts.remove(&named(ctx, &name)?.id)?;
    log(&format!("removed {name:?}"));
    list(ctx)
}

/// Sets a temporary password, which the person replaces at their next sign-in, and ends their
/// sessions.
pub(super) async fn password(ctx: &Ctx, ResetPassword { name, password }: ResetPassword) -> Result<Value, Error> {
    let user = named(ctx, &name)?;
    ctx.accounts.set_password(&user.id, &password, true, now()).await?;
    ctx.accounts.end_all(&user.id)?;
    log(&format!("reset the password of {name:?}"));
    list(ctx)
}

fn named(ctx: &Ctx, name: &str) -> Result<User, Error> {
    ctx.accounts.find(name)?.ok_or_else(|| Error::new(ErrorCode::NotFound, format!("no one has the username {name}")))
}
