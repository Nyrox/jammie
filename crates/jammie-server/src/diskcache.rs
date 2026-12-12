//! Disposable on-disk cache: originals fetched from storage, transcodes, resized artwork,
//! proxied remote artwork. Entries are produced at most once concurrently (per-key locks) and
//! evicted least-recently-used when the cache exceeds its size budget.
//!
//! The `staging/` directory (imports in progress) lives under the same root but is never evicted.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use dashmap::DashMap;
use jammie_core::Result;

#[derive(Clone)]
pub struct DiskCache {
    root: PathBuf,
    max_bytes: u64,
    locks: Arc<DashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

/// Cache areas (subdirectories).
#[derive(Debug, Clone, Copy)]
pub enum Area {
    Originals,
    Transcodes,
    Art,
    RemoteArt,
    Exports,
    /// MilkDrop presets for the visualizer (fetched from the preset pack on demand).
    Visualizer,
}

impl Area {
    const ALL: [Area; 6] = [Area::Originals, Area::Transcodes, Area::Art, Area::RemoteArt, Area::Exports, Area::Visualizer];

    fn dir(&self) -> &'static str {
        match self {
            Area::Originals => "originals",
            Area::Transcodes => "transcodes",
            Area::Art => "art",
            Area::RemoteArt => "remote-art",
            Area::Exports => "exports",
            Area::Visualizer => "visualizer",
        }
    }
}

impl DiskCache {
    pub fn new(root: PathBuf, max_bytes: u64) -> Result<Self> {
        for a in Area::ALL {
            std::fs::create_dir_all(root.join(a.dir()))?;
        }
        std::fs::create_dir_all(root.join("staging"))?;
        std::fs::create_dir_all(root.join("tmp"))?;
        Ok(Self { root, max_bytes, locks: Arc::new(DashMap::new()) })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn staging_dir(&self) -> PathBuf {
        self.root.join("staging")
    }

    /// A fresh unique directory under `tmp/` (caller removes it).
    pub fn temp_dir(&self) -> Result<PathBuf> {
        let d = self.root.join("tmp").join(jammie_core::ids::new_id());
        std::fs::create_dir_all(&d)?;
        Ok(d)
    }

    /// Path for a cache entry. `name` must be filesystem safe (we use hashes).
    pub fn path(&self, area: Area, name: &str) -> PathBuf {
        let shard = name.get(0..2).unwrap_or("00");
        self.root.join(area.dir()).join(shard).join(name)
    }

    /// Return the entry, producing it with `produce(tmp_path)` if missing. `produce` must write
    /// the complete file to the temporary path it is given; it is renamed into place on success.
    pub async fn get_or_create<F, Fut>(&self, area: Area, name: &str, produce: F) -> Result<PathBuf>
    where
        F: FnOnce(PathBuf) -> Fut,
        Fut: Future<Output = Result<()>>,
    {
        let path = self.path(area, name);
        if touch(&path) {
            return Ok(path);
        }
        let lock = self.locks.entry(path.to_string_lossy().to_string()).or_default().clone();
        let _guard = lock.lock().await;
        if touch(&path) {
            return Ok(path);
        }
        if let Some(parent) = path.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        let tmp = path.with_file_name(format!("{}.{}.tmp", name, jammie_core::ids::new_id()));
        let res = produce(tmp.clone()).await;
        match res {
            Ok(()) => {
                tokio::fs::rename(&tmp, &path).await?;
                self.locks.remove(&path.to_string_lossy().to_string());
                Ok(path)
            }
            Err(e) => {
                let _ = tokio::fs::remove_file(&tmp).await;
                self.locks.remove(&path.to_string_lossy().to_string());
                Err(e)
            }
        }
    }

    pub fn get(&self, area: Area, name: &str) -> Option<PathBuf> {
        let p = self.path(area, name);
        touch(&p).then_some(p)
    }

    pub async fn remove(&self, area: Area, name: &str) {
        let _ = tokio::fs::remove_file(self.path(area, name)).await;
    }

    /// Total bytes used by evictable areas.
    pub async fn usage(&self) -> u64 {
        let root = self.root.clone();
        tokio::task::spawn_blocking(move || scan(&root).iter().map(|(_, s, _)| s).sum())
            .await
            .unwrap_or(0)
    }

    /// Evict least-recently-used entries until under budget; also clears stale temp files.
    pub async fn evict(&self) -> u64 {
        let root = self.root.clone();
        let max = self.max_bytes;
        tokio::task::spawn_blocking(move || {
            let mut entries = scan(&root);
            let total: u64 = entries.iter().map(|(_, s, _)| s).sum();
            let mut freed = 0u64;
            if total > max {
                entries.sort_by_key(|(_, _, t)| *t);
                let target = max - max / 10; // hysteresis: free down to 90 %
                let mut cur = total;
                for (p, s, _) in entries {
                    if cur <= target {
                        break;
                    }
                    if std::fs::remove_file(&p).is_ok() {
                        cur -= s;
                        freed += s;
                    }
                }
            }
            // Leftover temp dirs older than a day.
            if let Ok(rd) = std::fs::read_dir(root.join("tmp")) {
                for e in rd.flatten() {
                    let old = e
                        .metadata()
                        .and_then(|m| m.modified())
                        .map(|t| t.elapsed().unwrap_or_default() > Duration::from_secs(86_400))
                        .unwrap_or(false);
                    if old {
                        let _ = std::fs::remove_dir_all(e.path());
                    }
                }
            }
            freed
        })
        .await
        .unwrap_or(0)
    }

    pub fn spawn_evictor(&self) {
        let c = self.clone();
        tokio::spawn(async move {
            let mut t = tokio::time::interval(Duration::from_secs(600));
            loop {
                t.tick().await;
                let freed = c.evict().await;
                if freed > 0 {
                    tracing::info!(freed_mb = freed / 1_048_576, "disk cache eviction");
                }
            }
        });
    }
}

/// Mark as recently used (mtime) and report existence.
fn touch(p: &Path) -> bool {
    match std::fs::OpenOptions::new().write(true).open(p) {
        Ok(f) => {
            let _ = f.set_modified(SystemTime::now());
            true
        }
        Err(_) => p.exists(),
    }
}

fn scan(root: &Path) -> Vec<(PathBuf, u64, SystemTime)> {
    let mut out = Vec::new();
    for a in Area::ALL {
        for e in walkdir::WalkDir::new(root.join(a.dir())).into_iter().flatten() {
            if e.file_type().is_file() {
                if let Ok(m) = e.metadata() {
                    out.push((e.path().to_path_buf(), m.len(), m.modified().unwrap_or(SystemTime::UNIX_EPOCH)));
                }
            }
        }
    }
    out
}
