//! Keeps where the lines of a subtitle belong, so a restart doesn't have to hear the video again.

use std::path::PathBuf;
use std::sync::Mutex;

use rusqlite::{Connection, OptionalExtension, params};
use torrential_core::{Error, TorrentId};
use torrential_sync::Part;

use super::super::db::{Db, sql_error};

/// One subtitle on one audio track of a download's file.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    pub id: TorrentId,
    pub file: u32,
    pub stream: u32,
    pub subtitle: String,
}

pub struct Timings {
    conn: Mutex<Connection>,
    path: PathBuf,
}

impl Timings {
    pub fn open(db: &Db) -> Result<Self, Error> {
        Ok(Self { conn: Mutex::new(db.open()?), path: db.path().to_path_buf() })
    }

    /// The parts saved, none when nothing was.
    pub fn load(&self, key: &Key) -> Result<Vec<Part>, Error> {
        let conn = self.conn.lock().expect("no holder panics");
        let saved: Option<Vec<u8>> = conn
            .query_row(
                "SELECT parts FROM subtitle_timings \
                 WHERE job = ?1 AND file = ?2 AND stream = ?3 AND subtitle = ?4",
                params![key.id.to_hex(), key.file, key.stream, key.subtitle],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| sql_error(&self.path, e))?;
        Ok(saved.map_or_else(Vec::new, |bytes| {
            bytes
                .as_chunks::<32>()
                .0
                .iter()
                .map(|chunk| {
                    let mut fields = chunk.as_chunks::<8>().0.iter().map(|field| f64::from_le_bytes(*field));
                    Part {
                        from: fields.next().unwrap_or_default(),
                        to: fields.next().unwrap_or_default(),
                        shift: fields.next().unwrap_or_default(),
                        speed: fields.next().unwrap_or_default(),
                    }
                })
                .collect()
        }))
    }

    pub fn save(&self, key: &Key, parts: &[Part]) -> Result<(), Error> {
        let bytes: Vec<u8> = parts
            .iter()
            .flat_map(|part| [part.from, part.to, part.shift, part.speed])
            .flat_map(f64::to_le_bytes)
            .collect();
        let conn = self.conn.lock().expect("no holder panics");
        conn.execute(
            "INSERT OR REPLACE INTO subtitle_timings (job, file, stream, subtitle, parts) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![key.id.to_hex(), key.file, key.stream, key.subtitle, bytes],
        )
        .map(|_| ())
        .map_err(|e| sql_error(&self.path, e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::daemon::db::connect;

    #[test]
    fn saved_parts_come_back_and_follow_their_job() {
        let dir = tempfile::tempdir().unwrap();
        let db = connect(&dir.path().join("state.db")).unwrap();
        let id = TorrentId::from_bytes([7; 20]);
        db.open()
            .unwrap()
            .execute(
                "INSERT INTO jobs (id, info_hash, dir, selection, max_size, intent, added_at) \
                 VALUES (?1, 'h', x'', '[]', 0, 'running', 1)",
                [id.to_hex()],
            )
            .unwrap();
        let key = Key { id, file: 1, stream: 2, subtitle: "en.srt".to_string() };
        let other = Key { subtitle: "fr.srt".to_string(), ..key.clone() };
        let parts = vec![
            Part { from: 1.0, to: 2.0, shift: 0.5, speed: 1.25 },
            Part { from: 3.0, to: 4.0, shift: -0.5, speed: 0.75 },
        ];
        let timings = Timings::open(&db).unwrap();
        timings.save(&key, &parts).unwrap();

        let reopened = Timings::open(&db).unwrap();
        assert_eq!(reopened.load(&key).unwrap(), parts);
        assert_eq!(reopened.load(&other).unwrap(), Vec::new());

        let replaced = vec![Part { from: 5.0, to: 6.0, shift: 1.0, speed: 1.0 }];
        reopened.save(&key, &replaced).unwrap();
        assert_eq!(Timings::open(&db).unwrap().load(&key).unwrap(), replaced);

        db.open().unwrap().execute("DELETE FROM jobs WHERE id = ?1", [id.to_hex()]).unwrap();
        assert_eq!(Timings::open(&db).unwrap().load(&key).unwrap(), Vec::new());
    }
}
