//! ListenBrainz (no key): similar artists from real listening sessions, by MusicBrainz id.

use std::time::Duration;

use jammie_core::cache::ProviderCache;
use jammie_core::http::Http;
use jammie_core::Result;
use serde::{Deserialize, Serialize};

const TTL: Duration = Duration::from_secs(30 * 24 * 3600);
/// The dataset ListenBrainz's own "similar artists" pages use.
const ALGORITHM: &str = "session_based_days_7500_session_300_contribution_5_threshold_10_limit_100_filter_True_skip_30";

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct LbSimilarArtist {
    pub artist_mbid: String,
    pub name: String,
    pub score: f64,
}

#[derive(Clone)]
pub struct ListenBrainz {
    http: Http,
    cache: ProviderCache,
}

impl ListenBrainz {
    pub fn new(client: reqwest::Client, cache: ProviderCache) -> Self {
        Self { http: Http::new(client, "listenbrainz"), cache }
    }

    /// Similar artists, most similar first, with a 0..1 score (relative to the most similar).
    pub async fn similar_artists(&self, mbid: &str) -> Result<Vec<(LbSimilarArtist, f32)>> {
        let key = format!("listenbrainz:similar:{mbid}");
        let list: Vec<LbSimilarArtist> = self
            .cache
            .get_or_fetch(&key, Some(TTL), || async {
                self.http
                    .json(|| {
                        self.http
                            .client
                            .get("https://labs.api.listenbrainz.org/similar-artists/json")
                            .query(&[("artist_mbids", mbid), ("algorithm", ALGORITHM)])
                    })
                    .await
            })
            .await?;
        let max = list.iter().map(|a| a.score).fold(0.0, f64::max).max(1.0);
        Ok(list.into_iter().filter(|a| a.artist_mbid != mbid).map(|a| { let s = (a.score / max) as f32; (a, s) }).collect())
    }
}
