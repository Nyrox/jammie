//! Combine ffprobe (technical info, works for every container) with lofty (rich tags, pictures).

use std::collections::BTreeMap;
use std::path::Path;

use jammie_core::{Error, Result};
use serde::Deserialize;

use crate::tags::{Picture, TagSet, read_lofty};
use crate::{MediaTools, mime_for_extension, process};

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Probe {
    /// flac | mp3 | mp4 | ogg | webm | wav | aiff | …
    pub container: String,
    /// flac | alac | mp3 | aac | opus | vorbis | pcm | wavpack | …
    pub codec: String,
    pub mime: String,
    /// Canonical extension for storage (`m4a`, `opus`, `flac` …).
    pub extension: String,
    pub duration_ms: Option<i64>,
    pub bitrate: Option<i32>,
    pub sample_rate: Option<i32>,
    pub bit_depth: Option<i32>,
    pub channels: Option<i32>,
    pub lossless: bool,
    pub tags: TagSet,
    #[serde(skip)]
    pub pictures: Vec<Picture>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct FfOutput {
    streams: Vec<FfStream>,
    format: FfFormat,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct FfStream {
    codec_type: String,
    codec_name: String,
    profile: Option<String>,
    sample_rate: Option<String>,
    sample_fmt: Option<String>,
    channels: Option<i32>,
    bit_rate: Option<String>,
    bits_per_raw_sample: Option<String>,
    bits_per_sample: Option<i32>,
    duration: Option<String>,
    tags: BTreeMap<String, String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct FfFormat {
    format_name: String,
    duration: Option<String>,
    bit_rate: Option<String>,
    tags: BTreeMap<String, String>,
}

fn normalize_codec(name: &str, profile: Option<&str>) -> String {
    let n = name.to_ascii_lowercase();
    if n.starts_with("pcm_") {
        return "pcm".into();
    }
    match n.as_str() {
        "aac" | "aac_latm" => {
            if profile.is_some_and(|p| p.contains("HE")) { "aac".into() } else { "aac".into() }
        }
        "mp3" | "mp3float" => "mp3".into(),
        "dsd_lsbf" | "dsd_msbf" | "dsd_lsbf_planar" | "dsd_msbf_planar" => "dsd".into(),
        other => other.into(),
    }
}

fn is_lossless(codec: &str) -> bool {
    matches!(codec, "flac" | "alac" | "pcm" | "wavpack" | "ape" | "tta" | "tak" | "dsd" | "mlp" | "truehd")
}

fn container_and_ext(format_name: &str, codec: &str, path: &Path) -> (String, String) {
    let f = format_name.to_ascii_lowercase();
    let path_ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let (c, e) = if f.contains("flac") {
        ("flac", "flac")
    } else if f.contains("mp3") {
        ("mp3", "mp3")
    } else if f.contains("mp4") || f.contains("m4a") || f.contains("mov") {
        ("mp4", "m4a")
    } else if f.contains("ogg") {
        if codec == "opus" { ("ogg", "opus") } else if codec == "flac" { ("ogg", "oga") } else { ("ogg", "ogg") }
    } else if f.contains("webm") || f.contains("matroska") {
        if path_ext == "mka" { ("matroska", "mka") } else { ("webm", "webm") }
    } else if f.contains("wav") {
        ("wav", "wav")
    } else if f.contains("aiff") {
        ("aiff", "aiff")
    } else if f.contains("wv") {
        ("wavpack", "wv")
    } else if f.contains("ape") {
        ("ape", "ape")
    } else if f.contains("dsf") {
        ("dsf", "dsf")
    } else if f.contains("aac") {
        ("adts", "aac")
    } else {
        return (f.split(',').next().unwrap_or("unknown").to_string(), if path_ext.is_empty() { "bin".into() } else { path_ext });
    };
    (c.to_string(), e.to_string())
}

fn parse_i32(s: &Option<String>) -> Option<i32> {
    s.as_deref().and_then(|v| v.parse::<i64>().ok()).filter(|v| *v > 0).map(|v| v.min(i32::MAX as i64) as i32)
}

fn parse_secs_ms(s: &Option<String>) -> Option<i64> {
    s.as_deref().and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite() && *v > 0.0).map(|v| (v * 1000.0).round() as i64)
}

impl MediaTools {
    /// Probe a local audio file. Fails if the file has no audio stream.
    pub async fn probe(&self, path: &Path) -> Result<Probe> {
        let mut cmd = process::command(&self.ffprobe);
        cmd.args(["-v", "error", "-hide_banner", "-print_format", "json", "-show_format", "-show_streams"])
            .arg(path);
        let ff = process::run(cmd, "ffprobe").await;
        let p = path.to_path_buf();
        let lofty = tokio::task::spawn_blocking(move || read_lofty(&p)).await.map_err(|e| Error::other(e))?;

        let ff: Option<FfOutput> = match ff {
            Ok((out, _)) => serde_json::from_slice(&out).ok(),
            Err(e) => {
                tracing::debug!(error = %e, path = %path.display(), "ffprobe failed");
                None
            }
        };
        let audio = ff.as_ref().and_then(|f| f.streams.iter().find(|s| s.codec_type == "audio"));
        if ff.is_some() && audio.is_none() {
            return Err(Error::invalid(format!("no audio stream in {}", path.display())));
        }
        let (mut tags, pictures, props) = match lofty {
            Ok((t, p, props)) => (t, p, Some(props)),
            Err(e) => {
                if ff.is_none() {
                    return Err(Error::invalid(format!("not a readable audio file: {e}")));
                }
                (TagSet::default(), Vec::new(), None)
            }
        };

        // Tags from ffprobe fill gaps (and are the only source for webm/mka).
        if let Some(f) = &ff {
            let mut map: Vec<(&str, &str)> = f.format.tags.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
            if let Some(a) = audio {
                map.extend(a.tags.iter().map(|(k, v)| (k.as_str(), v.as_str())));
            }
            let fft = TagSet::from_map(map);
            tags.fill_from(&fft);
        }

        let codec = audio
            .map(|a| normalize_codec(&a.codec_name, a.profile.as_deref()))
            .unwrap_or_else(|| "unknown".into());
        let lossless = is_lossless(&codec);
        let (container, extension) = match &ff {
            Some(f) => container_and_ext(&f.format.format_name, &codec, path),
            None => {
                let e = path.extension().and_then(|e| e.to_str()).unwrap_or("bin").to_ascii_lowercase();
                (e.clone(), e)
            }
        };
        let duration_ms = audio
            .and_then(|a| parse_secs_ms(&a.duration))
            .or_else(|| ff.as_ref().and_then(|f| parse_secs_ms(&f.format.duration)))
            .or_else(|| props.as_ref().map(|p| p.duration().as_millis() as i64).filter(|d| *d > 0));
        let bitrate = audio
            .and_then(|a| parse_i32(&a.bit_rate))
            .or_else(|| ff.as_ref().and_then(|f| parse_i32(&f.format.bit_rate)))
            .or_else(|| props.as_ref().and_then(|p| p.audio_bitrate()).map(|k| k as i32 * 1000));
        let sample_rate = audio
            .and_then(|a| parse_i32(&a.sample_rate))
            .or_else(|| props.as_ref().and_then(|p| p.sample_rate()).map(|v| v as i32));
        let bit_depth = if lossless {
            audio
                .and_then(|a| parse_i32(&a.bits_per_raw_sample).or(a.bits_per_sample.filter(|b| *b > 0)))
                .or_else(|| {
                    audio.and_then(|a| a.sample_fmt.as_deref()).and_then(|f| match f {
                        "s16" | "s16p" => Some(16),
                        "s32" | "s32p" => Some(24),
                        _ => None,
                    })
                })
                .or_else(|| props.as_ref().and_then(|p| p.bit_depth()).map(|v| v as i32))
        } else {
            None
        };
        let channels = audio.and_then(|a| a.channels).or_else(|| props.as_ref().and_then(|p| p.channels()).map(|c| c as i32));

        Ok(Probe {
            mime: mime_for_extension(&extension).to_string(),
            container,
            codec,
            extension,
            duration_ms,
            bitrate,
            sample_rate,
            bit_depth,
            channels,
            lossless,
            tags,
            pictures,
        })
    }
}
