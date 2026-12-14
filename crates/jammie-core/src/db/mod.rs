//! SQLite access: one serialised writer connection + a small pool of readers (WAL mode).
//!
//! All closures run on tokio's blocking pool. Writes run inside an `IMMEDIATE` transaction.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rusqlite::functions::FunctionFlags;
use rusqlite::{Connection, OpenFlags, Transaction, TransactionBehavior};
use tokio::sync::Semaphore;

use crate::{Error, Result, text, time};

pub mod util;

/// Ordered list of migrations. `PRAGMA user_version` stores how many have been applied.
const MIGRATIONS: &[&str] = &[
    include_str!("migrations/0001_init.sql"),
    include_str!("migrations/0002_server.sql"),
    include_str!("migrations/0003_override_previous.sql"),
    include_str!("migrations/0004_release_popularity.sql"),
    include_str!("migrations/0005_not_interested.sql"),
];

#[derive(Clone)]
pub struct Db {
    inner: Arc<Inner>,
}

struct Inner {
    path: PathBuf,
    writer: tokio::sync::Mutex<Option<Connection>>,
    readers: Mutex<Vec<Connection>>,
    reader_permits: Semaphore,
}

impl Db {
    /// Open (creating if needed) the database at `path` and run migrations.
    pub async fn open(path: impl AsRef<Path>, readers: usize) -> Result<Db> {
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let p = path.clone();
        let writer = tokio::task::spawn_blocking(move || -> Result<Connection> {
            let mut conn = open_connection(&p)?;
            migrate(&mut conn)?;
            Ok(conn)
        })
        .await
        .map_err(|e| Error::other(e))??;
        let readers = readers.max(1);
        Ok(Db {
            inner: Arc::new(Inner {
                path,
                writer: tokio::sync::Mutex::new(Some(writer)),
                readers: Mutex::new(Vec::new()),
                reader_permits: Semaphore::new(readers),
            }),
        })
    }

    pub fn path(&self) -> &Path {
        &self.inner.path
    }

    /// Run `f` with a read-only snapshot connection.
    pub async fn read<T, F>(&self, f: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&Connection) -> Result<T> + Send + 'static,
    {
        let _permit = self.inner.reader_permits.acquire().await.map_err(|e| Error::other(e))?;
        let conn = self.inner.readers.lock().unwrap().pop();
        let path = self.inner.path.clone();
        let (conn, res) = tokio::task::spawn_blocking(move || {
            let conn = match conn {
                Some(c) => c,
                None => match open_connection(&path) {
                    Ok(c) => c,
                    Err(e) => return (None, Err(e)),
                },
            };
            let res = f(&conn);
            (Some(conn), res)
        })
        .await
        .map_err(|e| Error::other(format!("db reader task failed: {e}")))?;
        if let Some(conn) = conn {
            self.inner.readers.lock().unwrap().push(conn);
        }
        res
    }

    /// Run `f` inside an IMMEDIATE write transaction. Commits if `f` returns Ok.
    pub async fn write<T, F>(&self, f: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&Transaction) -> Result<T> + Send + 'static,
    {
        self.with_writer(move |conn| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let out = f(&tx)?;
            tx.commit()?;
            Ok(out)
        })
        .await
    }

    /// Run `f` with the raw writer connection (no implicit transaction). For PRAGMAs, VACUUM, etc.
    pub async fn with_writer<T, F>(&self, f: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> Result<T> + Send + 'static,
    {
        let mut guard = self.inner.writer.lock().await;
        let conn = guard.take();
        let path = self.inner.path.clone();
        let joined = tokio::task::spawn_blocking(move || {
            let mut conn = match conn {
                Some(c) => c,
                None => match open_connection(&path) {
                    Ok(c) => c,
                    Err(e) => return (None, Err(e)),
                },
            };
            let res = f(&mut conn);
            (Some(conn), res)
        })
        .await;
        match joined {
            Ok((conn, res)) => {
                *guard = conn;
                res
            }
            // Panic inside the closure: the connection is dropped (transaction rolled back);
            // a fresh one is opened lazily next time.
            Err(e) => Err(Error::other(format!("db writer task failed: {e}"))),
        }
    }

    /// Snapshot the database into `dest` (consistent, compacted copy).
    pub async fn snapshot_to(&self, dest: PathBuf) -> Result<()> {
        let _ = std::fs::remove_file(&dest);
        self.read(move |conn| {
            conn.execute("VACUUM INTO ?1", [dest.to_string_lossy().as_ref()])?;
            Ok(())
        })
        .await
    }

    /// Run `PRAGMA optimize` and checkpoint the WAL. Cheap; call periodically.
    pub async fn maintenance(&self) -> Result<()> {
        self.with_writer(|conn| {
            conn.execute_batch("PRAGMA optimize;")?;
            let _: (i64, i64, i64) =
                conn.query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            Ok(())
        })
        .await
    }
}

/// Open a connection with Jammie's pragmas and custom functions registered.
pub fn open_connection(path: &Path) -> Result<Connection> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(Duration::from_secs(15))?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.pragma_update(None, "temp_store", "MEMORY")?;
    conn.pragma_update(None, "mmap_size", 268_435_456i64)?;
    conn.pragma_update(None, "cache_size", -32_000i64)?;
    register_functions(&conn)?;
    Ok(conn)
}

/// Custom SQL functions available on every connection:
/// `jm_now()` (unix ms), `jm_fold(text)`, `jm_translit(text)`, `jm_match_key(text)`,
/// `jm_sort_key(text)`, `jm_similarity(a, b)`.
pub fn register_functions(conn: &Connection) -> Result<()> {
    let det = FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC | FunctionFlags::SQLITE_INNOCUOUS;
    conn.create_scalar_function("jm_now", 0, FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_INNOCUOUS, |_| {
        Ok(time::now_ms())
    })?;
    fn text_fn(
        conn: &Connection,
        name: &str,
        flags: FunctionFlags,
        f: fn(&str) -> String,
    ) -> rusqlite::Result<()> {
        conn.create_scalar_function(name, 1, flags, move |ctx| {
            let v: Option<String> = ctx.get(0)?;
            Ok(v.map(|s| f(&s)))
        })
    }
    text_fn(conn, "jm_fold", det, text::fold)?;
    text_fn(conn, "jm_translit", det, text::translit)?;
    text_fn(conn, "jm_match_key", det, text::match_key)?;
    text_fn(conn, "jm_sort_key", det, text::sort_key)?;
    conn.create_scalar_function("jm_similarity", 2, det, |ctx| {
        let a: Option<String> = ctx.get(0)?;
        let b: Option<String> = ctx.get(1)?;
        Ok(match (a, b) {
            (Some(a), Some(b)) => text::title_similarity(&a, &b),
            _ => 0.0,
        })
    })?;
    Ok(())
}

fn migrate(conn: &mut Connection) -> Result<()> {
    let current: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(current as usize) {
        let version = i as i64 + 1;
        tracing::info!(version, "applying database migration");
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", version)?;
        tx.commit()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn migrations_and_triggers() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(dir.path().join("t.db"), 2).await.unwrap();
        db.write(|tx| {
            tx.execute(
                "INSERT INTO artists (id, name, name_fold, sort_name, sort_key, created_at, updated_at)
                 VALUES ('A1', 'Björk', jm_match_key('Björk'), 'Björk', jm_sort_key('Björk'), 0, 0)",
                [],
            )?;
            tx.execute("UPDATE artists SET bio = 'x' WHERE id = 'A1'", [])?;
            Ok(())
        })
        .await
        .unwrap();
        let (n, seq, fold): (i64, i64, String) = db
            .read(|c| {
                Ok(c.query_row(
                    "SELECT COUNT(*), MAX(seq), (SELECT name_fold FROM artists) FROM change_log",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )?)
            })
            .await
            .unwrap();
        assert_eq!(n, 1, "change log compacted to one row per entity");
        assert_eq!(seq, 2, "update moved the entity forward in the feed");
        assert_eq!(fold, "bjork");
        let dirty: i64 = db.read(|c| Ok(c.query_row("SELECT COUNT(*) FROM search_dirty", [], |r| r.get(0))?)).await.unwrap();
        assert_eq!(dirty, 1);
    }
}
