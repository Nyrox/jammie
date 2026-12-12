//! Time helpers. All persisted timestamps are unix milliseconds.

use std::time::{SystemTime, UNIX_EPOCH};

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub const SECOND: i64 = 1_000;
pub const MINUTE: i64 = 60 * SECOND;
pub const HOUR: i64 = 60 * MINUTE;
pub const DAY: i64 = 24 * HOUR;

/// Extract a year from a partial date (`YYYY`, `YYYY-MM`, `YYYY-MM-DD`, or free text containing one).
pub fn year_of(date: &str) -> Option<i32> {
    let digits: String = date.trim().chars().take(4).collect();
    if digits.len() == 4 && digits.chars().all(|c| c.is_ascii_digit()) {
        return digits.parse().ok().filter(|y| (1000..=3000).contains(y));
    }
    // Fallback: first 4-digit run.
    let re = once_cell::sync::Lazy::force(&YEAR_RE);
    re.find(date).and_then(|m| m.as_str().parse().ok())
}

static YEAR_RE: once_cell::sync::Lazy<regex::Regex> =
    once_cell::sync::Lazy::new(|| regex::Regex::new(r"\b(1[0-9]{3}|2[0-9]{3})\b").unwrap());

/// Normalise a partial date to `YYYY`, `YYYY-MM` or `YYYY-MM-DD`. Returns None if unparseable.
pub fn normalize_date(date: &str) -> Option<String> {
    let d = date.trim();
    let parts: Vec<&str> = d.split(|c| c == '-' || c == '.' || c == '/').collect();
    match parts.as_slice() {
        [y] if y.len() == 4 && y.chars().all(|c| c.is_ascii_digit()) => Some(y.to_string()),
        [y, m] if y.len() == 4 => {
            let m: u32 = m.parse().ok()?;
            (1..=12).contains(&m).then(|| format!("{y}-{m:02}"))
        }
        [y, m, day, ..] if y.len() == 4 => {
            let m: u32 = m.parse().ok()?;
            let dd: u32 = day.get(..2.min(day.len()))?.parse().ok()?;
            ((1..=12).contains(&m) && (1..=31).contains(&dd)).then(|| format!("{y}-{m:02}-{dd:02}"))
        }
        _ => year_of(d).map(|y| y.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dates() {
        assert_eq!(normalize_date("1991-11-04"), Some("1991-11-04".into()));
        assert_eq!(normalize_date("1991-1"), Some("1991-01".into()));
        assert_eq!(normalize_date("1991"), Some("1991".into()));
        assert_eq!(normalize_date("2004-03-15T00:00:00Z"), Some("2004-03-15".into()));
        assert_eq!(normalize_date("released 1977"), Some("1977".into()));
        assert_eq!(year_of("1991-11-04"), Some(1991));
    }
}
