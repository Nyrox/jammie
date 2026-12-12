//! Wikidata (artist images via P18 → Wikimedia Commons) and Wikipedia summaries (bios in the
//! user's language, falling back to English).

use std::time::Duration;

use jammie_core::cache::ProviderCache;
use jammie_core::http::Http;
use jammie_core::{Error, Result};
use serde::Deserialize;

const TTL: Duration = Duration::from_secs(30 * 24 * 3600);

#[derive(Deserialize, Default)]
#[serde(default)]
struct EntityData {
    entities: std::collections::BTreeMap<String, Entity>,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
pub struct Entity {
    pub id: String,
    pub claims: std::collections::BTreeMap<String, Vec<Claim>>,
    pub sitelinks: std::collections::BTreeMap<String, Sitelink>,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
pub struct Claim {
    pub mainsnak: Snak,
    pub rank: String,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
pub struct Snak {
    pub datavalue: Option<DataValue>,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
pub struct DataValue {
    pub value: serde_json::Value,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
pub struct Sitelink {
    pub title: String,
    pub url: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Summary {
    #[serde(rename = "type")]
    kind: String,
    extract: Option<String>,
    content_urls: Option<ContentUrls>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct ContentUrls {
    desktop: Option<PageUrl>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct PageUrl {
    page: Option<String>,
}

/// Commons file name → a scaled image URL (≈1000px wide).
pub fn commons_url(file: &str) -> String {
    let name = file.trim().replace(' ', "_");
    let enc: String = url::form_urlencoded::byte_serialize(name.as_bytes()).collect();
    format!("https://commons.wikimedia.org/wiki/Special:FilePath/{enc}?width=1000")
}

/// Preferred-rank P18 (image) value of an entity.
pub fn entity_image_file(e: &Entity) -> Option<String> {
    let claims = e.claims.get("P18")?;
    let pick = claims.iter().find(|c| c.rank == "preferred").or_else(|| claims.iter().find(|c| c.rank != "deprecated"))?;
    pick.mainsnak.datavalue.as_ref()?.value.as_str().map(str::to_string)
}

fn parse_entity(json: &str, qid: &str) -> Result<Entity> {
    let d: EntityData = crate::de::parse("wikidata", json)?;
    d.entities
        .get(qid)
        .cloned()
        .or_else(|| d.entities.into_values().next())
        .ok_or_else(|| Error::not_found(format!("wikidata entity {qid}")))
}

#[derive(Clone)]
pub struct Wikidata {
    http: Http,
    cache: ProviderCache,
}

impl Wikidata {
    pub fn new(client: reqwest::Client, cache: ProviderCache) -> Self {
        Self { http: Http::new(client, "wikidata"), cache }
    }

    async fn entity(&self, qid: &str) -> Result<Entity> {
        if !qid.starts_with('Q') || !qid[1..].chars().all(|c| c.is_ascii_digit()) {
            return Err(Error::invalid(format!("not a wikidata id: {qid}")));
        }
        let url = format!("https://www.wikidata.org/wiki/Special:EntityData/{qid}.json");
        let body = self.http.text(|| self.http.client.get(&url)).await?;
        parse_entity(&body, qid)
    }

    /// Wikimedia Commons image URL for an entity (artists: P18).
    pub async fn entity_image(&self, qid: &str) -> Result<Option<String>> {
        let key = format!("wikidata:image:{qid}");
        self.cache
            .get_or_fetch(&key, Some(TTL), || async { Ok(entity_image_file(&self.entity(qid).await?).map(|f| commons_url(&f))) })
            .await
    }

    /// Wikipedia lead section for an entity in `lang` (falls back to English).
    /// Returns `(text, page_url)`.
    pub async fn wikipedia_extract(&self, qid: &str, lang: &str) -> Result<Option<(String, String)>> {
        let lang = lang.split(['-', '_']).next().unwrap_or("en").to_ascii_lowercase();
        let key = format!("wikidata:extract:{qid}:{lang}");
        self.cache
            .get_or_fetch(&key, Some(TTL), || async {
                let e = self.entity(qid).await?;
                for l in [lang.as_str(), "en"] {
                    let Some(link) = e.sitelinks.get(&format!("{l}wiki")) else { continue };
                    let title: String = url::form_urlencoded::byte_serialize(link.title.replace(' ', "_").as_bytes()).collect();
                    let url = format!("https://{l}.wikipedia.org/api/rest_v1/page/summary/{title}");
                    let s: Summary = match self.http.json(|| self.http.client.get(&url)).await {
                        Ok(s) => s,
                        Err(Error::NotFound(_)) => continue,
                        Err(e) => return Err(e),
                    };
                    if s.kind == "disambiguation" {
                        continue;
                    }
                    if let Some(text) = s.extract.filter(|t| !t.trim().is_empty()) {
                        let page = s
                            .content_urls
                            .and_then(|c| c.desktop)
                            .and_then(|d| d.page)
                            .or_else(|| link.url.clone())
                            .unwrap_or_default();
                        return Ok(Some((text, page)));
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
    fn parses_entity_and_image() {
        let e = parse_entity(include_str!("../tests/fixtures/wikidata_entity.json"), "Q483828").unwrap();
        let file = entity_image_file(&e).unwrap();
        assert!(file.starts_with("Sigur Rós"));
        let url = commons_url(&file);
        assert!(url.starts_with("https://commons.wikimedia.org/wiki/Special:FilePath/Sigur_R%C3%B3s"));
        assert!(e.sitelinks.contains_key("jawiki"));
    }

    #[test]
    fn parses_summary() {
        let s: Summary = serde_json::from_str(include_str!("../tests/fixtures/wikipedia_summary.json")).unwrap();
        assert!(s.extract.unwrap().contains("Sigur Rós"));
        assert!(s.content_urls.unwrap().desktop.unwrap().page.unwrap().starts_with("https://en.wikipedia.org"));
    }
}
