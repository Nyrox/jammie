//! Wrapper around the `yt-dlp` binary: version/self-update, stream URL resolution and downloads
//! with progress reporting.
//!
//! URLs are always passed after `--` so user-supplied input can never be parsed as an option.
//! yt-dlp's own stderr is surfaced in errors (e.g. "Sign in to confirm you're not a bot" →
//! configure YouTube cookies; missing JavaScript runtime → install deno).

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::RwLock;
use std::time::Duration;

use jammie_core::{Error, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::Command;

use crate::util::{self, now_ms};

/// Longest we wait for a stream URL to become fetchable (YouTube uses about 5 s).
const MAX_AVAILABILITY_WAIT: Duration = Duration::from_secs(20);

/// A directly fetchable media URL for a remote track.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResolvedStream {
    pub url: String,
    /// Headers that must accompany the request (User-Agent, Referer, Cookie…).
    pub headers: Vec<(String, String)>,
    pub expires_at_ms: Option<i64>,
    /// Not fetchable before this time: YouTube answers 403 for a few seconds after issuing a URL
    /// (yt-dlp's `available_at`).
    #[serde(default)]
    pub available_at_ms: Option<i64>,
    /// opus | mp4a… (as reported by the source)
    pub codec: Option<String>,
    /// webm | m4a | mp3 …
    pub container: Option<String>,
    /// bits per second
    pub bitrate: Option<i32>,
    pub duration_ms: Option<i64>,
    pub filesize: Option<i64>,
    /// `https` for progressive files; `m3u8_native` / `m3u8` for HLS playlists (must be remuxed,
    /// e.g. with ffmpeg, before being served as a single file).
    pub protocol: Option<String>,
}

impl ResolvedStream {
    /// Still valid for at least `margin`?
    pub fn is_fresh(&self, margin: Duration) -> bool {
        self.expires_at_ms.is_none_or(|e| e > now_ms() + margin.as_millis() as i64)
    }

    /// How long until the URL can be fetched (zero when it already can).
    pub fn wait_needed(&self) -> Duration {
        let ms = self.available_at_ms.map_or(0, |a| a - now_ms());
        Duration::from_millis(ms.clamp(0, MAX_AVAILABILITY_WAIT.as_millis() as i64) as u64)
    }

    pub fn is_hls(&self) -> bool {
        self.protocol.as_deref().is_some_and(|p| p.contains("m3u8")) || self.url.contains(".m3u8")
    }

    /// MIME type guess for proxying.
    pub fn mime(&self) -> &'static str {
        match (self.container.as_deref(), self.codec.as_deref()) {
            (Some("mp3"), _) | (_, Some("mp3")) => "audio/mpeg",
            (Some("m4a" | "mp4"), _) => "audio/mp4",
            (Some("webm"), _) => "audio/webm",
            (Some("ogg" | "opus"), _) => "audio/ogg",
            (Some("flac"), _) => "audio/flac",
            _ => "application/octet-stream",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DownloadOptions {
    /// `best` keeps the original codec (audio extracted without re-encoding);
    /// `opus` / `m4a` / `mp3` convert.
    pub format: String,
    /// Download every entry when the URL is a playlist/album.
    pub playlist: bool,
}

impl Default for DownloadOptions {
    fn default() -> Self {
        Self { format: "best".into(), playlist: false }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DownloadProgress {
    /// 1-based index of the entry being downloaded.
    pub index: u32,
    pub total: u32,
    /// Overall progress 0..=1 across all entries.
    pub fraction: f32,
    pub title: Option<String>,
}

/// Metadata yt-dlp reported for a downloaded entry.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct YtInfo {
    pub id: String,
    pub title: String,
    pub track: Option<String>,
    pub artist: Option<String>,
    pub artists: Vec<String>,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub track_number: Option<i32>,
    pub disc_number: Option<i32>,
    pub release_year: Option<i32>,
    /// `YYYY-MM-DD` when known (release date, else upload date).
    pub release_date: Option<String>,
    pub uploader: Option<String>,
    pub duration_ms: Option<i64>,
    pub thumbnail: Option<String>,
    pub webpage_url: Option<String>,
    /// e.g. `Youtube`, `Bandcamp`, `Soundcloud`
    pub extractor: Option<String>,
    pub playlist_title: Option<String>,
    pub playlist_index: Option<i32>,
    pub genres: Vec<String>,
    pub codec: Option<String>,
    pub ext: Option<String>,
    /// Filled by [`crate::Sources`] when the metadata comes from a source that has it (Spotify).
    pub isrc: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DownloadedItem {
    pub path: PathBuf,
    pub info: YtInfo,
}

/// Proxy for YouTube downloads (`http://127.0.0.1:port`), set while a device shares its
/// connection; None means connect directly.
static YOUTUBE_PROXY: RwLock<Option<String>> = RwLock::new(None);

pub fn set_youtube_proxy(proxy: Option<String>) {
    *YOUTUBE_PROXY.write().unwrap() = proxy;
}

fn is_youtube(url: &str) -> bool {
    url.contains("youtube.com") || url.contains("youtu.be")
}

pub struct YtDlp {
    binary: RwLock<String>,
    work_dir: PathBuf,
    cookies_file: Option<PathBuf>,
    ffmpeg_location: Option<String>,
    client: reqwest::Client,
    streams: moka::future::Cache<String, ResolvedStream>,
}

const INFO_FIELDS: &str = "id,title,fulltitle,track,artist,artists,creator,creators,album,album_artist,album_artists,track_number,disc_number,release_year,release_date,upload_date,uploader,channel,duration,thumbnail,webpage_url,extractor_key,playlist_title,playlist_index,n_entries,filepath,ext,acodec,genre,genres";

impl YtDlp {
    /// `binary`: yt-dlp to use (path or name on PATH). `work_dir`: writable directory for the
    /// self-updated binary and temporary files. If a previously self-updated binary exists in
    /// `work_dir`, it is preferred.
    pub fn new(binary: String, work_dir: PathBuf, cookies_file: Option<PathBuf>) -> Self {
        let updated = updated_binary_path(&work_dir);
        let binary = if updated.is_file() { updated.to_string_lossy().into_owned() } else { binary };
        Self {
            binary: RwLock::new(binary),
            work_dir,
            cookies_file,
            ffmpeg_location: None,
            client: jammie_core::http::build_client(jammie_core::http::BROWSER_UA),
            streams: moka::future::Cache::builder()
                .max_capacity(2_000)
                .time_to_live(Duration::from_secs(6 * 3600))
                .build(),
        }
    }

    /// ffmpeg binary or directory for yt-dlp's post-processing (audio extraction).
    pub fn with_ffmpeg(mut self, location: impl Into<String>) -> Self {
        self.ffmpeg_location = Some(location.into());
        self
    }

    pub fn with_client(mut self, client: reqwest::Client) -> Self {
        self.client = client;
        self
    }

    pub fn binary(&self) -> String {
        self.binary.read().unwrap().clone()
    }

    pub fn cookies_file(&self) -> Option<&Path> {
        self.cookies_file.as_deref()
    }

    fn command(&self, url: Option<&str>) -> Command {
        let mut cmd = Command::new(self.binary());
        cmd.kill_on_drop(true)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env("PYTHONIOENCODING", "utf-8")
            .env("PYTHONUTF8", "1")
            .arg("--ignore-config")
            .arg("--no-update")
            .arg("--no-color");
        if let Some(ff) = &self.ffmpeg_location {
            cmd.arg("--ffmpeg-location").arg(ff);
        }
        let wants_cookies = url.is_some_and(is_youtube);
        if let (true, Some(c)) = (wants_cookies, &self.cookies_file)
            && c.is_file() {
                cmd.arg("--cookies").arg(c);
            }
        cmd
    }

    /// `yt-dlp --version`, or None when the binary is missing/broken.
    pub async fn version(&self) -> Option<String> {
        let out = tokio::time::timeout(Duration::from_secs(30), self.command(None).arg("--version").output()).await.ok()?.ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string()).filter(|v| !v.is_empty())
    }

    /// Download the latest release binary into `work_dir` and switch to it. Returns the new version.
    pub async fn update(&self) -> Result<String> {
        let asset = release_asset().ok_or_else(|| Error::invalid("no yt-dlp release binary for this platform"))?;
        let url = format!("https://github.com/yt-dlp/yt-dlp/releases/latest/download/{asset}");
        let dest = updated_binary_path(&self.work_dir);
        tokio::fs::create_dir_all(dest.parent().unwrap()).await?;
        let tmp = dest.with_extension("download");
        let resp = self.client.get(&url).timeout(Duration::from_secs(300)).send().await?;
        if !resp.status().is_success() {
            return Err(Error::upstream("github", format!("downloading {asset}: HTTP {}", resp.status())));
        }
        let bytes = resp.bytes().await?;
        if bytes.len() < 1_000_000 {
            return Err(Error::upstream("github", format!("{asset} looks truncated ({} bytes)", bytes.len())));
        }
        tokio::fs::write(&tmp, &bytes).await?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            tokio::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755)).await?;
        }
        let out = Command::new(&tmp).arg("--version").stdin(Stdio::null()).output().await?;
        if !out.status.success() {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(Error::upstream("yt-dlp", format!("new binary failed: {}", String::from_utf8_lossy(&out.stderr))));
        }
        let version = String::from_utf8_lossy(&out.stdout).trim().to_string();
        // Windows cannot replace a running executable; rename over it otherwise.
        let _ = tokio::fs::remove_file(&dest).await;
        tokio::fs::rename(&tmp, &dest).await?;
        *self.binary.write().unwrap() = dest.to_string_lossy().into_owned();
        tracing::info!(%version, "yt-dlp updated");
        Ok(version)
    }

    /// Resolve a playable audio URL for a page URL (YouTube, SoundCloud, Bandcamp…).
    pub async fn resolve_stream(&self, url: &str) -> Result<ResolvedStream> {
        if let Some(s) = self.streams.get(url).await
            && s.is_fresh(Duration::from_secs(300)) {
                tokio::time::sleep(s.wait_needed()).await;
                return Ok(s);
            }
        let format = stream_format(url);
        // Not through a shared connection: the stream URL is tied to the address that asked for it,
        // and the server fetches it directly.
        let mut cmd = self.command(Some(url));
        cmd.args(["-J", "--no-playlist", "-f", format, "--"]).arg(url);
        let (status, stdout, stderr) = run(cmd, Duration::from_secs(120)).await?;
        if !status {
            return Err(ytdlp_error(&stderr));
        }
        let v: Value = serde_json::from_slice(&stdout)
            .map_err(|e| Error::upstream("yt-dlp", format!("unparseable JSON ({e}): {}", ytdlp_error(&stderr))))?;
        let s = parse_stream(&v).ok_or_else(|| Error::upstream("yt-dlp", "no playable audio format found"))?;
        self.streams.insert(url.to_string(), s.clone()).await;
        tokio::time::sleep(s.wait_needed()).await;
        Ok(s)
    }

    /// `command`, through the shared connection for YouTube when a device lends one.
    fn download_command(&self, url: &str) -> Command {
        let mut cmd = self.command(Some(url));
        if is_youtube(url)
            && let Some(p) = YOUTUBE_PROXY.read().unwrap().clone()
        {
            cmd.arg("--proxy").arg(p);
        }
        cmd
    }

    /// Full metadata (`-J`) of a URL without downloading. Playlists are listed flat.
    pub async fn info(&self, url: &str) -> Result<Value> {
        let mut cmd = self.download_command(url);
        cmd.args(["-J", "--flat-playlist", "--"]).arg(url);
        let (ok, stdout, stderr) = run(cmd, Duration::from_secs(180)).await?;
        if !ok {
            return Err(ytdlp_error(&stderr));
        }
        Ok(serde_json::from_slice(&stdout)?)
    }

    /// Download `url` into `dest_dir`. Files are named `<id>.<ext>`; metadata comes back as
    /// [`YtInfo`]. Partial playlist failures return the entries that succeeded.
    pub async fn download<F>(&self, url: &str, dest_dir: &Path, opts: &DownloadOptions, progress: F) -> Result<Vec<DownloadedItem>>
    where
        F: Fn(DownloadProgress) + Send + Sync,
    {
        tokio::fs::create_dir_all(dest_dir).await?;
        let info_file = dest_dir.join(format!(".jammie-info-{}.jsonl", jammie_core::ids::new_id()));
        let mut cmd = self.download_command(url);
        cmd.arg("-f").arg(download_format(url));
        cmd.arg("-x");
        match opts.format.as_str() {
            "opus" => cmd.args(["--audio-format", "opus", "--audio-quality", "0"]),
            "m4a" | "aac" => cmd.args(["--audio-format", "m4a", "--audio-quality", "0"]),
            "mp3" => cmd.args(["--audio-format", "mp3", "--audio-quality", "0"]),
            _ => cmd.args(["--audio-format", "best"]),
        };
        cmd.args(["--embed-metadata", "--newline", "--progress", "--no-simulate", "--retries", "5"])
            .arg("--progress-template")
            .arg("download:JMPROG %(progress.downloaded_bytes)s %(progress.total_bytes)s %(progress.total_bytes_estimate)s %(info.playlist_index)s %(info.n_entries)s")
            .arg("--print")
            .arg("video:JMITEM %(playlist_index)s %(n_entries)s %(title)s")
            .arg("--print-to-file")
            .arg(format!("after_move:%(.{{{INFO_FIELDS}}})j"))
            .arg(&info_file)
            .arg("-o")
            .arg(dest_dir.join("%(id)s.%(ext)s"));
        if opts.playlist {
            cmd.args(["--yes-playlist", "--ignore-errors"]);
        } else {
            cmd.arg("--no-playlist");
        }
        cmd.arg("--").arg(url);

        let mut child = cmd.spawn().map_err(|e| spawn_error(&self.binary(), e))?;
        let stdout = child.stdout.take().unwrap();
        let mut stderr = child.stderr.take().unwrap();
        let err_task = tokio::spawn(async move {
            let mut buf = Vec::new();
            let _ = stderr.read_to_end(&mut buf).await;
            buf
        });
        let mut lines = BufReader::new(stdout).lines();
        let mut state = ProgressState::default();
        while let Ok(Some(line)) = lines.next_line().await {
            if let Some(p) = state.feed(&line) {
                progress(p);
            }
        }
        let status = child.wait().await?;
        let stderr = err_task.await.unwrap_or_default();

        let raw = tokio::fs::read_to_string(&info_file).await.unwrap_or_default();
        let _ = tokio::fs::remove_file(&info_file).await;
        let mut items = vec![];
        for line in raw.lines().filter(|l| !l.trim().is_empty()) {
            let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
            let Some(path) = util::jstr(&v, "filepath").map(PathBuf::from) else { continue };
            if path.is_file() {
                items.push(DownloadedItem { path, info: parse_info(&v) });
            }
        }
        if items.is_empty() {
            return Err(if status.success() {
                Error::upstream("yt-dlp", format!("nothing was downloaded: {}", ytdlp_error(&stderr)))
            } else {
                ytdlp_error(&stderr)
            });
        }
        if !status.success() {
            tracing::warn!(url, error = %ytdlp_error(&stderr), downloaded = items.len(), "yt-dlp finished with errors");
        }
        progress(DownloadProgress { index: state.total.max(1), total: state.total.max(1), fraction: 1.0, title: None });
        items.sort_by_key(|i| i.info.playlist_index.unwrap_or(0));
        Ok(items)
    }
}

#[derive(Default)]
struct ProgressState {
    index: u32,
    total: u32,
    title: Option<String>,
    last: f32,
}

impl ProgressState {
    /// Parse one stdout line; returns a progress update worth reporting.
    fn feed(&mut self, line: &str) -> Option<DownloadProgress> {
        let num = |s: &str| s.parse::<f64>().ok();
        if let Some(rest) = line.strip_prefix("JMITEM ") {
            let mut parts = rest.splitn(3, ' ');
            let idx = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(1);
            let total = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(idx.max(1));
            self.index = idx;
            self.total = total.max(idx);
            self.title = parts.next().map(str::to_string).filter(|t| t != "NA");
            let fraction = ((idx.saturating_sub(1)) as f32 / self.total.max(1) as f32).min(1.0);
            self.last = fraction;
            return Some(DownloadProgress { index: idx, total: self.total, fraction, title: self.title.clone() });
        }
        let rest = line.strip_prefix("JMPROG ")?;
        let p: Vec<&str> = rest.split_whitespace().collect();
        let done = p.first().and_then(|s| num(s))?;
        let total = p.get(1).and_then(|s| num(s)).or_else(|| p.get(2).and_then(|s| num(s))).filter(|t| *t > 0.0);
        let idx = p.get(3).and_then(|s| s.parse::<u32>().ok()).unwrap_or(self.index.max(1));
        let n = p.get(4).and_then(|s| s.parse::<u32>().ok()).unwrap_or(self.total.max(idx)).max(idx);
        self.index = idx;
        self.total = n;
        let item = total.map(|t| (done / t).clamp(0.0, 1.0)).unwrap_or(0.0) as f32;
        let fraction = (((idx - 1) as f32 + item) / n as f32).clamp(0.0, 1.0);
        if (fraction - self.last).abs() < 0.005 && item < 1.0 {
            return None;
        }
        self.last = fraction;
        Some(DownloadProgress { index: idx, total: n, fraction, title: self.title.clone() })
    }
}

fn updated_binary_path(work_dir: &Path) -> PathBuf {
    work_dir.join("bin").join(if cfg!(windows) { "yt-dlp.exe" } else { "yt-dlp" })
}

fn release_asset() -> Option<&'static str> {
    if cfg!(windows) {
        Some("yt-dlp.exe")
    } else if cfg!(target_os = "macos") {
        Some("yt-dlp_macos")
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        Some("yt-dlp_linux")
    } else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
        Some("yt-dlp_linux_aarch64")
    } else {
        None
    }
}

/// Format selector for streaming through the proxy. m4a/AAC first on YouTube for universal
/// browser support; progressive HTTP first on SoundCloud (HLS needs remuxing).
fn stream_format(url: &str) -> &'static str {
    if url.contains("soundcloud.com") {
        "bestaudio[protocol^=http][ext=mp3]/bestaudio[protocol^=http]/bestaudio"
    } else if url.contains("youtube.com") || url.contains("youtu.be") {
        "bestaudio[ext=m4a]/bestaudio[acodec=opus]/bestaudio/best"
    } else {
        "bestaudio/best"
    }
}

/// Format selector for downloads: best quality wins.
fn download_format(url: &str) -> &'static str {
    if url.contains("youtube.com") || url.contains("youtu.be") {
        "bestaudio[acodec=opus]/bestaudio/best"
    } else {
        "bestaudio/best"
    }
}

async fn run(mut cmd: Command, timeout: Duration) -> Result<(bool, Vec<u8>, Vec<u8>)> {
    let program = format!("{:?}", cmd.as_std().get_program());
    let child = cmd.spawn().map_err(|e| spawn_error(program.trim_matches('"'), e))?;
    let out = tokio::time::timeout(timeout, child.wait_with_output())
        .await
        .map_err(|_| Error::upstream("yt-dlp", format!("timed out after {}s", timeout.as_secs())))??;
    Ok((out.status.success(), out.stdout, out.stderr))
}

fn spawn_error(binary: &str, e: std::io::Error) -> Error {
    if e.kind() == std::io::ErrorKind::NotFound {
        Error::NotConfigured(format!("yt-dlp not found ({binary}); install it or set JAMMIE_YTDLP"))
    } else {
        Error::upstream("yt-dlp", format!("failed to start {binary}: {e}"))
    }
}

/// Build an error from yt-dlp's stderr: ERROR lines plus relevant warnings (missing JS runtime,
/// bot checks, cookies).
pub(crate) fn ytdlp_error(stderr: &[u8]) -> Error {
    let text = String::from_utf8_lossy(stderr);
    let mut msgs: Vec<String> = text
        .lines()
        .filter(|l| {
            let lower = l.to_ascii_lowercase();
            l.starts_with("ERROR:")
                || (l.starts_with("WARNING:")
                    && (lower.contains("javascript") || lower.contains("js runtime") || lower.contains("deno")
                        || lower.contains("sign in") || lower.contains("cookies") || lower.contains("po token")))
        })
        .map(|l| l.trim().to_string())
        .collect();
    if msgs.is_empty() {
        msgs = text.lines().rev().filter(|l| !l.trim().is_empty()).take(5).map(str::to_string).collect();
        msgs.reverse();
    }
    let msg = msgs.join(" | ");
    let lower = msg.to_ascii_lowercase();
    let hint = if lower.contains("sign in to confirm") || lower.contains("not a bot") {
        " (YouTube wants this server to sign in: turn on “Download from YouTube through this device” in the Jammie app, add the browser extension, or paste YouTube cookies in Settings)"
    } else if lower.contains("javascript runtime") || lower.contains("js runtime") {
        " (yt-dlp needs a JavaScript runtime such as deno for YouTube)"
    } else {
        ""
    };
    Error::upstream("yt-dlp", format!("{}{hint}", util::snippet(&msg, 1500)))
}

fn parse_stream(v: &Value) -> Option<ResolvedStream> {
    // Merged formats list their parts in requested_formats; we asked for audio only.
    let f = v
        .get("requested_formats")
        .and_then(Value::as_array)
        .and_then(|a| a.iter().find(|f| util::jstr(f, "vcodec").as_deref() == Some("none")).or(a.first()))
        .unwrap_or(v);
    let url = util::jstr(f, "url").or_else(|| util::jstr(v, "url"))?;
    let headers = f
        .get("http_headers")
        .or_else(|| v.get("http_headers"))
        .and_then(Value::as_object)
        .map(|m| m.iter().filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string()))).collect())
        .unwrap_or_default();
    let expires_at_ms = util::query_param(&url, "expire")
        .or_else(|| util::query_param(&url, "Expires"))
        .and_then(|e| e.parse::<i64>().ok())
        .map(|s| s * 1000)
        .or(Some(now_ms() + 3_600_000));
    let abr = f.get("abr").and_then(Value::as_f64).or_else(|| f.get("tbr").and_then(Value::as_f64));
    let available_at_ms = f
        .get("available_at")
        .or_else(|| v.get("available_at"))
        .and_then(Value::as_f64)
        .map(|s| (s * 1000.0) as i64);
    Some(ResolvedStream {
        url,
        headers,
        expires_at_ms,
        available_at_ms,
        codec: util::jstr(f, "acodec").filter(|c| c != "none"),
        container: util::jstr(f, "ext"),
        bitrate: abr.map(|k| (k * 1000.0) as i32),
        duration_ms: v.get("duration").and_then(Value::as_f64).map(|d| (d * 1000.0) as i64),
        filesize: util::jint(f, "filesize").or_else(|| util::jint(f, "filesize_approx")),
        protocol: util::jstr(f, "protocol"),
    })
}

fn str_list(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::Array(a)) => a.iter().filter_map(util::as_string).collect(),
        Some(Value::String(s)) if !s.trim().is_empty() => vec![s.trim().to_string()],
        _ => vec![],
    }
}

fn yyyymmdd(s: Option<String>) -> Option<String> {
    let s = s?;
    (s.len() == 8 && s.chars().all(|c| c.is_ascii_digit())).then(|| format!("{}-{}-{}", &s[..4], &s[4..6], &s[6..]))
}

pub(crate) fn parse_info(v: &Value) -> YtInfo {
    let mut artists = str_list(v.get("artists"));
    if artists.is_empty() {
        artists = str_list(v.get("creators"));
    }
    let artist = util::jstr(v, "artist").or_else(|| util::jstr(v, "creator")).or_else(|| (!artists.is_empty()).then(|| artists.join(", ")));
    let release_date = yyyymmdd(util::jstr(v, "release_date")).or_else(|| yyyymmdd(util::jstr(v, "upload_date")));
    let mut genres = str_list(v.get("genres"));
    if genres.is_empty() {
        genres = str_list(v.get("genre"));
    }
    YtInfo {
        id: util::jstr(v, "id").unwrap_or_default(),
        title: util::jstr(v, "title").or_else(|| util::jstr(v, "fulltitle")).unwrap_or_default(),
        track: util::jstr(v, "track"),
        artist,
        artists,
        album: util::jstr(v, "album"),
        album_artist: util::jstr(v, "album_artist").or_else(|| str_list(v.get("album_artists")).first().cloned()),
        track_number: util::jint(v, "track_number").map(|n| n as i32),
        disc_number: util::jint(v, "disc_number").map(|n| n as i32),
        release_year: util::jint(v, "release_year")
            .map(|y| y as i32)
            .or_else(|| release_date.as_deref().and_then(|d| d.get(..4)?.parse().ok())),
        release_date,
        uploader: util::jstr(v, "uploader").or_else(|| util::jstr(v, "channel")),
        duration_ms: v.get("duration").and_then(Value::as_f64).map(|d| (d * 1000.0) as i64),
        thumbnail: util::jstr(v, "thumbnail"),
        webpage_url: util::jstr(v, "webpage_url"),
        extractor: util::jstr(v, "extractor_key"),
        playlist_title: util::jstr(v, "playlist_title"),
        playlist_index: util::jint(v, "playlist_index").map(|n| n as i32),
        genres,
        codec: util::jstr(v, "acodec").filter(|c| c != "none"),
        ext: util::jstr(v, "ext"),
        isrc: util::jstr(v, "isrc"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn progress_lines() {
        let mut s = ProgressState::default();
        let p = s.feed("JMITEM 1 2 Жду ответа").unwrap();
        assert_eq!((p.index, p.total, p.fraction), (1, 2, 0.0));
        assert_eq!(p.title.as_deref(), Some("Жду ответа"));
        let p = s.feed("JMPROG 2852570 5705141 NA 1 2").unwrap();
        assert!((p.fraction - 0.25).abs() < 0.01);
        assert!(s.feed("JMPROG 2852571 5705141 NA 1 2").is_none(), "tiny changes are throttled");
        let p = s.feed("JMPROG 100 NA 200 2 2").unwrap();
        assert!((p.fraction - 0.75).abs() < 0.01, "falls back to the size estimate");
        // Single-video downloads report NA indices.
        let mut s = ProgressState::default();
        let p = s.feed("JMPROG 50 100 NA NA NA").unwrap();
        assert!((p.fraction - 0.5).abs() < 0.01);
        assert!(s.feed("[download] Destination: x").is_none());
    }

    #[test]
    fn stream_parsing() {
        let v = json!({
            "id": "abc", "duration": 285.4, "url": "https://rr1.googlevideo.com/videoplayback?expire=1797000000&itag=140",
            "ext": "m4a", "acodec": "mp4a.40.2", "vcodec": "none", "abr": 129.5, "filesize": 4600000,
            "protocol": "https", "http_headers": {"User-Agent": "UA", "Accept": "*/*"}
        });
        let s = parse_stream(&v).unwrap();
        assert_eq!(s.expires_at_ms, Some(1_797_000_000_000));
        assert_eq!(s.codec.as_deref(), Some("mp4a.40.2"));
        assert_eq!(s.bitrate, Some(129_500));
        assert_eq!(s.duration_ms, Some(285_400));
        assert_eq!(s.mime(), "audio/mp4");
        assert!(!s.is_hls());
        assert_eq!(s.headers.len(), 2);
        assert_eq!(s.available_at_ms, None);
        assert_eq!(s.wait_needed(), Duration::ZERO);
    }

    #[test]
    fn stream_waits_for_available_at() {
        // YouTube answers 403 until `available_at` (a few seconds after the URL is issued).
        let soon = now_ms() / 1000 + 5;
        let v = json!({"url": "https://rr1.googlevideo.com/videoplayback?expire=1797000000", "acodec": "opus", "vcodec": "none", "available_at": soon});
        let s = parse_stream(&v).unwrap();
        assert_eq!(s.available_at_ms, Some(soon * 1000));
        let w = s.wait_needed();
        assert!(w > Duration::from_secs(3) && w <= Duration::from_secs(5), "{w:?}");
        // Past: no wait. Far future: capped.
        let past = ResolvedStream { available_at_ms: Some(now_ms() - 1000), ..s.clone() };
        assert_eq!(past.wait_needed(), Duration::ZERO);
        let far = ResolvedStream { available_at_ms: Some(now_ms() + 600_000), ..s };
        assert_eq!(far.wait_needed(), MAX_AVAILABILITY_WAIT);
    }

    #[test]
    fn info_parsing() {
        // Shape recorded from a live Bandcamp download (`%(.{…})j` after_move print).
        let line = std::fs::read_to_string(format!("{}/tests/fixtures/ytdlp_info_bandcamp.json", env!("CARGO_MANIFEST_DIR"))).unwrap();
        let v: Value = serde_json::from_str(&line).unwrap();
        let i = parse_info(&v);
        assert_eq!(i.track.as_deref(), Some("Жду ответа"));
        assert_eq!(i.artist.as_deref(), Some("Кино"));
        assert_eq!(i.album.as_deref(), Some("Кино"));
        assert_eq!(i.track_number, Some(1));
        assert_eq!(i.extractor.as_deref(), Some("Bandcamp"));
        assert!(i.duration_ms.unwrap() > 300_000);
    }

    #[test]
    fn errors_surface_stderr() {
        let e = ytdlp_error(b"WARNING: [youtube] something harmless\nERROR: [youtube] abc: Sign in to confirm you're not a bot.\n");
        let s = e.to_string();
        assert!(s.contains("Sign in to confirm"));
        assert!(s.contains("cookies"));
        let e = ytdlp_error(b"WARNING: [youtube] No supported JavaScript runtime could be found\nERROR: x\n");
        assert!(e.to_string().contains("JavaScript runtime"));
    }

    #[tokio::test]
    #[ignore = "live network + yt-dlp on PATH"]
    async fn live_bandcamp_download() {
        let dir = tempfile::tempdir().unwrap();
        let y = YtDlp::new("yt-dlp".into(), dir.path().join("work"), None);
        assert!(y.version().await.is_some());
        let updates = std::sync::Mutex::new(vec![]);
        let items = y
            .download(
                "https://kinogroup.bandcamp.com/track/--28",
                &dir.path().join("out"),
                &DownloadOptions::default(),
                |p| updates.lock().unwrap().push(p),
            )
            .await
            .unwrap();
        assert_eq!(items.len(), 1);
        assert!(items[0].path.is_file());
        assert_eq!(items[0].info.track.as_deref(), Some("Кукушка"));
        assert!(!updates.lock().unwrap().is_empty());
        let s = y.resolve_stream("https://kinogroup.bandcamp.com/track/--28").await.unwrap();
        assert!(s.url.starts_with("https://"));
    }
}
