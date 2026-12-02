//! How often an address may try to get in, and how long a username waits after wrong passwords.
//! Both are kept in memory, so restarting the engine clears them.

use std::collections::HashMap;
use std::net::IpAddr;

use super::Refused;

/// Tries one address may make in a minute, to pair or to sign in.
pub(crate) const TRIES_PER_MINUTE: u32 = 10;
/// Addresses or usernames counted at once. Past this, older counts are forgotten.
const KEPT: usize = 1024;
/// Wrong passwords in a row after which a username waits.
const WRONG_IN_A_ROW: u32 = 5;
/// The first wait, which doubles with each wrong password after it up to the longest.
const FIRST_WAIT: i64 = 60;
const LONGEST_WAIT: i64 = 15 * 60;

#[derive(Default)]
pub(crate) struct Tries(HashMap<IpAddr, (i64, u32)>);

impl Tries {
    pub(crate) fn count(&mut self, from: IpAddr, now: i64, most: u32) -> bool {
        let minute = now.div_euclid(60);
        if self.0.len() >= KEPT {
            self.0.retain(|_, (counted, _)| *counted == minute);
        }
        let tries = self.0.entry(from).or_insert((minute, 0));
        if tries.0 != minute {
            *tries = (minute, 0);
        }
        tries.1 += 1;
        tries.1 <= most
    }

    pub(crate) fn spent(&self, from: IpAddr, now: i64, most: u32) -> bool {
        self.0.get(&from).is_some_and(|&(minute, tries)| minute == now.div_euclid(60) && tries > most)
    }
}

/// Wrong passwords in a row for one username, and when it may try again.
struct Wrong {
    count: u32,
    until: i64,
}

#[derive(Default)]
pub(super) struct Limits {
    tries: Tries,
    /// By username as SQLite's NOCASE compares it, whether or not anyone has it.
    wrong: HashMap<String, Wrong>,
}

impl Limits {
    pub(super) fn admit(&mut self, name: &str, from: IpAddr, now: i64) -> Result<(), Refused> {
        if !self.tries.count(from, now, TRIES_PER_MINUTE) {
            return Err(Refused::TooManyTries);
        }
        match self.wrong.get(&name.to_ascii_lowercase()) {
            Some(wrong) if wrong.until > now => Err(Refused::Wait(wrong.until - now)),
            _ => Ok(()),
        }
    }

    pub(super) fn wrong(&mut self, name: &str, now: i64) -> Option<i64> {
        if self.wrong.len() >= KEPT {
            self.wrong.retain(|_, wrong| wrong.until > now);
        }
        let wrong = self.wrong.entry(name.to_ascii_lowercase()).or_insert(Wrong { count: 0, until: 0 });
        wrong.count += 1;
        let doublings = wrong.count.checked_sub(WRONG_IN_A_ROW)?;
        let wait = (FIRST_WAIT << doublings.min(4)).min(LONGEST_WAIT);
        wrong.until = now + wait;
        Some(wait)
    }

    pub(super) fn right(&mut self, name: &str) {
        self.wrong.remove(&name.to_ascii_lowercase());
    }
}
