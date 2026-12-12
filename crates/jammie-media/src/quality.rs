use jammie_api::QualityTier;

fn codec_efficiency(codec: &str) -> f32 {
    match codec {
        "opus" => 1.7,
        "aac" | "he-aac" => 1.3,
        "vorbis" => 1.3,
        "mp3" => 1.0,
        "wma" | "wmav2" => 0.9,
        "mp2" => 0.7,
        _ => 1.0,
    }
}

/// Comparable quality score used to choose between sources of the same track. Lossless is
/// always above lossy; hi-res above CD; lossy is ranked by codec-adjusted bitrate.
pub fn quality_score(
    codec: &str,
    lossless: bool,
    bitrate: Option<i32>,
    sample_rate: Option<i32>,
    bit_depth: Option<i32>,
) -> i32 {
    if lossless {
        let hires = bit_depth.unwrap_or(16) > 16 || sample_rate.unwrap_or(44_100) > 48_000;
        return if hires { 1200 } else { 1000 };
    }
    let kbps = bitrate.map(|b| b as f32 / 1000.0).unwrap_or(128.0);
    let eff = (kbps * codec_efficiency(codec)).min(600.0);
    eff.round() as i32
}

pub fn quality_tier(
    codec: &str,
    lossless: bool,
    bitrate: Option<i32>,
    sample_rate: Option<i32>,
    bit_depth: Option<i32>,
) -> QualityTier {
    let score = quality_score(codec, lossless, bitrate, sample_rate, bit_depth);
    match score {
        s if s >= 1200 => QualityTier::HiRes,
        s if s >= 1000 => QualityTier::Lossless,
        s if s >= 256 => QualityTier::High,
        s if s >= 128 => QualityTier::Standard,
        _ => QualityTier::Low,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ordering() {
        let flac = quality_score("flac", true, None, Some(44_100), Some(16));
        let hires = quality_score("flac", true, None, Some(96_000), Some(24));
        let opus160 = quality_score("opus", false, Some(160_000), None, None);
        let mp3_320 = quality_score("mp3", false, Some(320_000), None, None);
        let aac128 = quality_score("aac", false, Some(128_000), None, None);
        assert!(hires > flac && flac > mp3_320 && mp3_320 > opus160 && opus160 > aac128);
        assert_eq!(quality_tier("opus", false, Some(160_000), None, None), QualityTier::High);
        assert_eq!(quality_tier("mp3", false, Some(128_000), None, None), QualityTier::Standard);
    }
}
