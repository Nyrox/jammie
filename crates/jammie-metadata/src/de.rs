//! Lenient deserialisation helpers for sloppy upstream JSON.

use serde::de::{self, DeserializeOwned, Deserializer};
use serde::Deserialize;

/// Accept a number, a numeric string, null or garbage (→ None).
pub fn opt_num<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    Ok(match v {
        serde_json::Value::Number(n) => n.as_f64(),
        serde_json::Value::String(s) => s.trim().replace(',', "").parse().ok(),
        _ => None,
    })
}

/// Like [`opt_num`] but defaulting to 0.
pub fn num<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    opt_num(d).map(|v| v.unwrap_or(0.0))
}

/// Accept a single object, an array of objects, or null/absent (→ empty). Elements that fail to
/// parse are skipped rather than failing the whole document.
pub fn one_or_many<'de, D, T>(d: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    let v = serde_json::Value::deserialize(d)?;
    Ok(match v {
        serde_json::Value::Array(items) => items.into_iter().filter_map(|i| serde_json::from_value(i).ok()).collect(),
        serde_json::Value::Null => vec![],
        other @ serde_json::Value::Object(_) => serde_json::from_value(other).ok().into_iter().collect(),
        _ => vec![],
    })
}

/// A string or null/absent → Option<String>, treating "" as None.
pub fn opt_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    Ok(match v {
        serde_json::Value::String(s) if !s.trim().is_empty() => Some(s),
        serde_json::Value::Number(n) => Some(n.to_string()),
        _ => None,
    })
}

/// Map an arbitrary deserialisation error to our error type.
pub fn parse<T: DeserializeOwned>(service: &str, body: &str) -> jammie_core::Result<T> {
    serde_json::from_str(body).map_err(|e| {
        let snippet: String = body.chars().take(200).collect();
        jammie_core::Error::upstream(service.to_string(), format!("unexpected response ({e}): {snippet}"))
    })
}

#[allow(dead_code)]
pub fn invalid<E: de::Error>(msg: &str) -> E {
    E::custom(msg)
}
