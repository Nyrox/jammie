//! Audio file handling for Jammie: probing (ffprobe + lofty), Chromaprint fingerprints,
//! EBU R128 loudness, transcoding, tag writing and artwork processing.
//!
//! External tools: `ffmpeg` and `ffprobe` (paths configurable).

pub mod artwork;
mod fingerprint;
mod hash;
mod loudness;
mod probe;
mod process;
mod quality;
mod tags;
mod transcode;

pub use fingerprint::Fingerprint;
pub use hash::sha256_file;
pub use loudness::Loudness;
pub use probe::Probe;
pub use quality::{quality_score, quality_tier};
pub use tags::{Picture, PictureKind, TagSet, read_tags, write_tags};
pub use transcode::{DownloadFormat, TranscodeCodec, TranscodeOptions, clamp_bitrate};

use std::path::Path;

/// Handle to the external media tools.
#[derive(Debug, Clone)]
pub struct MediaTools {
    pub ffmpeg: String,
    pub ffprobe: String,
}

impl MediaTools {
    pub fn new(ffmpeg: impl Into<String>, ffprobe: impl Into<String>) -> Self {
        Self { ffmpeg: ffmpeg.into(), ffprobe: ffprobe.into() }
    }

    /// Versions of ffmpeg and ffprobe, `None` when missing.
    pub async fn versions(&self) -> (Option<String>, Option<String>) {
        let a = process::version_line(&self.ffmpeg).await;
        let b = process::version_line(&self.ffprobe).await;
        (a, b)
    }
}

/// File extensions we treat as audio when scanning folders / uploads.
pub const AUDIO_EXTENSIONS: &[&str] = &[
    "flac", "mp3", "m4a", "mp4", "aac", "alac", "ogg", "oga", "opus", "webm", "mka", "wav", "wave", "aif",
    "aiff", "aifc", "wv", "ape", "mpc", "dsf", "dff", "tta", "wma",
];

pub fn is_audio_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| AUDIO_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

/// Image files commonly shipped next to audio (folder.jpg, cover.png …).
pub fn is_cover_file(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()) else {
        return false;
    };
    if !matches!(ext.as_str(), "jpg" | "jpeg" | "png" | "webp" | "gif" | "bmp") {
        return false;
    }
    true
}

/// Rank a cover file name: lower is better (`cover`/`folder`/`front` first).
pub fn cover_file_rank(path: &Path) -> u8 {
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
    match stem.as_str() {
        "cover" | "folder" | "front" => 0,
        "album" | "albumart" | "albumartlarge" => 1,
        s if s.contains("cover") || s.contains("front") || s.contains("folder") => 2,
        s if s.contains("back") || s.contains("cd") || s.contains("disc") || s.contains("inlay") => 9,
        _ => 5,
    }
}

/// MIME type for an audio file extension.
pub fn mime_for_extension(ext: &str) -> &'static str {
    match ext.to_ascii_lowercase().as_str() {
        "flac" => "audio/flac",
        "mp3" => "audio/mpeg",
        "m4a" | "mp4" | "aac" | "alac" | "m4b" => "audio/mp4",
        "opus" | "ogg" | "oga" => "audio/ogg",
        "webm" => "audio/webm",
        "mka" => "audio/x-matroska",
        "wav" | "wave" => "audio/wav",
        "aif" | "aiff" | "aifc" => "audio/aiff",
        "wv" => "audio/x-wavpack",
        "ape" => "audio/x-ape",
        "dsf" | "dff" => "audio/x-dsd",
        _ => "application/octet-stream",
    }
}
