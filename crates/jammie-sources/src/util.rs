//! Small helpers shared by the provider implementations.

use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::Value;

/// Navigate nested JSON with a dotted path; numeric segments index arrays.
/// `jpath(v, "contents.tabs.0.tabRenderer")`.
pub(crate) fn jpath<'a>(v: &'a Value, path: &str) -> Option<&'a Value> {
    let mut cur = v;
    for seg in path.split('.') {
        if seg.is_empty() {
            continue;
        }
        cur = match cur {
            Value::Object(m) => m.get(seg)?,
            Value::Array(a) => a.get(seg.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }
    Some(cur)
}

/// String at a path (non-empty, trimmed).
pub(crate) fn jstr(v: &Value, path: &str) -> Option<String> {
    jpath(v, path).and_then(as_string)
}

/// Integer at a path (accepts numbers and numeric strings).
pub(crate) fn jint(v: &Value, path: &str) -> Option<i64> {
    jpath(v, path).and_then(as_i64)
}

pub(crate) fn as_string(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => {
            let t = s.trim();
            (!t.is_empty()).then(|| t.to_string())
        }
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

pub(crate) fn as_i64(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

/// Recursively collect every value stored under `key`, in document order.
pub(crate) fn find_all<'a>(v: &'a Value, key: &str) -> Vec<&'a Value> {
    let mut out = Vec::new();
    fn walk<'a>(v: &'a Value, key: &str, out: &mut Vec<&'a Value>) {
        match v {
            Value::Object(m) => {
                for (k, child) in m {
                    if k == key {
                        out.push(child);
                    } else {
                        walk(child, key, out);
                    }
                }
            }
            Value::Array(a) => a.iter().for_each(|c| walk(c, key, out)),
            _ => {}
        }
    }
    walk(v, key, &mut out);
    out
}

/// First value stored under `key` anywhere in the tree.
pub(crate) fn find_first<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    match v {
        Value::Object(m) => {
            if let Some(x) = m.get(key) {
                return Some(x);
            }
            m.values().find_map(|c| find_first(c, key))
        }
        Value::Array(a) => a.iter().find_map(|c| find_first(c, key)),
        _ => None,
    }
}

static YEAR_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\b(1[89]\d{2}|2[01]\d{2})\b").unwrap());

/// First plausible 4-digit year in a string.
pub(crate) fn year_in(s: &str) -> Option<i32> {
    YEAR_RE.find(s).and_then(|m| m.as_str().parse().ok())
}

/// Parse "226K", "1.2M", "3.79M monthly audience", "12,345" into a number.
pub(crate) fn parse_count(s: &str) -> Option<i64> {
    let t = s.trim();
    let num: String = t.chars().take_while(|c| c.is_ascii_digit() || *c == '.' || *c == ',').collect();
    if num.is_empty() {
        return None;
    }
    let base: f64 = num.replace(',', "").parse().ok()?;
    let rest = t[num.len()..].trim_start();
    let mult = match rest.chars().next() {
        Some('K') | Some('k') => 1e3,
        Some('M') | Some('m') => 1e6,
        Some('B') | Some('b') => 1e9,
        _ => 1.0,
    };
    Some((base * mult).round() as i64)
}

static DURATION_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^\d{1,3}(:\d{2}){1,2}$").unwrap());

/// "4:48" / "1:02:03" → milliseconds (only for strings that look exactly like a duration).
pub(crate) fn duration_text_ms(s: &str) -> Option<i64> {
    let t = s.trim();
    if DURATION_RE.is_match(t) { jammie_core::text::parse_duration_ms(t) } else { None }
}

/// Extract a query parameter from a URL string.
pub(crate) fn query_param(u: &str, key: &str) -> Option<String> {
    let parsed = url::Url::parse(u).ok()?;
    parsed.query_pairs().find(|(k, _)| k == key).map(|(_, v)| v.into_owned())
}

/// Normalise a user-pasted URL: trim, add scheme when missing.
pub(crate) fn parse_loose_url(s: &str) -> Option<url::Url> {
    let t = s.trim();
    if t.is_empty() {
        return None;
    }
    let with_scheme = if t.contains("://") { t.to_string() } else { format!("https://{t}") };
    url::Url::parse(&with_scheme).ok()
}

/// Join display artists: ["A"] → "A", ["A","B"] → "A & B", ["A","B","C"] → "A, B & C".
pub(crate) fn join_artists(names: &[String]) -> String {
    match names.len() {
        0 => String::new(),
        1 => names[0].clone(),
        n => format!("{} & {}", names[..n - 1].join(", "), names[n - 1]),
    }
}

/// Unix seconds → `YYYY-MM-DD` (UTC).
pub(crate) fn date_from_unix(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Days since 1970-01-01 → (year, month, day). (Howard Hinnant's algorithm.)
pub(crate) fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Parse Bandcamp-style dates ("12 Dec 2025 00:00:00 GMT") into `YYYY-MM-DD`.
pub(crate) fn parse_human_date(s: &str) -> Option<String> {
    let parts: Vec<&str> = s.split_whitespace().collect();
    if parts.len() < 3 {
        return None;
    }
    let day: u32 = parts[0].parse().ok()?;
    let month = match parts[1].to_ascii_lowercase().get(..3)? {
        "jan" => 1,
        "feb" => 2,
        "mar" => 3,
        "apr" => 4,
        "may" => 5,
        "jun" => 6,
        "jul" => 7,
        "aug" => 8,
        "sep" => 9,
        "oct" => 10,
        "nov" => 11,
        "dec" => 12,
        _ => return None,
    };
    let year: i32 = parts[2].parse().ok()?;
    Some(format!("{year:04}-{month:02}-{day:02}"))
}

pub(crate) fn now_ms() -> i64 {
    jammie_core::time::now_ms()
}

/// Truncate a string for error messages.
pub(crate) fn snippet(s: &str, n: usize) -> String {
    let t: String = s.chars().take(n).collect();
    if s.chars().count() > n { format!("{t}…") } else { t }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn paths() {
        let v = json!({"a": [{"b": "x"}, {"b": " y "}]});
        assert_eq!(jstr(&v, "a.1.b").as_deref(), Some("y"));
        assert!(jpath(&v, "a.5").is_none());
        assert_eq!(find_all(&v, "b").len(), 2);
    }

    #[test]
    fn counts_and_dates() {
        assert_eq!(parse_count("226K"), Some(226_000));
        assert_eq!(parse_count("3.79M monthly audience"), Some(3_790_000));
        assert_eq!(parse_count("12,345"), Some(12_345));
        assert_eq!(duration_text_ms("4:48"), Some(288_000));
        assert_eq!(duration_text_ms("2008"), None);
        assert_eq!(date_from_unix(1_610_409_600), "2021-01-12");
        assert_eq!(parse_human_date("12 Dec 2025 00:00:00 GMT").as_deref(), Some("2025-12-12"));
        assert_eq!(join_artists(&["A".into(), "B".into(), "C".into()]), "A, B & C");
        assert_eq!(year_in("Album • 1994"), Some(1994));
    }
}
