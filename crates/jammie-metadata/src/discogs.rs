//! Discogs database search — genres + styles (styles are fine-grained and useful as genres).
//! Requires a personal access token (Discogs search needs authentication).

use std::sync::Arc;
use std::time::Duration;

use jammie_core::cache::ProviderCache;
use jammie_core::http::Http;
use jammie_core::throttle::Throttle;
use jammie_core::{Error, Result, text};
use once_cell::sync::Lazy;
use serde::{Deserialize, Serialize};

const TTL: Duration = Duration::from_secs(30 * 24 * 3600);

/// Authenticated limit is 60 requests/minute.
static THROTTLE: Lazy<Arc<Throttle>> = Lazy::new(|| Arc::new(Throttle::new(Duration::from_millis(1100))));

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct DiscogsRelease {
    pub id: i64,
    /// `master` or `release`.
    pub kind: String,
    pub master_id: Option<i64>,
    pub title: String,
    pub artist: String,
    pub year: Option<i32>,
    pub genres: Vec<String>,
    pub styles: Vec<String>,
    pub url: String,
    pub cover_url: Option<String>,
    pub score: f32,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct SearchResp {
    results: Vec<RawResult>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawResult {
    id: i64,
    #[serde(rename = "type")]
    kind: String,
    master_id: Option<i64>,
    title: String,
    #[serde(deserialize_with = "crate::de::opt_num")]
    year: Option<f64>,
    genre: Vec<String>,
    style: Vec<String>,
    uri: String,
    cover_image: Option<String>,
}

/// Discogs disambiguates artists with " (2)" suffixes and marks names with "*"; strip both.
fn clean_artist(s: &str) -> String {
    static RE: Lazy<regex::Regex> = Lazy::new(|| regex::Regex::new(r"\s*\(\d+\)\s*$").unwrap());
    RE.replace(s.trim().trim_end_matches('*'), "").trim().to_string()
}

/// Search titles look like "Artist - Title".
fn split_title(t: &str) -> (String, String) {
    match t.split_once(" - ") {
        Some((a, b)) => (clean_artist(a), b.trim().to_string()),
        None => (String::new(), t.trim().to_string()),
    }
}

pub fn pick_best(artist: &str, title: &str, year: Option<i32>, json: &str) -> Result<Option<DiscogsRelease>> {
    let r: SearchResp = crate::de::parse("discogs", json)?;
    let mut best: Option<DiscogsRelease> = None;
    for res in r.results {
        let (a, t) = split_title(&res.title);
        let ts = text::title_similarity(title, &t);
        let as_ = if a.is_empty() { 0.5 } else { text::artist_similarity(artist, &a) };
        let ys = match (year, res.year.map(|y| y as i32)) {
            (Some(x), Some(y)) if x == y => 1.0,
            (Some(x), Some(y)) => (1.0 - ((x - y).abs() as f64) / 5.0).max(0.0),
            _ => 0.5,
        };
        let score = (ts * 0.55 + as_ * 0.35 + ys * 0.10) as f32;
        if ts < 0.8 || as_ < 0.75 {
            continue;
        }
        let master_bonus = if res.kind == "master" { 0.01 } else { 0.0 };
        if best.as_ref().is_none_or(|b| score + master_bonus > b.score) {
            best = Some(DiscogsRelease {
                id: res.id,
                kind: res.kind.clone(),
                master_id: res.master_id.filter(|m| *m > 0),
                title: t,
                artist: a,
                year: res.year.map(|y| y as i32).filter(|y| *y > 0),
                genres: res.genre,
                styles: res.style,
                url: format!("https://www.discogs.com{}", if res.uri.starts_with('/') { res.uri.clone() } else { format!("/{}", res.uri) }),
                cover_url: res.cover_image.filter(|c| !c.contains("spacer.gif")),
                score: score + master_bonus,
            });
        }
    }
    Ok(best)
}

#[derive(Clone)]
pub struct Discogs {
    http: Http,
    cache: ProviderCache,
    token: String,
}

impl Discogs {
    pub fn new(client: reqwest::Client, cache: ProviderCache, token: impl Into<String>) -> Self {
        Self { http: Http::new(client, "discogs").with_throttle(THROTTLE.clone()), cache, token: token.into() }
    }

    /// Username the token belongs to (`GET /oauth/identity`, works with personal tokens).
    pub async fn identity(&self) -> Result<String> {
        if self.token.trim().is_empty() {
            return Err(Error::NotConfigured("Discogs token".into()));
        }
        let auth = format!("Discogs token={}", self.token);
        let v: serde_json::Value = self.http.json(|| self.http.client.get("https://api.discogs.com/oauth/identity").header("Authorization", &auth)).await?;
        v.get("username").and_then(|u| u.as_str()).map(str::to_string).ok_or_else(|| Error::upstream("discogs", "identity without a username"))
    }

    /// Find the best matching master (preferred) or release.
    pub async fn find_release(&self, artist: &str, title: &str, year: Option<i32>) -> Result<Option<DiscogsRelease>> {
        if self.token.trim().is_empty() {
            return Err(Error::NotConfigured("Discogs token".into()));
        }
        let title_c = text::clean_title(title);
        let key = format!("discogs:find:{}|{}|{}", text::fold(artist), text::fold(&title_c), year.unwrap_or(0));
        self.cache
            .get_or_fetch(&key, Some(TTL), || async {
                for kind in ["master", "release"] {
                    let auth = format!("Discogs token={}", self.token);
                    let body = self
                        .http
                        .text(|| {
                            self.http
                                .client
                                .get("https://api.discogs.com/database/search")
                                .header("Authorization", &auth)
                                .query(&[("type", kind), ("artist", artist), ("release_title", title_c.as_str()), ("per_page", "15")])
                        })
                        .await?;
                    if let Some(found) = pick_best(artist, &title_c, year, &body)? {
                        return Ok(Some(found));
                    }
                }
                Ok(None)
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_master() {
        let r = pick_best("My Bloody Valentine", "Loveless", Some(1991), include_str!("../tests/fixtures/discogs_search.json"))
            .unwrap()
            .unwrap();
        assert_eq!(r.id, 6264);
        assert_eq!(r.kind, "master");
        assert!(r.styles.contains(&"Shoegaze".to_string()));
        assert_eq!(r.url, "https://www.discogs.com/master/6264-My-Bloody-Valentine-Loveless");
        assert!(pick_best("Someone Else", "Loveless", None, include_str!("../tests/fixtures/discogs_search.json")).unwrap().is_none());
    }

    #[test]
    fn cleans_artist_names() {
        assert_eq!(clean_artist("Nirvana (2)"), "Nirvana");
        assert_eq!(clean_artist("Björk*"), "Björk");
    }
}
