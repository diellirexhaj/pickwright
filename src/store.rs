//! Remembers marks and measurements between sessions, in one small database of its own.
//! Nothing is ever written next to the photos unless the user asks for it.

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use crate::analysis::{Analysis, VERSION};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Marks {
    /// 1 is picked, -1 is rejected.
    pub flag: i8,
    /// 0 to 5 stars.
    pub stars: u8,
    /// 0 is none, then red, yellow, green, blue, purple.
    pub label: u8,
}

pub const LABELS: [&str; 6] = ["None", "Red", "Yellow", "Green", "Blue", "Purple"];

pub struct Store {
    db: Mutex<Connection>,
}

/// A photo is known by its name, size and date, not by its folder: marks stay when a shoot is
/// moved to another disk, and a changed file is measured again.
pub fn key(name: &str, size: u64, modified: i64) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in name
        .to_lowercase()
        .bytes()
        .chain([0])
        .chain(size.to_le_bytes())
        .chain((modified / 2000).to_le_bytes())
    {
        h = (h ^ b as u64).wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

pub fn data_dir() -> PathBuf {
    std::env::var_os("PICKWRIGHT_DATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| dirs::data_local_dir().unwrap_or_else(std::env::temp_dir).join("pickwright"))
}

impl Store {
    pub fn open(dir: &Path) -> Result<Self> {
        std::fs::create_dir_all(dir)?;
        Self::with(Connection::open(dir.join("library.db"))?)
    }
    pub fn in_memory() -> Result<Self> {
        Self::with(Connection::open_in_memory()?)
    }
    fn with(db: Connection) -> Result<Self> {
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        let _ = db.pragma_update(None, "journal_mode", "WAL");
        db.pragma_update(None, "synchronous", "NORMAL")?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS marks(key TEXT PRIMARY KEY, flag INT, stars INT, label INT);
             CREATE TABLE IF NOT EXISTS measured(key TEXT PRIMARY KEY, version INT, data TEXT);
             CREATE TABLE IF NOT EXISTS thumbs(key TEXT PRIMARY KEY, jpeg BLOB);
             CREATE TABLE IF NOT EXISTS settings(name TEXT PRIMARY KEY, value TEXT);",
        )?;
        Ok(Self { db: Mutex::new(db) })
    }
    fn db(&self) -> MutexGuard<'_, Connection> {
        self.db.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn marks(&self, key: &str) -> Option<Marks> {
        self.db()
            .prepare_cached("SELECT flag, stars, label FROM marks WHERE key = ?1")
            .and_then(|mut q| {
                q.query_row([key], |r| Ok(Marks { flag: r.get(0)?, stars: r.get(1)?, label: r.get(2)? }))
                    .optional()
            })
            .ok()
            .flatten()
    }
    pub fn set_marks<'a>(&self, all: impl Iterator<Item = (&'a str, Marks)>) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        {
            let mut q = tx.prepare_cached("INSERT OR REPLACE INTO marks VALUES(?1, ?2, ?3, ?4)")?;
            for (key, m) in all {
                q.execute(params![key, m.flag, m.stars, m.label])?;
            }
        }
        Ok(tx.commit()?)
    }

    pub fn analysis(&self, key: &str) -> Option<Analysis> {
        let text: String = self
            .db()
            .prepare_cached("SELECT data FROM measured WHERE key = ?1 AND version = ?2")
            .and_then(|mut q| q.query_row(params![key, VERSION], |r| r.get(0)).optional())
            .ok()
            .flatten()?;
        serde_json::from_str(&text).ok()
    }
    pub fn save_analysis(&self, key: &str, a: &Analysis, thumb: &[u8]) -> Result<()> {
        let text = serde_json::to_string(a)?;
        let mut db = self.db();
        let tx = db.transaction()?;
        tx.execute("INSERT OR REPLACE INTO measured VALUES(?1, ?2, ?3)", params![key, VERSION, text])?;
        tx.execute("INSERT OR REPLACE INTO thumbs VALUES(?1, ?2)", params![key, thumb])?;
        Ok(tx.commit()?)
    }
    pub fn thumb(&self, key: &str) -> Option<Vec<u8>> {
        self.db()
            .prepare_cached("SELECT jpeg FROM thumbs WHERE key = ?1")
            .and_then(|mut q| q.query_row([key], |r| r.get(0)).optional())
            .ok()
            .flatten()
    }

    pub fn setting<T: for<'a> Deserialize<'a>>(&self, name: &str) -> Option<T> {
        let text: String =
            self.db().query_row("SELECT value FROM settings WHERE name = ?1", [name], |r| r.get(0)).ok()?;
        serde_json::from_str(&text).ok()
    }
    pub fn set_setting<T: Serialize>(&self, name: &str, value: &T) {
        if let Ok(text) = serde_json::to_string(value) {
            let _ = self.db().execute("INSERT OR REPLACE INTO settings VALUES(?1, ?2)", [name, &text]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_survive_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let k = key("IMG_1.JPG", 100, 5000);
        let m = Marks { flag: -1, stars: 3, label: 2 };
        Store::open(dir.path()).unwrap().set_marks([(k.as_str(), m)].into_iter()).unwrap();
        let again = Store::open(dir.path()).unwrap();
        assert_eq!(again.marks(&k), Some(m));
        assert_eq!(again.marks("other"), None);
    }

    #[test]
    fn the_key_ignores_case_and_sees_changes() {
        assert_eq!(key("A.JPG", 1, 4000), key("a.jpg", 1, 5000));
        assert_ne!(key("a.jpg", 1, 4000), key("a.jpg", 2, 4000));
    }
}
