//! Small helpers shared across server modules.

use jammie_core::time;

/// Seed that changes once per day (stable "random" orderings within a day).
pub fn day_seed() -> i64 {
    time::now_ms() / time::DAY
}

/// Seed that changes every `hours` hours.
pub fn period_seed(hours: i64) -> i64 {
    time::now_ms() / (hours.max(1) * time::HOUR)
}

/// Deterministic pseudo-random u64 from a seed and a string (FNV-1a + splitmix).
pub fn hash_mix(seed: i64, s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325 ^ (seed as u64);
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    let mut z = h.wrapping_add(0x9e3779b97f4a7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
    z ^ (z >> 31)
}

/// Uniform float in [0,1) derived from `hash_mix`.
pub fn unit_rand(seed: i64, s: &str) -> f64 {
    (hash_mix(seed, s) >> 11) as f64 / (1u64 << 53) as f64
}

/// Clamp a client supplied page size.
pub fn clamp_limit(v: Option<u32>, default: u32, max: u32) -> u32 {
    v.unwrap_or(default).clamp(1, max)
}

/// Encode an offset cursor.
pub fn offset_cursor(offset: i64) -> String {
    format!("o{offset}")
}

pub fn parse_offset_cursor(c: Option<&str>) -> i64 {
    c.and_then(|c| c.strip_prefix('o')).and_then(|n| n.parse().ok()).unwrap_or(0).max(0)
}

/// Make a string safe as a single path component for exports / zip entries while keeping
/// non-ASCII characters intact.
pub fn safe_component(s: &str) -> String {
    let cleaned = sanitize_filename::sanitize_with_options(
        s.trim(),
        sanitize_filename::Options { windows: true, truncate: true, replacement: "_" },
    );
    let cleaned = cleaned.trim_matches(|c: char| c == '.' || c.is_whitespace()).to_string();
    if cleaned.is_empty() { "_".into() } else { cleaned }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn components() {
        assert_eq!(safe_component("AC/DC"), "AC_DC");
        assert_eq!(safe_component("Sigur Rós: ( )"), "Sigur Rós_ ( )");
        assert_eq!(safe_component("椎名林檎"), "椎名林檎");
        assert_eq!(safe_component(".."), "_");
    }

    #[test]
    fn rand_is_stable() {
        assert_eq!(hash_mix(1, "a"), hash_mix(1, "a"));
        assert_ne!(hash_mix(1, "a"), hash_mix(2, "a"));
        let u = unit_rand(5, "x");
        assert!((0.0..1.0).contains(&u));
    }
}
