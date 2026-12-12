//! Small helpers for rusqlite code.

use rusqlite::types::{ToSql, Value};
use rusqlite::{Connection, OptionalExtension, Row};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::Result;

/// `?,?,?` placeholder list for `IN (...)` clauses.
pub fn placeholders(n: usize) -> String {
    let mut s = String::with_capacity(n * 2);
    for i in 0..n {
        if i > 0 {
            s.push(',');
        }
        s.push('?');
    }
    s
}

/// Convert a slice of strings into owned SQL values (for dynamic parameter lists).
pub fn str_values<S: AsRef<str>>(items: &[S]) -> Vec<Value> {
    items.iter().map(|s| Value::Text(s.as_ref().to_string())).collect()
}

/// Parse a JSON text column, falling back to `Default` on NULL or malformed data.
pub fn json_col<T: DeserializeOwned + Default>(row: &Row, idx: &str) -> rusqlite::Result<T> {
    let raw: Option<String> = row.get(idx)?;
    Ok(raw.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default())
}

/// Parse an optional JSON text column.
pub fn json_opt<T: DeserializeOwned>(row: &Row, idx: &str) -> rusqlite::Result<Option<T>> {
    let raw: Option<String> = row.get(idx)?;
    Ok(raw.and_then(|s| serde_json::from_str(&s).ok()))
}

pub fn to_json<T: Serialize>(v: &T) -> String {
    serde_json::to_string(v).unwrap_or_else(|_| "null".into())
}

/// Read a setting value (JSON) by key.
pub fn get_setting<T: DeserializeOwned>(conn: &Connection, key: &str) -> Result<Option<T>> {
    let raw: Option<String> =
        conn.query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| r.get(0)).optional()?;
    Ok(raw.and_then(|s| serde_json::from_str(&s).ok()))
}

/// Write a setting value (JSON) by key.
pub fn set_setting<T: Serialize>(conn: &Connection, key: &str, value: &T) -> Result<()> {
    conn.execute(
        "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, jm_now())
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        rusqlite::params![key, to_json(value)],
    )?;
    Ok(())
}

/// Dynamic parameter builder for hand-assembled queries.
#[derive(Default)]
pub struct Params {
    values: Vec<Value>,
}

impl Params {
    pub fn new() -> Self {
        Self::default()
    }
    /// Push a value and return its `?N` placeholder.
    pub fn push(&mut self, v: impl Into<Value>) -> String {
        self.values.push(v.into());
        format!("?{}", self.values.len())
    }
    /// Push many values and return a `?a,?b,…` list.
    pub fn push_list<I, V>(&mut self, items: I) -> String
    where
        I: IntoIterator<Item = V>,
        V: Into<Value>,
    {
        let ph: Vec<String> = items.into_iter().map(|v| self.push(v)).collect();
        if ph.is_empty() { "NULL".into() } else { ph.join(",") }
    }
    pub fn as_params(&self) -> Vec<&dyn ToSql> {
        self.values.iter().map(|v| v as &dyn ToSql).collect()
    }
    pub fn len(&self) -> usize {
        self.values.len()
    }
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }
}
