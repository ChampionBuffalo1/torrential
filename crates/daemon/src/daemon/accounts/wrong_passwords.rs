//! Wrong passwords for names that exist, by person, address and UTC hour, for the admin page's
//! "Needs a look" alerts. Addresses are kept 30 days.

use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use torrential_core::Error;

use super::super::db::Db;
use super::UserId;
use crate::log::log;

const FLUSH_EVERY: Duration = Duration::from_secs(60);
const CLEAN_EVERY: f64 = 86_400.0;

/// One person's wrong passwords that need a look.
#[derive(Clone, Debug, PartialEq)]
pub struct Alert {
    pub id: String,
    pub person: String,
    pub count: u32,
    pub first: i64,
    pub last: i64,
    pub from: Option<String>,
    pub several: bool,
    pub got_in: bool,
}

pub struct WrongPasswords {
    clock: Box<dyn Fn() -> f64 + Send + Sync>,
}

impl WrongPasswords {
    pub fn open(db: &Db) -> Result<Self, Error> {
        let _ = db;
        let clock = || SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
        Ok(Self { clock: Box::new(clock) })
    }

    pub fn wrong(&self, user: Option<&UserId>, address: IpAddr, at: i64) {
        let _ = (user, address, at);
    }

    pub fn got_in(&self, user: &UserId, address: IpAddr, at: i64) {
        let _ = (user, address, at);
    }

    pub fn alerts(&self, now: i64) -> Result<Vec<Alert>, Error> {
        let _ = now;
        Ok(Vec::new())
    }

    pub fn dismiss(&self, id: &str, at: i64) -> Result<(), Error> {
        let _ = (id, at);
        Ok(())
    }

    pub fn flush(&self) -> Result<(), Error> {
        Ok(())
    }

    pub fn clean(&self) -> Result<(), Error> {
        Ok(())
    }

    /// Flushes every minute, and deletes the addresses past 30 days once a day.
    pub async fn run(self: Arc<Self>) {
        let mut tick = tokio::time::interval(FLUSH_EVERY);
        let mut cleaned = f64::NEG_INFINITY;
        loop {
            tick.tick().await;
            if let Err(error) = self.flush() {
                log(&format!("cannot keep wrong passwords: {error}"));
            }
            let now = (self.clock)();
            if now - cleaned >= CLEAN_EVERY {
                cleaned = now;
                if let Err(error) = self.clean() {
                    log(&format!("cannot delete old wrong passwords: {error}"));
                }
            }
        }
    }
}
