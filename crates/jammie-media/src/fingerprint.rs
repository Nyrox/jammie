//! Chromaprint fingerprints (pure Rust port), fed with PCM decoded by ffmpeg.

use std::path::Path;

use base64::Engine;
use jammie_core::{Error, Result};
use rusty_chromaprint::{Configuration, FingerprintCompressor, Fingerprinter};

use crate::{MediaTools, process};

/// Seconds of audio analysed (same as `fpcalc`).
const ANALYSIS_SECS: u32 = 120;
const SAMPLE_RATE: u32 = 11_025;

#[derive(Debug, Clone, PartialEq)]
pub struct Fingerprint {
    /// Raw sub-fingerprints.
    pub raw: Vec<u32>,
    /// Full duration of the track (what AcoustID expects).
    pub duration_secs: u32,
}

impl Fingerprint {
    /// AcoustID wire format: compressed, URL-safe base64 without padding.
    pub fn compressed(&self) -> String {
        let config = Configuration::preset_test2();
        let bytes = FingerprintCompressor::from(&config).compress(&self.raw);
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
    }

    /// Storage format: `"<duration_secs>:<base64 of little-endian u32s>"`.
    pub fn to_storage(&self) -> String {
        let mut bytes = Vec::with_capacity(self.raw.len() * 4);
        for v in &self.raw {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        format!("{}:{}", self.duration_secs, base64::engine::general_purpose::STANDARD_NO_PAD.encode(bytes))
    }

    pub fn from_storage(s: &str) -> Option<Fingerprint> {
        let (d, b) = s.split_once(':')?;
        let bytes = base64::engine::general_purpose::STANDARD_NO_PAD.decode(b).ok()?;
        let raw = bytes.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
        Some(Fingerprint { raw, duration_secs: d.parse().ok()? })
    }

    /// Similarity in 0..1 between two fingerprints, tolerant to small offsets (different
    /// encodes / leading silence). Same recording typically ≥ 0.7; unrelated audio ≈ 0.
    pub fn similarity(&self, other: &Fingerprint) -> f32 {
        let (a, b) = (&self.raw, &other.raw);
        if a.len() < 16 || b.len() < 16 {
            return 0.0;
        }
        let max_offset: isize = 80; // ≈ 10 s
        let mut best_ber = 1.0f32;
        for off in -max_offset..=max_offset {
            let (sa, sb) = if off >= 0 { (off as usize, 0usize) } else { (0usize, (-off) as usize) };
            if sa >= a.len() || sb >= b.len() {
                continue;
            }
            let n = (a.len() - sa).min(b.len() - sb);
            if n < 32 {
                continue;
            }
            let mut diff = 0u64;
            for i in 0..n {
                diff += (a[sa + i] ^ b[sb + i]).count_ones() as u64;
            }
            let ber = diff as f32 / (n as f32 * 32.0);
            if ber < best_ber {
                best_ber = ber;
            }
        }
        // BER 0.5 = random; ≤ 0.15 = same recording.
        ((0.45 - best_ber) / 0.35).clamp(0.0, 1.0)
    }
}

impl MediaTools {
    /// Fingerprint the first two minutes. `duration_ms` is the full length (probe it if unknown).
    pub async fn fingerprint(&self, path: &Path, duration_ms: Option<i64>) -> Result<Fingerprint> {
        let duration_ms = match duration_ms {
            Some(d) => d,
            None => self.probe(path).await?.duration_ms.unwrap_or(0),
        };
        let mut cmd = process::command(&self.ffmpeg);
        cmd.args(["-v", "error", "-nostdin", "-i"])
            .arg(path)
            .args(["-map", "0:a:0", "-t", &ANALYSIS_SECS.to_string(), "-ac", "1", "-ar", &SAMPLE_RATE.to_string()])
            .args(["-f", "s16le", "-acodec", "pcm_s16le", "pipe:1"]);
        let (pcm, _) = process::run(cmd, "ffmpeg (fingerprint)").await?;
        if pcm.len() < SAMPLE_RATE as usize * 2 {
            return Err(Error::invalid("audio too short to fingerprint"));
        }
        let raw = tokio::task::spawn_blocking(move || -> Result<Vec<u32>> {
            let samples: Vec<i16> = pcm.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect();
            let config = Configuration::preset_test2();
            let mut fp = Fingerprinter::new(&config);
            fp.start(SAMPLE_RATE, 1).map_err(|e| Error::other(format!("chromaprint: {e:?}")))?;
            fp.consume(&samples);
            fp.finish();
            Ok(fp.fingerprint().to_vec())
        })
        .await
        .map_err(|e| Error::other(e))??;
        Ok(Fingerprint { raw, duration_secs: (duration_ms / 1000).max(1) as u32 })
    }
}
