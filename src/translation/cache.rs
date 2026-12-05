//! SHA-256 keyed SQLite translation cache.

use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection};

use crate::error::{AppError, Result};
use crate::util::sha256_hex;

pub struct Cache {
    conn: Mutex<Connection>,
}

impl Cache {
    /// Open (creating if needed) the cache database at `path`.
    pub fn open(path: &Path) -> Result<Cache> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(|e| AppError::io(parent, e))?;
            }
        }
        let conn = Connection::open(path)
            .map_err(|e| AppError::Cache(format!("{}: {e}", path.display())))?;
        conn.busy_timeout(Duration::from_secs(10))
            .map_err(|e| AppError::Cache(e.to_string()))?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             CREATE TABLE IF NOT EXISTS translations (
                 key TEXT PRIMARY KEY,
                 provider TEXT NOT NULL,
                 source TEXT NOT NULL,
                 target TEXT NOT NULL,
                 value TEXT NOT NULL,
                 created_at INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS idx_lookup
                 ON translations(provider, source, target);",
        )
        .map_err(|e| AppError::Cache(e.to_string()))?;
        Ok(Cache {
            conn: Mutex::new(conn),
        })
    }

    /// Cache key for one source string.
    pub fn key(provider: &str, source: &str, target: &str, text: &str) -> String {
        sha256_hex(format!("{provider}\0{source}\0{target}\0{text}").as_bytes())
    }

    pub fn get(&self, key: &str) -> Result<Option<String>> {
        let conn = self.conn.lock().expect("cache mutex poisoned");
        let mut stmt = conn
            .prepare("SELECT value FROM translations WHERE key = ?1")
            .map_err(|e| AppError::Cache(e.to_string()))?;
        let mut rows = stmt
            .query(params![key])
            .map_err(|e| AppError::Cache(e.to_string()))?;
        match rows.next().map_err(|e| AppError::Cache(e.to_string()))? {
            Some(row) => {
                let value: String = row.get(0).map_err(|e| AppError::Cache(e.to_string()))?;
                Ok(Some(value))
            }
            None => Ok(None),
        }
    }

    pub fn put(
        &self,
        key: &str,
        provider: &str,
        source: &str,
        target: &str,
        value: &str,
    ) -> Result<()> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let conn = self.conn.lock().expect("cache mutex poisoned");
        conn.execute(
            "INSERT OR REPLACE INTO translations
                 (key, provider, source, target, value, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![key, provider, source, target, value, now],
        )
        .map_err(|e| AppError::Cache(e.to_string()))?;
        Ok(())
    }

    /// Delete every cached translation. Returns the number of rows removed.
    pub fn clear(&self) -> Result<usize> {
        let conn = self.conn.lock().expect("cache mutex poisoned");
        conn.execute("DELETE FROM translations", [])
            .map_err(|e| AppError::Cache(e.to_string()))
    }

    pub fn len(&self) -> Result<usize> {
        let conn = self.conn.lock().expect("cache mutex poisoned");
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM translations", [], |row| row.get(0))
            .map_err(|e| AppError::Cache(e.to_string()))?;
        Ok(count as usize)
    }

    pub fn is_empty(&self) -> Result<bool> {
        Ok(self.len()? == 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cache() -> (tempfile::TempDir, Cache) {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::open(&dir.path().join("c.db")).unwrap();
        (dir, cache)
    }

    #[test]
    fn round_trips_a_value() {
        let (_d, cache) = cache();
        let key = Cache::key("google", "auto", "es", "hola");
        assert_eq!(cache.get(&key).unwrap(), None);
        cache.put(&key, "google", "auto", "es", "hello").unwrap();
        assert_eq!(cache.get(&key).unwrap().as_deref(), Some("hello"));
    }

    #[test]
    fn keys_differ_by_input() {
        let a = Cache::key("google", "auto", "es", "hola");
        let b = Cache::key("google", "auto", "es", "halo");
        let c = Cache::key("google", "auto", "fr", "hola");
        let d = Cache::key("deepl", "auto", "es", "hola");
        assert_ne!(a, b);
        assert_ne!(a, c);
        assert_ne!(a, d);
        assert_eq!(a.len(), 64);
    }

    #[test]
    fn overwrites_on_conflict() {
        let (_d, cache) = cache();
        let key = Cache::key("google", "auto", "es", "x");
        cache.put(&key, "google", "auto", "es", "one").unwrap();
        cache.put(&key, "google", "auto", "es", "two").unwrap();
        assert_eq!(cache.get(&key).unwrap().as_deref(), Some("two"));
    }

    #[test]
    fn clears_all_rows() {
        let (_d, cache) = cache();
        for i in 0..3 {
            let key = Cache::key("google", "auto", "es", &i.to_string());
            cache.put(&key, "google", "auto", "es", "v").unwrap();
        }
        assert_eq!(cache.len().unwrap(), 3);
        assert_eq!(cache.clear().unwrap(), 3);
        assert_eq!(cache.len().unwrap(), 0);
    }

    #[test]
    fn creates_missing_parent_directory() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("deep").join("c.db");
        let cache = Cache::open(&path).unwrap();
        assert!(path.exists());
        assert_eq!(cache.len().unwrap(), 0);
    }
}
