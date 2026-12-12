//! AcoustID fingerprint lookups (needs a free application API key from acoustid.org).

use std::sync::Arc;
use std::time::Duration;

use jammie_core::http::Http;
use jammie_core::throttle::Throttle;
use jammie_core::{Error, Result};
use once_cell::sync::Lazy;
use serde::{Deserialize, Serialize};

/// AcoustID allows 3 requests/second.
static THROTTLE: Lazy<Arc<Throttle>> = Lazy::new(|| Arc::new(Throttle::new(Duration::from_millis(340))));

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct AcoustIdRecording {
    /// MusicBrainz recording id.
    pub id: String,
    pub title: Option<String>,
    pub duration_ms: Option<i64>,
    pub artists: Vec<String>,
    pub release_group_ids: Vec<String>,
    pub release_ids: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct AcoustIdMatch {
    /// AcoustID track id.
    pub id: String,
    /// 0..1 fingerprint similarity.
    pub score: f32,
    pub recordings: Vec<AcoustIdRecording>,
}

mod raw {
    use serde::Deserialize;

    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct Response {
        pub status: String,
        pub error: Option<ErrorBody>,
        pub results: Vec<Result>,
    }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct ErrorBody {
        pub code: i64,
        pub message: String,
    }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct Result {
        pub id: String,
        pub score: f64,
        pub recordings: Vec<Recording>,
    }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct Recording {
        pub id: String,
        pub title: Option<String>,
        #[serde(deserialize_with = "crate::de::opt_num")]
        pub duration: Option<f64>,
        pub artists: Vec<Named>,
        pub releasegroups: Vec<ReleaseGroup>,
        pub releases: Vec<Named>,
    }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct Named {
        pub id: String,
        pub name: Option<String>,
    }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct ReleaseGroup {
        pub id: String,
        pub releases: Vec<Named>,
    }
}

pub fn parse_lookup(json: &str) -> Result<Vec<AcoustIdMatch>> {
    let r: raw::Response = crate::de::parse("acoustid", json)?;
    if r.status != "ok" {
        let err = r.error.unwrap_or_default();
        return Err(match err.code {
            4..=6 => Error::Unauthorized(format!("acoustid: {}", err.message)),
            14 => Error::RateLimited("acoustid".into()),
            _ => Error::upstream("acoustid", format!("error {}: {}", err.code, err.message)),
        });
    }
    let mut out: Vec<AcoustIdMatch> = r
        .results
        .into_iter()
        .map(|res| AcoustIdMatch {
            id: res.id,
            score: res.score as f32,
            recordings: res
                .recordings
                .into_iter()
                .filter(|rec| !rec.id.is_empty())
                .map(|rec| {
                    let mut release_ids: Vec<String> = rec.releases.iter().map(|r| r.id.clone()).collect();
                    for rg in &rec.releasegroups {
                        release_ids.extend(rg.releases.iter().map(|r| r.id.clone()));
                    }
                    release_ids.sort();
                    release_ids.dedup();
                    AcoustIdRecording {
                        id: rec.id,
                        title: rec.title,
                        duration_ms: rec.duration.map(|d| (d * 1000.0) as i64),
                        artists: rec.artists.into_iter().filter_map(|a| a.name).collect(),
                        release_group_ids: rec.releasegroups.into_iter().map(|g| g.id).collect(),
                        release_ids,
                    }
                })
                .collect(),
        })
        .collect();
    out.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
    Ok(out)
}

#[derive(Clone)]
pub struct AcoustId {
    http: Http,
    api_key: String,
}

impl AcoustId {
    pub fn new(client: reqwest::Client, api_key: impl Into<String>) -> Self {
        Self { http: Http::new(client, "acoustid").with_throttle(THROTTLE.clone()), api_key: api_key.into() }
    }

    /// Look up a Chromaprint fingerprint (compressed base64 form, as produced by `fpcalc`).
    pub async fn lookup(&self, fingerprint: &str, duration_secs: u32) -> Result<Vec<AcoustIdMatch>> {
        if self.api_key.trim().is_empty() {
            return Err(Error::NotConfigured("AcoustID API key".into()));
        }
        let form = [
            ("client", self.api_key.clone()),
            ("format", "json".into()),
            ("meta", "recordings releasegroups releases compress".into()),
            ("duration", duration_secs.to_string()),
            ("fingerprint", fingerprint.to_string()),
        ];
        // AcoustID returns 400 for invalid keys with a JSON body; handle the body either way.
        let resp = {
            if let Some(t) = self.http.throttle() {
                t.wait().await;
            }
            self.http.client.post("https://api.acoustid.org/v2/lookup").form(&form).send().await?
        };
        let status = resp.status();
        let body = resp.text().await?;
        if status.is_server_error() {
            return Err(Error::upstream("acoustid", format!("HTTP {status}")));
        }
        parse_lookup(&body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lookup() {
        let m = parse_lookup(include_str!("../tests/fixtures/acoustid_lookup.json")).unwrap();
        assert_eq!(m.len(), 2);
        assert!(m[0].score > m[1].score);
        let rec = &m[0].recordings[0];
        assert_eq!(rec.id, "af87f70f-14e1-452b-ba66-b3e1be7fbdf1");
        assert_eq!(rec.duration_ms, Some(258_000));
        assert_eq!(rec.artists, vec!["My Bloody Valentine"]);
        assert!(rec.release_ids.contains(&"2fd724cb-63f0-4c50-a7bc-7a156d3d3f5a".to_string()));
        assert_eq!(rec.release_group_ids, vec!["cb76227e-3ac0-3002-9a10-615a5b73cc59"]);
    }

    #[test]
    fn maps_errors() {
        let e = parse_lookup(r#"{"status":"error","error":{"code":4,"message":"invalid API key"}}"#).unwrap_err();
        assert!(matches!(e, Error::Unauthorized(_)));
    }
}
