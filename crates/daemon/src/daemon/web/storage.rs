//! `GET /api/storage`: the plays folder everyone's plays share, and who played what, for the
//! admin's Downloads page.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::Serialize;
use serde_json::Value;
use torrential_core::time::now;
use torrential_core::{Error, TorrentId};

use super::super::accounts::UserId;
use super::super::ctx::Ctx;
use super::super::owner::Command;
use super::super::owner::plays::Room;
use super::value;

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(super) struct Storage {
    /// Bytes the plays in the plays folder take up.
    used: u64,
    /// `plays.max` in config.yaml, or `None` for none.
    max: Option<u64>,
    /// What more plays fit: the room left under `max` and on the disk past its reserve, unless
    /// there is no `max` and the disk does not answer.
    free: Option<u64>,
    #[cfg_attr(test, ts(type = "string"))]
    folder: PathBuf,
    /// Everyone in the order they were added, each with the bytes of the plays they started.
    by_user: Vec<Share>,
    /// The bytes of plays started in incognito, which count for no one.
    incognito: u64,
    /// Who played each download no one plays in incognito, by user ID, the one who started it first.
    #[cfg_attr(test, ts(type = "Record<string, Array<string>>"))]
    played_by: BTreeMap<TorrentId, Vec<UserId>>,
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub(super) struct Share {
    #[cfg_attr(test, ts(type = "string"))]
    user: UserId,
    name: String,
    bytes: u64,
}

pub(super) async fn storage(ctx: &Ctx) -> Result<Value, Error> {
    let Room { folder, max, free, plays } = ctx.owner.ask(|reply| Command::Room { reply }).await?;
    let played_by = ctx.titles.shelf.players()?;
    let used = plays.iter().map(|(_, bytes, _)| bytes).sum();
    let by_user = ctx.accounts.users(now())?.into_iter().map(|(user, _)| Share {
        bytes: started(&plays, &played_by, &user.id),
        user: user.id,
        name: user.name,
    });
    let max = (max != u64::MAX).then_some(max);
    let free = match (max.map(|max| max.saturating_sub(used)), free) {
        (Some(left), Some(free)) => Some(left.min(free)),
        (left, free) => left.or(free),
    };
    value(Storage {
        used,
        max,
        free,
        folder,
        by_user: by_user.collect(),
        incognito: plays.iter().filter(|(_, _, incognito)| *incognito).map(|(_, bytes, _)| bytes).sum(),
        played_by,
    })
}

/// The bytes of the plays `user` started, of `plays` played by `played_by`.
pub(super) fn started(
    plays: &[(TorrentId, u64, bool)],
    played_by: &BTreeMap<TorrentId, Vec<UserId>>,
    user: &UserId,
) -> u64 {
    let theirs = plays.iter().filter(|(id, _, _)| played_by.get(id).and_then(|users| users.first()) == Some(user));
    theirs.map(|(_, bytes, _)| bytes).sum()
}
