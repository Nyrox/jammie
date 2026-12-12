//! Cover Art Archive (coverartarchive.org) — artwork for MusicBrainz releases.

use jammie_core::http::Http;
use jammie_core::{Error, Result};
use serde::{Deserialize, Serialize};

/// Refuse to download absurdly large images.
const MAX_IMAGE_BYTES: usize = 40 * 1024 * 1024;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct CoverImage {
    pub url: String,
    pub thumbnail_url: Option<String>,
    /// ~1200px rendition when available (good default for storing).
    pub large_url: Option<String>,
    pub front: bool,
    pub back: bool,
    pub types: Vec<String>,
    pub width: Option<i32>,
    pub height: Option<i32>,
}

mod raw {
    use serde::Deserialize;
    use std::collections::BTreeMap;

    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct Listing {
        pub images: Vec<Image>,
    }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    pub struct Image {
        pub image: String,
        pub front: bool,
        pub back: bool,
        pub approved: Option<bool>,
        pub types: Vec<String>,
        pub thumbnails: BTreeMap<String, String>,
    }
}

pub fn parse_listing(json: &str) -> Result<Vec<CoverImage>> {
    let l: raw::Listing = crate::de::parse("coverartarchive", json)?;
    let mut out: Vec<CoverImage> = l
        .images
        .into_iter()
        .filter(|i| !i.image.is_empty() && i.approved != Some(false))
        .map(|i| {
            let thumb = i.thumbnails.get("500").or_else(|| i.thumbnails.get("large")).or_else(|| i.thumbnails.get("250")).cloned();
            CoverImage {
                url: https(&i.image),
                thumbnail_url: thumb.map(|t| https(&t)),
                large_url: i.thumbnails.get("1200").map(|t| https(t)),
                front: i.front,
                back: i.back,
                types: i.types,
                width: None,
                height: None,
            }
        })
        .collect();
    // Front first.
    out.sort_by_key(|c| !c.front);
    Ok(out)
}

fn https(u: &str) -> String {
    u.strip_prefix("http://").map(|r| format!("https://{r}")).unwrap_or_else(|| u.to_string())
}

#[derive(Clone)]
pub struct CoverArtArchive {
    http: Http,
}

impl CoverArtArchive {
    pub fn new(client: reqwest::Client) -> Self {
        Self { http: Http::new(client, "coverartarchive") }
    }

    /// All images of a release (front first). Empty when the release has no artwork.
    pub async fn release_images(&self, release_id: &str) -> Result<Vec<CoverImage>> {
        let url = format!("https://coverartarchive.org/release/{release_id}");
        match self.http.text(|| self.http.client.get(&url).header("Accept", "application/json")).await {
            Ok(body) => parse_listing(&body),
            Err(Error::NotFound(_)) => Ok(vec![]),
            Err(e) => Err(e),
        }
    }

    /// Front cover chosen for a release group (CAA picks a representative release).
    pub async fn release_group_front(&self, rg_id: &str) -> Result<Option<CoverImage>> {
        let url = format!("https://coverartarchive.org/release-group/{rg_id}");
        match self.http.text(|| self.http.client.get(&url).header("Accept", "application/json")).await {
            Ok(body) => Ok(parse_listing(&body)?.into_iter().find(|c| c.front)),
            Err(Error::NotFound(_)) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Download image bytes (follows redirects to archive.org).
    pub async fn fetch(&self, url: &str) -> Result<Vec<u8>> {
        fetch_image(&self.http, url).await
    }
}

/// Download an image with a size cap. Shared by providers that return artwork URLs.
pub async fn fetch_image(http: &Http, url: &str) -> Result<Vec<u8>> {
    let resp = http.send(|| http.client.get(url)).await?;
    if let Some(len) = resp.content_length()
        && len as usize > MAX_IMAGE_BYTES
    {
        return Err(Error::invalid(format!("image too large ({len} bytes)")));
    }
    let bytes = resp.bytes().await?;
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(Error::invalid("image too large"));
    }
    Ok(bytes.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_caa_listing() {
        let imgs = parse_listing(include_str!("../tests/fixtures/caa_release.json")).unwrap();
        assert!(!imgs.is_empty());
        assert!(imgs[0].front);
        assert!(imgs[0].url.starts_with("https://"));
        assert!(imgs[0].large_url.as_deref().unwrap().contains("1200"));
    }
}
