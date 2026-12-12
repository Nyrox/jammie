//! RateYourMusic genre lookups (opt-in).
//!
//! RYM has no public API and its terms forbid scraping; this module exists because the operator
//! explicitly opted in. It is deliberately slow and polite:
//! * a process-wide throttle, never faster than one request per configured interval (≥ 10 s);
//! * successful results are cached forever (negative results for 30 days);
//! * Cloudflare challenges / blocks are detected and reported as errors (and back the throttle
//!   off for a long time) instead of retrying.

use std::sync::Arc;
use std::time::Duration;

use jammie_core::cache::ProviderCache;
use jammie_core::http::BROWSER_UA;
use jammie_core::throttle::Throttle;
use jammie_core::{Error, Result, text};
use once_cell::sync::Lazy;
use scraper::{ElementRef, Html, Selector};
use serde::{Deserialize, Serialize};

const BASE: &str = "https://rateyourmusic.com";
const MIN_INTERVAL: Duration = Duration::from_secs(10);
const NEGATIVE_TTL: Duration = Duration::from_secs(30 * 24 * 3600);

static THROTTLE: Lazy<Arc<Throttle>> = Lazy::new(|| Arc::new(Throttle::new(MIN_INTERVAL)));

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct RymRelease {
    pub url: String,
    pub title: String,
    pub artist: String,
    pub year: Option<i32>,
    /// Album | EP | Single | Compilation | …
    pub release_type: Option<String>,
    pub primary_genres: Vec<String>,
    pub secondary_genres: Vec<String>,
    pub descriptors: Vec<String>,
    /// Average rating on RYM's 0.5–5 scale.
    pub rating: Option<f32>,
    pub ratings_count: Option<i64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct RymArtist {
    pub url: String,
    pub name: String,
    pub genres: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
struct SearchHit {
    url: String,
    title: String,
    artists: Vec<String>,
    year: Option<i32>,
}

fn sel(s: &str) -> Selector {
    Selector::parse(s).expect("static selector")
}

static S_INFOBOX_ROW: Lazy<Selector> = Lazy::new(|| sel("tr.infobox"));
static S_SEARCHPAGE: Lazy<Selector> = Lazy::new(|| sel("a.searchpage"));
static S_SMALLGRAY: Lazy<Selector> = Lazy::new(|| sel(".smallgray"));
static S_ALBUM_TITLE: Lazy<Selector> = Lazy::new(|| sel(".album_title"));
static S_INFO_ROW: Lazy<Selector> = Lazy::new(|| sel("table.album_info tr"));
static S_TH: Lazy<Selector> = Lazy::new(|| sel("th"));
static S_TD: Lazy<Selector> = Lazy::new(|| sel("td"));
static S_ARTIST_LINK: Lazy<Selector> = Lazy::new(|| sel("table.album_info a.artist, .album_artist_small a.artist"));
static S_PRI_GENRES: Lazy<Selector> = Lazy::new(|| sel(".release_pri_genres a.genre, .release_pri_genres a"));
static S_SEC_GENRES: Lazy<Selector> = Lazy::new(|| sel(".release_sec_genres a.genre, .release_sec_genres a"));
static S_DESCRIPTORS: Lazy<Selector> = Lazy::new(|| sel(".release_pri_descriptors"));
static S_AVG_RATING: Lazy<Selector> = Lazy::new(|| sel(".avg_rating"));
static S_NUM_RATINGS: Lazy<Selector> = Lazy::new(|| sel(".num_ratings [itemprop=ratingCount], .num_ratings b span, .num_ratings b"));
static S_ARTIST_GENRES: Lazy<Selector> = Lazy::new(|| sel(".artist_info a.genre, .artist_genres_primary a.genre"));
static S_ARTIST_NAME: Lazy<Selector> = Lazy::new(|| sel("h1.artist_name_hdr, .artist_name_hdr"));
static S_TITLE: Lazy<Selector> = Lazy::new(|| sel("title"));

fn element_text(e: &ElementRef) -> String {
    text::collapse_whitespace(&e.text().collect::<String>())
}

/// Is this a Cloudflare interstitial / challenge rather than real content?
pub fn is_challenge(status: u16, body: &str) -> bool {
    let markers = [
        "Just a moment...",
        "challenges.cloudflare.com",
        "cf_chl_opt",
        "cf-chl-",
        "Attention Required! | Cloudflare",
        "Enable JavaScript and cookies to continue",
    ];
    (status == 403 || status == 503 || status == 429 || body.len() < 20_000) && markers.iter().any(|m| body.contains(m))
}

fn is_block_page(body: &str) -> bool {
    let b = body.to_ascii_lowercase();
    b.contains("temporarily blocked") || b.contains("you have been blocked") || b.contains("too many requests")
}

fn parse_search(html: &str) -> Vec<SearchHit> {
    let doc = Html::parse_document(html);
    let mut hits = Vec::new();
    let rows: Vec<ElementRef> = doc.select(&S_INFOBOX_ROW).collect();
    let scopes: Vec<ElementRef> = if rows.is_empty() { vec![doc.root_element()] } else { rows };
    for row in scopes {
        let mut artists = Vec::new();
        let mut releases = Vec::new();
        for a in row.select(&S_SEARCHPAGE) {
            let href = a.value().attr("href").unwrap_or_default();
            if href.starts_with("/artist/") {
                artists.push((element_text(&a), href.to_string()));
            } else if href.starts_with("/release/") {
                releases.push((element_text(&a), href.to_string()));
            }
        }
        let year = row.select(&S_SMALLGRAY).find_map(|e| jammie_core::time::year_of(&element_text(&e)));
        for (title, href) in releases {
            hits.push(SearchHit {
                url: format!("{BASE}{href}"),
                title,
                artists: artists.iter().map(|(n, _)| n.clone()).collect(),
                year,
            });
        }
        // Artist links double as hits for artist searches.
        for (name, href) in artists {
            let url = format!("{BASE}{href}");
            if !hits.iter().any(|h| h.url == url) {
                hits.push(SearchHit { url, title: name.clone(), artists: vec![name], year: None });
            }
        }
    }
    hits
}

fn best_release_hit(artist: &str, album: &str, year: Option<i32>, hits: &[SearchHit]) -> Option<SearchHit> {
    let mut best: Option<(f64, &SearchHit)> = None;
    for h in hits.iter().filter(|h| h.url.contains("/release/")) {
        let ts = text::title_similarity(album, &h.title);
        let as_ = h.artists.iter().map(|a| text::artist_similarity(artist, a)).fold(0.0, f64::max);
        if ts < 0.85 || as_ < 0.8 {
            continue;
        }
        let ys = match (year, h.year) {
            (Some(a), Some(b)) if a == b => 0.05,
            (Some(a), Some(b)) if (a - b).abs() > 2 => -0.05,
            _ => 0.0,
        };
        // Prefer proper albums over comps/unauthorized/bootlegs.
        let kind = if h.url.contains("/release/album/") || h.url.contains("/release/ep/") { 0.02 } else { 0.0 };
        let score = ts * 0.6 + as_ * 0.4 + ys + kind;
        if best.is_none_or(|(s, _)| score > s) {
            best = Some((score, h));
        }
    }
    best.map(|(_, h)| h.clone())
}

pub fn parse_release(html: &str, url: &str) -> Result<RymRelease> {
    let doc = Html::parse_document(html);
    let title = doc
        .select(&S_ALBUM_TITLE)
        .next()
        .map(|e| {
            // First text node only (the element also contains the "By Artist" span).
            e.children()
                .filter_map(|c| c.value().as_text().map(|t| t.to_string()))
                .collect::<String>()
        })
        .map(|t| text::collapse_whitespace(&t))
        .filter(|t| !t.is_empty())
        .or_else(|| {
            doc.select(&S_TITLE).next().and_then(|t| element_text(&t).split(" by ").next().map(|s| s.trim().to_string()))
        })
        .unwrap_or_default();
    let artist = doc.select(&S_ARTIST_LINK).next().map(|e| element_text(&e)).unwrap_or_default();
    let mut year = None;
    let mut release_type = None;
    for row in doc.select(&S_INFO_ROW) {
        let Some(th) = row.select(&S_TH).next() else { continue };
        let Some(td) = row.select(&S_TD).next() else { continue };
        match element_text(&th).as_str() {
            "Released" | "Recorded" if year.is_none() => year = jammie_core::time::year_of(&element_text(&td)),
            "Type" => release_type = Some(element_text(&td)).filter(|s| !s.is_empty()),
            _ => {}
        }
    }
    let collect = |s: &Selector| {
        let mut v: Vec<String> = doc.select(s).map(|e| element_text(&e)).filter(|g| !g.is_empty()).collect();
        v.dedup();
        v
    };
    let primary_genres = collect(&S_PRI_GENRES);
    let secondary_genres = collect(&S_SEC_GENRES);
    let descriptors = doc
        .select(&S_DESCRIPTORS)
        .next()
        .map(|e| element_text(&e).split(',').map(|d| d.trim().to_string()).filter(|d| !d.is_empty()).collect())
        .unwrap_or_default();
    let rating = doc.select(&S_AVG_RATING).next().and_then(|e| element_text(&e).parse::<f32>().ok());
    let ratings_count = doc
        .select(&S_NUM_RATINGS)
        .next()
        .and_then(|e| element_text(&e).chars().filter(|c| c.is_ascii_digit()).collect::<String>().parse::<i64>().ok());
    if title.is_empty() && primary_genres.is_empty() {
        return Err(Error::upstream("rym", "unexpected page layout (no title or genres found)"));
    }
    Ok(RymRelease {
        url: url.to_string(),
        title,
        artist,
        year,
        release_type,
        primary_genres,
        secondary_genres,
        descriptors,
        rating,
        ratings_count,
    })
}

pub fn parse_artist(html: &str, url: &str, fallback_name: &str) -> RymArtist {
    let doc = Html::parse_document(html);
    let mut genres: Vec<String> = doc.select(&S_ARTIST_GENRES).map(|e| element_text(&e)).filter(|g| !g.is_empty()).collect();
    genres.dedup();
    let name = doc.select(&S_ARTIST_NAME).next().map(|e| element_text(&e)).filter(|n| !n.is_empty()).unwrap_or_else(|| fallback_name.to_string());
    RymArtist { url: url.to_string(), name, genres }
}

/// Only allow fetching RYM URLs (the caller may pass user-provided links).
fn normalize_url(url: &str) -> Result<String> {
    let u = url::Url::parse(url.trim()).map_err(|_| Error::invalid("not a valid URL"))?;
    match u.host_str() {
        Some("rateyourmusic.com") | Some("www.rateyourmusic.com") => Ok(format!("{BASE}{}", u.path())),
        _ => Err(Error::invalid("not a rateyourmusic.com URL")),
    }
}

#[derive(Clone)]
pub struct Rym {
    client: reqwest::Client,
    cache: ProviderCache,
    cookie: Option<String>,
}

impl Rym {
    /// `cookie`: raw `Cookie` header value from a logged-in browser session (optional; helps
    /// with Cloudflare). `min_interval` is clamped to ≥ 10 s and applies process-wide.
    pub fn new(client: reqwest::Client, cache: ProviderCache, cookie: Option<String>, min_interval: Duration) -> Self {
        THROTTLE.set_interval(min_interval.max(MIN_INTERVAL));
        Self { client, cache, cookie: cookie.filter(|c| !c.trim().is_empty()) }
    }

    async fn fetch(&self, url: &str) -> Result<String> {
        THROTTLE.wait().await;
        let mut req = self
            .client
            .get(url)
            .header("User-Agent", BROWSER_UA)
            .header("Accept", "text/html,application/xhtml+xml")
            .header("Accept-Language", "en-US,en;q=0.8");
        if let Some(c) = &self.cookie {
            req = req.header("Cookie", c);
        }
        let resp = req.send().await?;
        let status = resp.status().as_u16();
        let body = resp.text().await?;
        if is_challenge(status, &body) {
            THROTTLE.back_off(Duration::from_secs(15 * 60)).await;
            return Err(Error::upstream(
                "rym",
                "rym blocked: Cloudflare challenge page returned. Set a RateYourMusic session cookie (from a logged-in browser) or disable RYM lookups.",
            ));
        }
        if status == 429 || is_block_page(&body) {
            THROTTLE.back_off(Duration::from_secs(60 * 60)).await;
            return Err(Error::RateLimited("rym".into()));
        }
        if status == 404 {
            return Err(Error::not_found(format!("rym page {url}")));
        }
        if !(200..300).contains(&status) {
            return Err(Error::upstream("rym", format!("HTTP {status}")));
        }
        Ok(body)
    }

    async fn search(&self, term: &str, kind: &str) -> Result<Vec<SearchHit>> {
        let mut u = url::Url::parse(&format!("{BASE}/search")).expect("static url");
        u.query_pairs_mut().append_pair("searchterm", term).append_pair("searchtype", kind);
        let body = self.fetch(u.as_str()).await?;
        Ok(parse_search(&body))
    }

    /// Find an album and return its genres. `Ok(None)` when RYM has no plausible match.
    pub async fn find_album(&self, artist: &str, album: &str, year: Option<i32>) -> Result<Option<RymRelease>> {
        let album_c = text::clean_title(album);
        let key = format!("rym:find-album:{}|{}", text::match_key(artist), text::match_key(&album_c));
        if let Some(cached) = self.cache.get::<Option<RymRelease>>(&key).await {
            return Ok(cached);
        }
        let hits = self.search(&format!("{artist} {album_c}"), "l").await?;
        let found = match best_release_hit(artist, &album_c, year, &hits) {
            Some(hit) => Some(self.release_by_url(&hit.url).await?),
            None => None,
        };
        let ttl = if found.is_some() { None } else { Some(NEGATIVE_TTL) };
        self.cache.put(&key, &found, ttl).await;
        Ok(found)
    }

    /// Fetch a release page directly (e.g. a URL the user pasted).
    pub async fn release_by_url(&self, url: &str) -> Result<RymRelease> {
        let url = normalize_url(url)?;
        let key = format!("rym:release:{url}");
        if let Some(r) = self.cache.get::<RymRelease>(&key).await {
            return Ok(r);
        }
        let body = self.fetch(&url).await?;
        let r = parse_release(&body, &url)?;
        self.cache.put(&key, &r, None).await;
        Ok(r)
    }

    pub async fn find_artist(&self, name: &str) -> Result<Option<RymArtist>> {
        let key = format!("rym:find-artist:{}", text::match_key(name));
        if let Some(cached) = self.cache.get::<Option<RymArtist>>(&key).await {
            return Ok(cached);
        }
        let hits = self.search(name, "a").await?;
        let best = hits
            .iter()
            .filter(|h| h.url.contains("/artist/"))
            .map(|h| (text::artist_similarity(name, &h.title), h))
            .filter(|(s, _)| *s >= 0.9)
            .max_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal))
            .map(|(_, h)| h.clone());
        let found = match best {
            Some(h) => {
                let body = self.fetch(&h.url).await?;
                Some(parse_artist(&body, &h.url, &h.title))
            }
            None => None,
        };
        let ttl = if found.is_some() { None } else { Some(NEGATIVE_TTL) };
        self.cache.put(&key, &found, ttl).await;
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_cloudflare() {
        let html = include_str!("../tests/fixtures/rym_cloudflare.html");
        assert!(is_challenge(403, html));
        assert!(!is_challenge(200, include_str!("../tests/fixtures/rym_release.html")));
    }

    #[test]
    fn parses_release_page() {
        let r = parse_release(include_str!("../tests/fixtures/rym_release.html"), "https://rateyourmusic.com/release/album/my-bloody-valentine/loveless/").unwrap();
        assert_eq!(r.title, "Loveless");
        assert_eq!(r.artist, "My Bloody Valentine");
        assert_eq!(r.year, Some(1991));
        assert_eq!(r.release_type.as_deref(), Some("Album"));
        assert_eq!(r.primary_genres, vec!["Shoegaze", "Noise Pop"]);
        assert_eq!(r.secondary_genres, vec!["Dream Pop", "Neo-Psychedelia"]);
        assert_eq!(r.descriptors[0], "ethereal");
        assert_eq!(r.rating, Some(4.24));
        assert_eq!(r.ratings_count, Some(72_315));
    }

    #[test]
    fn rejects_unknown_layout() {
        assert!(parse_release("<html><body>nothing</body></html>", "u").is_err());
    }

    #[test]
    fn search_picks_right_release() {
        let hits = parse_search(include_str!("../tests/fixtures/rym_search.html"));
        assert_eq!(hits.iter().filter(|h| h.url.contains("/release/")).count(), 3);
        let best = best_release_hit("My Bloody Valentine", "Loveless", Some(1991), &hits).unwrap();
        assert_eq!(best.url, "https://rateyourmusic.com/release/album/my-bloody-valentine/loveless/");
        assert!(best_release_hit("Slowdive", "Souvlaki", None, &hits).is_none());
    }

    #[test]
    fn artist_search_and_page() {
        let hits = parse_search(include_str!("../tests/fixtures/rym_artist_search.html"));
        assert!(hits.iter().any(|h| h.url.ends_with("/artist/sigur-ros") && h.title == "Sigur Rós"));
        let a = parse_artist(include_str!("../tests/fixtures/rym_artist.html"), "https://rateyourmusic.com/artist/sigur-ros", "x");
        assert_eq!(a.name, "Sigur Rós");
        assert_eq!(a.genres, vec!["Post-Rock", "Ambient Pop", "Dream Pop"]);
    }

    #[test]
    fn only_rym_urls() {
        assert!(normalize_url("https://evil.example/release/x").is_err());
        assert_eq!(
            normalize_url("https://rateyourmusic.com/release/album/a/b/?x=1").unwrap(),
            "https://rateyourmusic.com/release/album/a/b/"
        );
    }
}
