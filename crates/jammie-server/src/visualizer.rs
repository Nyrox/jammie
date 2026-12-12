//! MilkDrop presets for the web client's visualizer, fetched on demand from the projectM
//! "Cream of the Crop" pack at a pinned commit and kept in the disk cache.
//!
//! The pack (~9,800 `.milk` files, ~120 MB) is not shipped with Jammie. The preset list comes
//! from GitHub's git tree API (one request, then cached) and each preset from
//! raw.githubusercontent.com the first time someone shows it. `JAMMIE_MILKDROP_URL` points at a
//! mirror or a local checkout instead (see [`Source`]). Only paths that appear in the index can
//! be requested, so the file endpoint can't be used to fetch anything else.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use arc_swap::ArcSwap;
use jammie_core::{Error, Result, ids};
use serde::{Deserialize, Serialize};

use crate::diskcache::{Area, DiskCache};

pub const PACK_REPO: &str = "projectM-visualizer/presets-cream-of-the-crop";
/// `master` as of 2025-10-08.
pub const PACK_COMMIT: &str = "0180df21f5e0bd39b9060cc5de420ed2f1f9e509";
/// Top-level folders that aren't standalone visuals.
const SKIP_CATEGORIES: &[&str] = &["! Transition"];
/// Largest preset we accept (the biggest in the pack is ~170 KB).
const MAX_PRESET_BYTES: usize = 1 << 20;
/// The tree listing is ~2 MB.
const MAX_INDEX_BYTES: usize = 32 << 20;
const SERVICE: &str = "preset pack";

/// Where presets come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// GitHub (default): the listing from `{api}/repos/{repo}/git/trees/{commit}?recursive=1`,
    /// files from `{raw}/{repo}/{commit}/{path}`.
    GitHub { api: String, raw: String },
    /// `JAMMIE_MILKDROP_URL=https://…`: a static copy of the pack. Files are read from
    /// `{url}/{path}`; the listing from `{url}/tree.json`, the GitHub tree API's answer for the
    /// commit saved as a file.
    Mirror(String),
    /// `JAMMIE_MILKDROP_URL=/path/to/checkout`: a local copy of the pack (air-gapped setups).
    Dir(PathBuf),
}

impl Default for Source {
    fn default() -> Self {
        Source::GitHub { api: "https://api.github.com".into(), raw: "https://raw.githubusercontent.com".into() }
    }
}

impl Source {
    /// From `JAMMIE_MILKDROP_URL` (unset: GitHub).
    pub fn from_env() -> Source {
        match std::env::var("JAMMIE_MILKDROP_URL").ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty()) {
            None => Source::default(),
            Some(v) if v.starts_with("http://") || v.starts_with("https://") => Source::Mirror(v.trim_end_matches('/').to_string()),
            Some(v) => Source::Dir(PathBuf::from(v)),
        }
    }

    /// Distinguishes cache entries of different sources.
    fn key(&self) -> String {
        match self {
            Source::GitHub { raw, .. } => format!("gh|{raw}|{PACK_REPO}|{PACK_COMMIT}"),
            Source::Mirror(u) => format!("mirror|{u}"),
            Source::Dir(d) => format!("dir|{}", d.display()),
        }
    }

    /// URL of a file in the pack, each path segment percent-encoded.
    fn file_url(&self, path: &str) -> Result<url::Url> {
        let base = match self {
            Source::GitHub { raw, .. } => format!("{}/{PACK_REPO}/{PACK_COMMIT}", raw.trim_end_matches('/')),
            Source::Mirror(u) => u.clone(),
            Source::Dir(_) => return Err(Error::other("no URL for a local preset directory")),
        };
        let mut u = url::Url::parse(&base).map_err(|e| Error::invalid(format!("JAMMIE_MILKDROP_URL: {e}")))?;
        u.path_segments_mut()
            .map_err(|_| Error::invalid("JAMMIE_MILKDROP_URL can't be a base URL"))?
            .pop_if_empty()
            .extend(path.split('/'));
        Ok(u)
    }
}

/// The preset list sent to clients.
#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct PresetIndex {
    /// Where the pack comes from (for credits), e.g. its GitHub page at the pinned commit.
    pub source_url: String,
    pub commit: String,
    /// Preset paths, `Category/Group/Name.milk`, sorted.
    pub presets: Vec<String>,
}

struct Loaded {
    index: Arc<PresetIndex>,
    paths: HashSet<String>,
}

pub struct Presets {
    source: ArcSwap<Source>,
    loaded: tokio::sync::Mutex<Option<Arc<Loaded>>>,
}

#[derive(Deserialize)]
struct Tree {
    tree: Vec<TreeEntry>,
    #[serde(default)]
    truncated: bool,
}

#[derive(Deserialize)]
struct TreeEntry {
    path: String,
    #[serde(rename = "type")]
    kind: String,
}

/// Whether `path` is a preset we list: a `.milk` file inside a category folder, not a
/// transition, with no odd path components.
pub fn listable(path: &str) -> bool {
    let parts: Vec<&str> = path.split('/').collect();
    parts.len() >= 2
        && path.to_ascii_lowercase().ends_with(".milk")
        && !SKIP_CATEGORIES.contains(&parts[0])
        && parts.iter().all(|p| !p.is_empty() && *p != "." && *p != ".." && !p.contains('\\'))
}

impl Presets {
    pub fn new(source: Source) -> Self {
        Self { source: ArcSwap::from_pointee(source), loaded: tokio::sync::Mutex::new(None) }
    }

    pub fn source(&self) -> Arc<Source> {
        self.source.load_full()
    }

    /// Switch sources (tests, mostly). Forgets the in-memory index.
    #[cfg(test)]
    pub async fn set_source(&self, source: Source) {
        self.source.store(Arc::new(source));
        *self.loaded.lock().await = None;
    }

    async fn loaded(&self, http: &reqwest::Client, cache: &DiskCache) -> Result<Arc<Loaded>> {
        let mut slot = self.loaded.lock().await;
        if let Some(l) = slot.as_ref() {
            return Ok(l.clone());
        }
        let source = self.source();
        if let Source::Dir(_) = source.as_ref() {
            // Cheap to list, and a local checkout may change: don't cache it on disk.
            let index = build_index(&source, http).await?;
            let paths = index.presets.iter().cloned().collect();
            let l = Arc::new(Loaded { index: Arc::new(index), paths });
            *slot = Some(l.clone());
            return Ok(l);
        }
        let name = format!("index-{}.json", ids::sha256_hex(source.key()));
        let path = {
            let source = source.clone();
            let http = http.clone();
            cache
                .get_or_create(Area::Visualizer, &name, move |tmp| async move {
                    let index = build_index(&source, &http).await?;
                    tokio::fs::write(&tmp, serde_json::to_vec(&index)?).await?;
                    Ok(())
                })
                .await?
        };
        let index: PresetIndex = serde_json::from_slice(&tokio::fs::read(&path).await?)?;
        let paths = index.presets.iter().cloned().collect();
        let l = Arc::new(Loaded { index: Arc::new(index), paths });
        *slot = Some(l.clone());
        Ok(l)
    }

    pub async fn index(&self, http: &reqwest::Client, cache: &DiskCache) -> Result<Arc<PresetIndex>> {
        Ok(self.loaded(http, cache).await?.index.clone())
    }

    /// The raw `.milk` file at `path` (which must be in the index).
    pub async fn preset(&self, http: &reqwest::Client, cache: &DiskCache, path: &str) -> Result<Vec<u8>> {
        let l = self.loaded(http, cache).await?;
        if !l.paths.contains(path) {
            return Err(Error::not_found("preset"));
        }
        self.file(http, cache, path, MAX_PRESET_BYTES).await
    }

    /// The pack's license note.
    pub async fn license(&self, http: &reqwest::Client, cache: &DiskCache) -> Result<Vec<u8>> {
        self.file(http, cache, "LICENSE.md", 64 << 10).await
    }

    async fn file(&self, http: &reqwest::Client, cache: &DiskCache, path: &str, max: usize) -> Result<Vec<u8>> {
        let source = self.source();
        if let Source::Dir(dir) = source.as_ref() {
            // `path` is a listed preset or a fixed name, so it can't leave the directory.
            let bytes = tokio::fs::read(dir.join(path)).await.map_err(|e| match e.kind() {
                std::io::ErrorKind::NotFound => Error::not_found(path),
                _ => Error::from(e),
            })?;
            return if bytes.len() > max { Err(Error::invalid("file too large")) } else { Ok(bytes) };
        }
        let name = format!("{}.milk", ids::sha256_hex(format!("{}|{path}", source.key())));
        let url = source.file_url(path)?;
        let http = http.clone();
        let p = cache
            .get_or_create(Area::Visualizer, &name, move |tmp| async move {
                let bytes = fetch(&http, url, Duration::from_secs(20), max).await?;
                tokio::fs::write(&tmp, &bytes).await?;
                Ok(())
            })
            .await?;
        Ok(tokio::fs::read(&p).await?)
    }
}

async fn fetch(http: &reqwest::Client, url: url::Url, timeout: Duration, max: usize) -> Result<bytes::Bytes> {
    let res = http
        .get(url.clone())
        .header(reqwest::header::ACCEPT, "application/vnd.github+json, */*")
        .timeout(timeout)
        .send()
        .await
        .map_err(|e| Error::upstream(SERVICE, format!("{}: {e}", url.host_str().unwrap_or("?"))))?;
    let status = res.status();
    if status == reqwest::StatusCode::NOT_FOUND {
        return Err(Error::not_found(format!("{url} on the preset source")));
    }
    if !status.is_success() {
        let hint = if status == reqwest::StatusCode::FORBIDDEN || status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            " (rate limited? set JAMMIE_MILKDROP_URL to use a mirror)"
        } else {
            ""
        };
        return Err(Error::upstream(SERVICE, format!("HTTP {status} from {}{hint}", url.host_str().unwrap_or("?"))));
    }
    let bytes = res.bytes().await.map_err(|e| Error::upstream(SERVICE, e))?;
    if bytes.len() > max {
        return Err(Error::upstream(SERVICE, "file too large"));
    }
    Ok(bytes)
}

async fn build_index(source: &Source, http: &reqwest::Client) -> Result<PresetIndex> {
    let mut presets: Vec<String> = match source {
        Source::Dir(dir) => {
            let dir = dir.clone();
            tokio::task::spawn_blocking(move || -> Result<Vec<String>> {
                if !dir.is_dir() {
                    return Err(Error::NotConfigured(format!("JAMMIE_MILKDROP_URL: {} is not a directory", dir.display())));
                }
                Ok(walkdir::WalkDir::new(&dir)
                    .into_iter()
                    .filter_entry(|e| e.file_name() != ".git")
                    .flatten()
                    .filter(|e| e.file_type().is_file())
                    .filter_map(|e| {
                        let rel = e.path().strip_prefix(&dir).ok()?;
                        let parts: Option<Vec<&str>> = rel.components().map(|c| c.as_os_str().to_str()).collect();
                        Some(parts?.join("/"))
                    })
                    .collect())
            })
            .await
            .map_err(|e| Error::other(e.to_string()))??
        }
        Source::GitHub { api, .. } => {
            let url = format!("{}/repos/{PACK_REPO}/git/trees/{PACK_COMMIT}?recursive=1", api.trim_end_matches('/'));
            let url = url::Url::parse(&url).map_err(|e| Error::invalid(e.to_string()))?;
            tree_paths(&fetch(http, url, Duration::from_secs(60), MAX_INDEX_BYTES).await?)?
        }
        Source::Mirror(_) => tree_paths(&fetch(http, source.file_url("tree.json")?, Duration::from_secs(60), MAX_INDEX_BYTES).await?)?,
    };
    presets.retain(|p| listable(p));
    presets.sort();
    if presets.is_empty() {
        return Err(Error::upstream(SERVICE, "the preset source lists no presets"));
    }
    let source_url = match source {
        Source::GitHub { .. } => format!("https://github.com/{PACK_REPO}/tree/{PACK_COMMIT}"),
        Source::Mirror(u) => u.clone(),
        Source::Dir(_) => format!("https://github.com/{PACK_REPO}"),
    };
    Ok(PresetIndex { source_url, commit: PACK_COMMIT.into(), presets })
}

fn tree_paths(body: &[u8]) -> Result<Vec<String>> {
    let tree: Tree = serde_json::from_slice(body).map_err(|e| Error::upstream(SERVICE, format!("unexpected tree listing: {e}")))?;
    if tree.truncated {
        tracing::warn!("the preset pack's tree listing was truncated; some presets are missing");
    }
    Ok(tree.tree.into_iter().filter(|e| e.kind == "blob").map(|e| e.path).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listable_paths() {
        assert!(listable("Dancer/Aurora/a b & c.milk"));
        assert!(listable("Fractal/x.MILK"));
        assert!(!listable("! Transition/fade.milk"));
        assert!(!listable("top.milk"));
        assert!(!listable("Dancer/readme.md"));
        assert!(!listable("Dancer/../x.milk"));
        assert!(!listable("Dancer//x.milk"));
        assert!(!listable("Dancer/a\\b.milk"));
    }

    #[test]
    fn source_from_env_value_and_urls() {
        let gh = Source::default();
        assert_eq!(
            gh.file_url("Dancer/A b/x #1.milk").unwrap().as_str(),
            format!("https://raw.githubusercontent.com/{PACK_REPO}/{PACK_COMMIT}/Dancer/A%20b/x%20%231.milk")
        );
        let m = Source::Mirror("http://mirror.lan/milk".into());
        assert_eq!(m.file_url("tree.json").unwrap().as_str(), "http://mirror.lan/milk/tree.json");
        assert!(Source::Dir("/x".into()).file_url("a").is_err());
    }
}
