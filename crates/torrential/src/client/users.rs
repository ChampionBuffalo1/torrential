//! `torrential users`: the accounts people sign in to the web app with, through the engine's routes
//! for the admin page.

use std::io::{BufRead, IsTerminal};

use serde::{Deserialize, Serialize};
use serde_json::json;
use torrential_core::units::count;
use torrential_core::{Error, ErrorCode};

use super::connect::Conn;
use super::emit;
use crate::cli::UsersCommand;
use crate::output::format::age;
use crate::output::theme::Token;
use crate::output::{Body, Cell, Doc, DocKind, Mode, Typed};

#[derive(Serialize, Deserialize)]
struct People {
    users: Vec<Person>,
}

#[derive(Serialize, Deserialize)]
struct Person {
    id: String,
    name: String,
    role: String,
    added_at: i64,
    seen_at: Option<i64>,
    sessions: u32,
}

pub fn run(conn: &Conn, command: Option<UsersCommand>, mode: Mode) -> Result<u8, Error> {
    let (people, done): (People, _) = match command {
        None | Some(UsersCommand::List) => (conn.api("admin/users", None)?, None),
        Some(UsersCommand::Add { name, admin }) => {
            let role = if admin { "admin" } else { "viewer" };
            let body = json!({ "name": name, "password": password(&name)?, "role": role });
            let people: People = conn.api("admin/users/add", Some(body))?;
            let done = if people.users.len() == 1 {
                format!("added {name}, the admin")
            } else {
                format!("added {name}, who chooses their own password at their first sign-in")
            };
            (people, Some(done))
        }
        Some(UsersCommand::Passwd { name }) => {
            let body = json!({ "name": name, "password": password(&name)? });
            let done = format!("set a new password for {name}, who chooses their own at their next sign-in");
            (conn.api("admin/users/password", Some(body))?, Some(done))
        }
        Some(UsersCommand::Remove { name, yes }) => {
            confirm(&name, yes, mode)?;
            (conn.api("admin/users/remove", Some(json!({ "name": name })))?, Some(format!("removed {name}")))
        }
    };
    let now = torrential_core::time::now();
    Ok(emit(mode, &list_doc(&people, done, now), &Typed { kind: DocKind::Users, body: &people }))
}

/// A password typed twice at a prompt that does not show it, or else the first line of stdin.
fn password(name: &str) -> Result<String, Error> {
    let failed = |e: std::io::Error| Error::new(ErrorCode::Usage, format!("cannot read the password: {e}"));
    if !std::io::stdin().is_terminal() {
        let mut line = String::new();
        std::io::stdin().lock().read_line(&mut line).map_err(failed)?;
        return Ok(line.trim_end_matches(['\r', '\n']).to_string());
    }
    let typed = rpassword::prompt_password(format!("Password for {name}: ")).map_err(failed)?;
    if rpassword::prompt_password("Again: ").map_err(failed)? != typed {
        return Err(Error::new(ErrorCode::Usage, "the two passwords differ, so nothing changed"));
    }
    Ok(typed)
}

fn confirm(name: &str, yes: bool, mode: Mode) -> Result<(), Error> {
    if yes {
        return Ok(());
    }
    if mode != Mode::Human || !std::io::stdin().is_terminal() {
        return Err(Error::new(ErrorCode::ConfirmationRequired, format!("removing {name} needs confirmation"))
            .with_hint("add --yes to confirm"));
    }
    eprint!("Remove {name} and sign them out everywhere? [y/N] ");
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer).map_err(|e| Error::new(ErrorCode::Usage, e.to_string()))?;
    match answer.trim() {
        "y" | "Y" | "yes" => Ok(()),
        _ => Err(Error::new(ErrorCode::ConfirmationRequired, format!("kept {name}"))),
    }
}

fn list_doc(people: &People, done: Option<String>, now: i64) -> Doc {
    let rows = people
        .users
        .iter()
        .map(|person| {
            vec![
                Cell::styled(&person.name, Token::Accent),
                Cell::new(&person.role),
                Cell::new(age(Some(person.added_at), now)),
                Cell::new(person.seen_at.map_or_else(|| "never".to_string(), |seen| age(Some(seen), now))),
                Cell::new(person.sessions.to_string()),
            ]
        })
        .collect();
    let mut summary = vec![count(people.users.len(), "account")];
    summary.extend(done);
    if people.users.is_empty() {
        summary.push("add the admin with torrential users add <name> --admin".into());
    }
    let header = vec!["NAME", "ROLE", "ADDED", "LAST SEEN", "SESSIONS"];
    Doc { body: Body::Table { header, rows }, summary, next: None }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_shows_each_accounts_role_age_and_open_sessions() {
        let now = 1_792_314_723;
        let person = |name: &str, role: &str, added_at, seen_at, sessions| Person {
            id: name.into(),
            name: name.into(),
            role: role.into(),
            added_at,
            seen_at,
            sessions,
        };
        let people = People {
            users: vec![
                person("ada", "admin", now - 40 * 86_400, Some(now - 3 * 3600), 2),
                person("bo", "viewer", now - 120, None, 0),
            ],
        };
        assert_eq!(
            list_doc(&people, Some("removed cy".into()), now).plain(),
            "NAME\tROLE\tADDED\tLAST SEEN\tSESSIONS\n\
             ada\tadmin\t40d\t3h\t2\n\
             bo\tviewer\t2m\tnever\t0\n\
             # 2 accounts\n\
             # removed cy\n"
        );
        assert_eq!(
            list_doc(&People { users: Vec::new() }, None, now).plain(),
            "NAME\tROLE\tADDED\tLAST SEEN\tSESSIONS\n# 0 accounts\n# add the admin with torrential users add <name> --admin\n"
        );
    }
}
