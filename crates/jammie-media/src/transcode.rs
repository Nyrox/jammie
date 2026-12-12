//! ffmpeg transcoding for streaming/offline downloads and normalising downloaded files.

use std::path::Path;

use jammie_core::{Error, Result};

use crate::{MediaTools, process};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TranscodeCodec {
    Opus,
    Aac,
    Mp3,
}

impl TranscodeCodec {
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "opus" => Some(Self::Opus),
            "aac" | "m4a" | "mp4" => Some(Self::Aac),
            "mp3" => Some(Self::Mp3),
            _ => None,
        }
    }
    pub fn name(&self) -> &'static str {
        match self {
            Self::Opus => "opus",
            Self::Aac => "aac",
            Self::Mp3 => "mp3",
        }
    }
    pub fn extension(&self) -> &'static str {
        match self {
            Self::Opus => "opus",
            Self::Aac => "m4a",
            Self::Mp3 => "mp3",
        }
    }
    pub fn mime(&self) -> &'static str {
        match self {
            Self::Opus => "audio/ogg",
            Self::Aac => "audio/mp4",
            Self::Mp3 => "audio/mpeg",
        }
    }
    fn args(&self, kbps: u32) -> Vec<String> {
        let b = format!("{kbps}k");
        match self {
            Self::Opus => vec!["-c:a", "libopus", "-b:a", &b, "-vbr", "on", "-f", "ogg"],
            Self::Aac => vec!["-c:a", "aac", "-b:a", &b, "-movflags", "+faststart", "-f", "mp4"],
            Self::Mp3 => vec!["-c:a", "libmp3lame", "-b:a", &b, "-f", "mp3"],
        }
        .into_iter()
        .map(String::from)
        .collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TranscodeOptions {
    pub codec: TranscodeCodec,
    pub bitrate_kbps: u32,
}

/// Target for files coming from yt-dlp & co.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DownloadFormat {
    /// Keep the original codec, only remux WebM/Matroska into a taggable container.
    Best,
    Opus,
    M4a,
    Mp3,
}

impl DownloadFormat {
    pub fn parse(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "opus" => Self::Opus,
            "m4a" | "aac" => Self::M4a,
            "mp3" => Self::Mp3,
            _ => Self::Best,
        }
    }
}

async fn ffmpeg_to(tools: &MediaTools, input: &Path, output: &Path, codec_args: &[String]) -> Result<()> {
    let tmp = output.with_extension(format!(
        "{}.part",
        output.extension().and_then(|e| e.to_str()).unwrap_or("tmp")
    ));
    let mut cmd = process::command(&tools.ffmpeg);
    cmd.args(["-v", "error", "-nostdin", "-y", "-i"])
        .arg(input)
        .args(["-map", "0:a:0", "-vn", "-map_metadata", "-1"])
        .args(codec_args)
        // Deterministic output (no random Ogg serials, no encoder tag): the same input always
        // hashes the same, so re-imports are recognised as duplicates.
        .args(["-fflags", "+bitexact", "-flags:a", "+bitexact"])
        .arg(&tmp);
    let res = process::run(cmd, "ffmpeg (transcode)").await;
    if let Err(e) = res {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(e);
    }
    tokio::fs::rename(&tmp, output).await?;
    Ok(())
}

impl MediaTools {
    /// Transcode the first audio stream into `output` (written atomically). Metadata and cover
    /// art are stripped: clients get metadata from the API.
    pub async fn transcode(&self, input: &Path, output: &Path, opts: &TranscodeOptions) -> Result<()> {
        ffmpeg_to(self, input, output, &opts.codec.args(opts.bitrate_kbps)).await
    }

    /// Normalise a downloaded file into `output` (whose extension should match `target`,
    /// see [`MediaTools::download_extension`]). Copies the stream when no re-encode is needed.
    pub async fn convert_download(&self, input: &Path, output: &Path, codec: &str, target: DownloadFormat) -> Result<()> {
        let copy = |fmt: &str| vec!["-c:a".to_string(), "copy".into(), "-f".into(), fmt.into()];
        let args: Vec<String> = match (target, codec) {
            (DownloadFormat::Best | DownloadFormat::Opus, "opus") => copy("ogg"),
            (DownloadFormat::Best | DownloadFormat::M4a, "aac" | "alac") => {
                let mut a = copy("mp4");
                a.extend(["-movflags".into(), "+faststart".into()]);
                a
            }
            (DownloadFormat::Best | DownloadFormat::Mp3, "mp3") => copy("mp3"),
            (DownloadFormat::Best, "vorbis") => copy("ogg"),
            (DownloadFormat::Best, "flac") => copy("flac"),
            (DownloadFormat::Best, _) | (DownloadFormat::Opus, _) => TranscodeCodec::Opus.args(192),
            (DownloadFormat::M4a, _) => TranscodeCodec::Aac.args(256),
            (DownloadFormat::Mp3, _) => TranscodeCodec::Mp3.args(320),
        };
        ffmpeg_to(self, input, output, &args).await
    }

    /// Extension `convert_download` produces for a given source codec and target.
    pub fn download_extension(codec: &str, target: DownloadFormat) -> &'static str {
        match (target, codec) {
            (DownloadFormat::Best | DownloadFormat::Opus, "opus") => "opus",
            (DownloadFormat::Best | DownloadFormat::M4a, "aac" | "alac") => "m4a",
            (DownloadFormat::Best | DownloadFormat::Mp3, "mp3") => "mp3",
            (DownloadFormat::Best, "vorbis") => "ogg",
            (DownloadFormat::Best, "flac") => "flac",
            (DownloadFormat::Best, _) | (DownloadFormat::Opus, _) => "opus",
            (DownloadFormat::M4a, _) => "m4a",
            (DownloadFormat::Mp3, _) => "mp3",
        }
    }

    /// Is a container directly usable for storage (taggable, broadly playable)?
    pub fn needs_normalising(container: &str) -> bool {
        matches!(container, "webm" | "matroska" | "adts")
    }
}

/// Validate a bitrate request.
pub fn clamp_bitrate(codec: TranscodeCodec, kbps: u32) -> Result<u32> {
    let (lo, hi) = match codec {
        TranscodeCodec::Opus => (24, 320),
        TranscodeCodec::Aac => (32, 320),
        TranscodeCodec::Mp3 => (64, 320),
    };
    if kbps == 0 {
        return Err(Error::invalid("bitrate must be positive"));
    }
    Ok(kbps.clamp(lo, hi))
}
