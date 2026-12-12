//! Process configuration from environment variables (12-factor; ConfigMap/Secret friendly).
//!
//! Runtime-changeable settings (API keys, preferences) live in the `settings` table instead and
//! are edited through the UI.

use std::env;
use std::path::PathBuf;
use std::sync::OnceLock;

use crate::{Error, Result};

#[derive(Debug, Clone)]
pub struct Config {
    /// `JAMMIE_LISTEN` — bind address. Default `0.0.0.0:8080`.
    pub listen: String,
    /// `JAMMIE_PUBLIC_URL` — externally visible base URL (OAuth callbacks, links).
    pub public_url: Option<String>,
    /// `JAMMIE_DATA_DIR` — persistent state (SQLite). Default `./data`.
    pub data_dir: PathBuf,
    /// `JAMMIE_CACHE_DIR` — disposable cache (transcodes, originals, artwork, staging).
    pub cache_dir: PathBuf,
    /// `JAMMIE_CACHE_MAX_GB` — soft limit for the disk cache. Default 20.
    pub cache_max_bytes: u64,
    pub storage: StorageConfig,
    /// `JAMMIE_OWNER_USERNAME` / `JAMMIE_OWNER_PASSWORD` — create the owner account on first
    /// start without the setup screen (useful for GitOps).
    pub owner_username: Option<String>,
    pub owner_password: Option<String>,
    /// `JAMMIE_FFMPEG`, `JAMMIE_FFPROBE`, `JAMMIE_YTDLP` — binary paths.
    pub ffmpeg: String,
    pub ffprobe: String,
    pub ytdlp: String,
    /// `JAMMIE_YTDLP_AUTO_UPDATE` — keep a self-updated yt-dlp copy in the cache dir.
    pub ytdlp_auto_update: bool,
    /// `JAMMIE_WEB_DIR` — serve the web client from this directory instead of the embedded build.
    pub web_dir: Option<PathBuf>,
    /// `JAMMIE_SECURE_COOKIES` — set `Secure` on session cookies (default: public URL is https).
    pub secure_cookies: bool,
    /// `JAMMIE_HTTP_CONTACT` — contact info appended to the user agent (MusicBrainz etiquette).
    pub http_contact: Option<String>,
    /// `JAMMIE_IMPORT_ROOTS` — `:`/`;` separated server paths the folder importer may read.
    pub import_roots: Vec<PathBuf>,
    pub backup: BackupConfig,
    pub workers: WorkerConfig,
    /// `JAMMIE_LOG_FORMAT` — `text` (default) or `json`.
    pub log_json: bool,
}

#[derive(Debug, Clone)]
pub enum StorageConfig {
    /// `JAMMIE_STORAGE=fs` — objects under a local directory (`JAMMIE_FS_ROOT`, default `<data>/media`).
    Filesystem { root: PathBuf },
    /// `JAMMIE_STORAGE=s3` (default when `JAMMIE_S3_BUCKET` is set).
    S3(S3Config),
}

#[derive(Debug, Clone)]
pub struct S3Config {
    /// `JAMMIE_S3_ENDPOINT` — e.g. `http://minio:9000`. Unset = AWS.
    pub endpoint: Option<String>,
    /// `JAMMIE_S3_REGION` (or `AWS_REGION`). Default `us-east-1`.
    pub region: String,
    /// `JAMMIE_S3_BUCKET`.
    pub bucket: String,
    /// `JAMMIE_S3_ACCESS_KEY_ID` / `JAMMIE_S3_SECRET_ACCESS_KEY` (or `AWS_*`).
    pub access_key_id: Option<String>,
    pub secret_access_key: Option<String>,
    /// `JAMMIE_S3_PATH_STYLE` — default true when a custom endpoint is set.
    pub path_style: bool,
    /// `JAMMIE_S3_PREFIX` — key prefix inside the bucket (e.g. `jammie/`).
    pub prefix: String,
    /// `JAMMIE_S3_REDIRECT` — redirect clients to presigned URLs instead of proxying bytes.
    pub redirect: bool,
}

#[derive(Debug, Clone)]
pub struct BackupConfig {
    /// `JAMMIE_BACKUP_INTERVAL_HOURS` — 0 disables. Default 6.
    pub interval_hours: u64,
    /// `JAMMIE_BACKUP_KEEP` — number of snapshots retained. Default 14.
    pub keep: usize,
    /// `JAMMIE_BACKUP_RESTORE` — restore latest snapshot when the DB file is missing. Default true.
    pub restore_on_empty: bool,
}

#[derive(Debug, Clone)]
pub struct WorkerConfig {
    /// `JAMMIE_WORKERS_DOWNLOAD` — concurrent downloads. Default 3.
    pub downloads: usize,
    /// `JAMMIE_WORKERS_ANALYSIS` — concurrent CPU-heavy analysis jobs. Default cores/2.
    pub analysis: usize,
    /// `JAMMIE_WORKERS_GENERAL` — everything else. Default 4.
    pub general: usize,
}

fn var(name: &str) -> Option<String> {
    env::var(name).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

fn flag(name: &str, default: bool) -> Result<bool> {
    match var(name) {
        None => Ok(default),
        Some(v) => match v.to_ascii_lowercase().as_str() {
            "1" | "true" | "yes" | "on" => Ok(true),
            "0" | "false" | "no" | "off" => Ok(false),
            _ => Err(Error::invalid(format!("{name} must be a boolean, got {v:?}"))),
        },
    }
}

fn num<T: std::str::FromStr>(name: &str, default: T) -> Result<T> {
    match var(name) {
        None => Ok(default),
        Some(v) => v.parse().map_err(|_| Error::invalid(format!("{name} must be a number, got {v:?}"))),
    }
}

/// `JAMMIE_ALLOWED_ORIGINS` — comma-separated origins (`https://music.lan,http://192.168.1.5:8080`)
/// whose pages may use the session cookie for state-changing requests and the websocket, besides
/// the request's own host and `JAMMIE_PUBLIC_URL`. Needed when a reverse proxy rewrites `Host`
/// without sending `X-Forwarded-Host`. Empty by default. This does not enable CORS.
///
/// Read once and validated by [`Config::from_env`]. It is not a [`Config`] field so the struct
/// literals in tests elsewhere don't all need updating.
pub fn allowed_origins() -> &'static [String] {
    static ORIGINS: OnceLock<Vec<String>> = OnceLock::new();
    ORIGINS.get_or_init(|| parse_origins(var("JAMMIE_ALLOWED_ORIGINS").as_deref()).unwrap_or_default())
}

fn parse_origins(v: Option<&str>) -> Result<Vec<String>> {
    v.unwrap_or("")
        .split(',')
        .map(str::trim)
        .filter(|o| !o.is_empty())
        .map(|o| {
            normalize_origin(o).ok_or_else(|| {
                Error::invalid(format!("JAMMIE_ALLOWED_ORIGINS entries must look like https://host[:port], got {o:?}"))
            })
        })
        .collect()
}

/// `scheme://host[:port]`, lowercased, without a trailing slash or the scheme's default port, so
/// origins compare as strings. `None` for anything else, including the opaque origin `null`.
pub fn normalize_origin(s: &str) -> Option<String> {
    let s = s.trim();
    let (scheme, authority) = s.strip_suffix('/').unwrap_or(s).split_once("://")?;
    let scheme_ok = scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c));
    let authority_ok = !authority.is_empty()
        && !authority.starts_with(':')
        && !authority.contains(|c: char| c.is_whitespace() || c.is_control() || "/?#@\\".contains(c));
    if !scheme_ok || !authority_ok {
        return None;
    }
    let (scheme, authority) = (scheme.to_ascii_lowercase(), authority.to_ascii_lowercase());
    let default_port = match scheme.as_str() {
        "http" => Some(":80"),
        "https" => Some(":443"),
        _ => None,
    };
    let authority = default_port.and_then(|p| authority.strip_suffix(p)).unwrap_or(&authority);
    Some(format!("{scheme}://{authority}"))
}

impl Config {
    pub fn from_env() -> Result<Config> {
        let data_dir = PathBuf::from(var("JAMMIE_DATA_DIR").unwrap_or_else(|| "./data".into()));
        let cache_dir = var("JAMMIE_CACHE_DIR").map(PathBuf::from).unwrap_or_else(|| data_dir.join("cache"));
        let public_url = var("JAMMIE_PUBLIC_URL").map(|u| u.trim_end_matches('/').to_string());

        let storage_kind = var("JAMMIE_STORAGE")
            .unwrap_or_else(|| if var("JAMMIE_S3_BUCKET").is_some() { "s3".into() } else { "fs".into() });
        let storage = match storage_kind.as_str() {
            "fs" | "filesystem" | "local" => StorageConfig::Filesystem {
                root: var("JAMMIE_FS_ROOT").map(PathBuf::from).unwrap_or_else(|| data_dir.join("media")),
            },
            "s3" => {
                let endpoint = var("JAMMIE_S3_ENDPOINT").or_else(|| var("AWS_ENDPOINT_URL"));
                StorageConfig::S3(S3Config {
                    path_style: flag("JAMMIE_S3_PATH_STYLE", endpoint.is_some())?,
                    endpoint,
                    region: var("JAMMIE_S3_REGION").or_else(|| var("AWS_REGION")).unwrap_or_else(|| "us-east-1".into()),
                    bucket: var("JAMMIE_S3_BUCKET")
                        .ok_or_else(|| Error::invalid("JAMMIE_S3_BUCKET is required for S3 storage"))?,
                    access_key_id: var("JAMMIE_S3_ACCESS_KEY_ID").or_else(|| var("AWS_ACCESS_KEY_ID")),
                    secret_access_key: var("JAMMIE_S3_SECRET_ACCESS_KEY").or_else(|| var("AWS_SECRET_ACCESS_KEY")),
                    prefix: var("JAMMIE_S3_PREFIX")
                        .map(|p| if p.ends_with('/') { p } else { format!("{p}/") })
                        .unwrap_or_default(),
                    redirect: flag("JAMMIE_S3_REDIRECT", false)?,
                })
            }
            other => return Err(Error::invalid(format!("JAMMIE_STORAGE must be 's3' or 'fs', got {other:?}"))),
        };

        // Read through `allowed_origins()`; checked here so a typo stops startup.
        parse_origins(var("JAMMIE_ALLOWED_ORIGINS").as_deref())?;

        let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
        let sep = if cfg!(windows) { ';' } else { ':' };
        Ok(Config {
            listen: var("JAMMIE_LISTEN").unwrap_or_else(|| "0.0.0.0:8080".into()),
            secure_cookies: flag(
                "JAMMIE_SECURE_COOKIES",
                public_url.as_deref().is_some_and(|u| u.starts_with("https://")),
            )?,
            public_url,
            cache_max_bytes: num::<u64>("JAMMIE_CACHE_MAX_GB", 20)? * 1024 * 1024 * 1024,
            data_dir,
            cache_dir,
            storage,
            owner_username: var("JAMMIE_OWNER_USERNAME"),
            owner_password: var("JAMMIE_OWNER_PASSWORD"),
            ffmpeg: var("JAMMIE_FFMPEG").unwrap_or_else(|| "ffmpeg".into()),
            ffprobe: var("JAMMIE_FFPROBE").unwrap_or_else(|| "ffprobe".into()),
            ytdlp: var("JAMMIE_YTDLP").unwrap_or_else(|| "yt-dlp".into()),
            ytdlp_auto_update: flag("JAMMIE_YTDLP_AUTO_UPDATE", false)?,
            web_dir: var("JAMMIE_WEB_DIR").map(PathBuf::from),
            http_contact: var("JAMMIE_HTTP_CONTACT"),
            import_roots: var("JAMMIE_IMPORT_ROOTS")
                .map(|v| v.split(sep).filter(|s| !s.is_empty()).map(PathBuf::from).collect())
                .unwrap_or_default(),
            backup: BackupConfig {
                interval_hours: num("JAMMIE_BACKUP_INTERVAL_HOURS", 6)?,
                keep: num("JAMMIE_BACKUP_KEEP", 14)?,
                restore_on_empty: flag("JAMMIE_BACKUP_RESTORE", true)?,
            },
            workers: WorkerConfig {
                downloads: num("JAMMIE_WORKERS_DOWNLOAD", 3)?,
                analysis: num("JAMMIE_WORKERS_ANALYSIS", (cores / 2).max(1))?,
                general: num("JAMMIE_WORKERS_GENERAL", 4)?,
            },
            log_json: var("JAMMIE_LOG_FORMAT").is_some_and(|v| v.eq_ignore_ascii_case("json")),
        })
    }

    pub fn db_path(&self) -> PathBuf {
        self.data_dir.join("jammie.db")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allowed_origins_are_normalized_and_validated() {
        assert_eq!(parse_origins(None).unwrap(), Vec::<String>::new());
        assert_eq!(
            parse_origins(Some(" HTTPS://Music.Example.org:443/ ,, http://localhost:5173,tauri://localhost")).unwrap(),
            ["https://music.example.org", "http://localhost:5173", "tauri://localhost"]
        );
        for bad in ["*", "null", "localhost:5173", "https://a.example/app", "https://user@a.example", "https://", "http://:80"] {
            assert!(parse_origins(Some(bad)).is_err(), "{bad:?} should be rejected");
        }
    }
}
