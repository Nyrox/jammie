//! EBU R128 loudness via ffmpeg's `ebur128` filter.

use std::path::Path;

use jammie_core::{Error, Result};

use crate::{MediaTools, process};

/// ReplayGain 2.0 reference level.
pub const REFERENCE_LUFS: f32 = -18.0;

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Loudness {
    pub integrated_lufs: f32,
    pub true_peak_dbtp: f32,
    /// Gain to reach the -18 LUFS reference.
    pub gain_db: f32,
    /// Linear true peak (1.0 = full scale).
    pub peak: f32,
}

pub(crate) fn parse_ebur128(stderr: &str) -> Option<(f32, f32)> {
    let summary = &stderr[stderr.rfind("Summary:")?..];
    let mut integrated = None;
    let mut peak = None;
    let mut section = "";
    for line in summary.lines() {
        let l = line.trim();
        if l.starts_with("Integrated loudness") {
            section = "i";
        } else if l.starts_with("True peak") {
            section = "tp";
        } else if l.starts_with("Loudness range") {
            section = "lra";
        }
        if section == "i" && l.starts_with("I:") {
            integrated = l[2..].trim().split_whitespace().next().and_then(|v| v.parse().ok());
        }
        if section == "tp" && l.starts_with("Peak:") {
            peak = l[5..].trim().split_whitespace().next().and_then(|v| v.parse().ok());
        }
    }
    Some((integrated?, peak.unwrap_or(0.0)))
}

impl MediaTools {
    pub async fn loudness(&self, path: &Path) -> Result<Loudness> {
        let mut cmd = process::command(&self.ffmpeg);
        cmd.args(["-hide_banner", "-nostats", "-nostdin", "-i"])
            .arg(path)
            .args(["-map", "0:a:0", "-af", "ebur128=peak=true:framelog=quiet", "-f", "null", "-"]);
        let (_, stderr) = process::run(cmd, "ffmpeg (loudness)").await?;
        let (i, tp) = parse_ebur128(&stderr).ok_or_else(|| Error::other("could not parse ebur128 output"))?;
        if !i.is_finite() || i < -70.0 {
            return Err(Error::invalid("track is silent"));
        }
        Ok(Loudness { integrated_lufs: i, true_peak_dbtp: tp, gain_db: REFERENCE_LUFS - i, peak: 10f32.powf(tp / 20.0) })
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn parse() {
        let s = "[Parsed_ebur128_0 @ 0x1] Summary:\n\n  Integrated loudness:\n    I:         -14.2 LUFS\n    Threshold: -24.5 LUFS\n\n  Loudness range:\n    LRA:         5.1 LU\n\n  True peak:\n    Peak:        0.4 dBFS\n";
        assert_eq!(super::parse_ebur128(s), Some((-14.2, 0.4)));
    }
}
