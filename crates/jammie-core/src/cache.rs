//! Provider response cache: in-memory LRU in front of the `provider_cache` SQLite table.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use rusqlite::OptionalExtension;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::db::Db;
use crate::{Result, time};

#[derive(Clone)]
pub struct ProviderCache {
    db: Option<Db>,
    mem: moka::future::Cache<String, Arc<str>>,
}

impl ProviderCache {
    pub fn new(db: Db) -> Self {
        Self { db: Some(db), mem: mem_cache() }
    }

    /// Cache that never persists (tests, CLI tools).
    pub fn memory_only() -> Self {
        Self { db: None, mem: mem_cache() }
    }

    pub async fn get<T: DeserializeOwned>(&self, key: &str) -> Option<T> {
        if let Some(v) = self.mem.get(key).await {
            return serde_json::from_str(&v).ok();
        }
        let db = self.db.as_ref()?;
        let k = key.to_string();
        let raw: Option<String> = db
            .read(move |c| {
                Ok(c.query_row(
                    "SELECT value FROM provider_cache WHERE key = ?1 AND (expires_at IS NULL OR expires_at > ?2)",
                    rusqlite::params![k, time::now_ms()],
                    |r| r.get(0),
                )
                .optional()?)
            })
            .await
            .ok()
            .flatten();
        let raw = raw?;
        self.mem.insert(key.to_string(), Arc::from(raw.as_str())).await;
        serde_json::from_str(&raw).ok()
    }

    /// Store a value. `ttl = None` keeps it forever.
    pub async fn put<T: Serialize>(&self, key: &str, value: &T, ttl: Option<Duration>) {
        let Ok(raw) = serde_json::to_string(value) else { return };
        self.mem.insert(key.to_string(), Arc::from(raw.as_str())).await;
        if let Some(db) = &self.db {
            let k = key.to_string();
            let now = time::now_ms();
            let exp = ttl.map(|t| now + t.as_millis() as i64);
            let res = db
                .write(move |tx| {
                    tx.execute(
                        "INSERT INTO provider_cache (key, value, fetched_at, expires_at) VALUES (?1, ?2, ?3, ?4)
                         ON CONFLICT(key) DO UPDATE SET value = excluded.value, fetched_at = excluded.fetched_at, expires_at = excluded.expires_at",
                        rusqlite::params![k, raw, now, exp],
                    )?;
                    Ok(())
                })
                .await;
            if let Err(e) = res {
                tracing::warn!(error = %e, "failed to persist provider cache entry");
            }
        }
    }

    /// Return the cached value or compute, store and return it. Errors are not cached.
    pub async fn get_or_fetch<T, F, Fut>(&self, key: &str, ttl: Option<Duration>, fetch: F) -> Result<T>
    where
        T: Serialize + DeserializeOwned,
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<T>>,
    {
        if let Some(v) = self.get(key).await {
            return Ok(v);
        }
        let v = fetch().await?;
        self.put(key, &v, ttl).await;
        Ok(v)
    }

    pub async fn invalidate(&self, key: &str) {
        self.mem.invalidate(key).await;
        if let Some(db) = &self.db {
            let k = key.to_string();
            let _ = db.write(move |tx| Ok(tx.execute("DELETE FROM provider_cache WHERE key = ?1", [k])?)).await;
        }
    }

    /// Remove all entries whose key starts with `prefix`.
    pub async fn invalidate_prefix(&self, prefix: &str) {
        self.mem.invalidate_all();
        if let Some(db) = &self.db {
            let p = format!("{}%", prefix.replace('%', "\\%").replace('_', "\\_"));
            let _ = db
                .write(move |tx| Ok(tx.execute("DELETE FROM provider_cache WHERE key LIKE ?1 ESCAPE '\\'", [p])?))
                .await;
        }
    }

    pub async fn purge_expired(&self) -> Result<usize> {
        let Some(db) = &self.db else { return Ok(0) };
        db.write(|tx| Ok(tx.execute("DELETE FROM provider_cache WHERE expires_at IS NOT NULL AND expires_at < jm_now()", [])?))
            .await
    }
}

fn mem_cache() -> moka::future::Cache<String, Arc<str>> {
    moka::future::Cache::builder()
        .weigher(|k: &String, v: &Arc<str>| (k.len() + v.len()).min(u32::MAX as usize) as u32)
        .max_capacity(64 * 1024 * 1024)
        .time_to_idle(Duration::from_secs(30 * 60))
        .build()
}
