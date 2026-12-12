//! Storing artwork in the bucket (content addressed) and attaching it to albums/artists.

use jammie_core::{Error, Result, ids, time};
use rusqlite::{Connection, params};

use crate::state::AppState;
use crate::storage::Storage;

#[derive(Debug, Clone)]
pub struct StoredArt {
    /// sha256 of the original bytes; served at `/api/v1/media/art/{hash}`.
    pub hash: String,
    pub color: Option<String>,
    pub width: u32,
    pub height: u32,
}

/// Largest artwork we accept.
pub const MAX_ART_BYTES: usize = 40 * 1024 * 1024;

/// Validate and store an image (idempotent: identical bytes → same hash, stored once).
pub async fn store(s: &AppState, bytes: Vec<u8>) -> Result<StoredArt> {
    if bytes.len() > MAX_ART_BYTES {
        return Err(Error::invalid("image is too large"));
    }
    let (art, bytes) = tokio::task::spawn_blocking(move || jammie_media::artwork::process(&bytes).map(|a| (a, bytes)))
        .await
        .map_err(|e| Error::other(e.to_string()))??;
    if art.width < 32 || art.height < 32 {
        return Err(Error::invalid("image is too small to be cover art"));
    }
    let hash = ids::sha256_hex(&bytes);
    let key = Storage::art_key(&hash);
    if !s.storage.exists(&key).await? {
        s.storage.put_bytes(&key, bytes.into()).await?;
    }
    Ok(StoredArt { hash, color: art.color, width: art.width, height: art.height })
}

/// Download an image URL (bounded) and store it.
pub async fn store_url(s: &AppState, url: &str) -> Result<StoredArt> {
    let parsed = url::Url::parse(url).map_err(|_| Error::invalid("invalid image URL"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(Error::invalid("only http(s) image URLs are supported"));
    }
    let resp = s.http.get(url).send().await?;
    if !resp.status().is_success() {
        return Err(Error::upstream("artwork", format!("HTTP {}", resp.status())));
    }
    if resp.content_length().is_some_and(|n| n as usize > MAX_ART_BYTES) {
        return Err(Error::invalid("image is too large"));
    }
    let bytes = resp.bytes().await?;
    store(s, bytes.to_vec()).await
}

/// Set an album's cover (and colour) unless the user overrode it (`force` ignores that).
pub fn set_album_cover(c: &Connection, album_id: &str, art: &StoredArt, origin: &str, force: bool) -> Result<bool> {
    if !force && crate::library::overridden(c, "album", album_id)?.contains("cover") {
        return Ok(false);
    }
    let n = c.execute(
        "UPDATE albums SET cover_hash = ?1, cover_color = ?2, updated_at = ?3 WHERE id = ?4",
        params![art.hash, art.color, time::now_ms(), album_id],
    )?;
    crate::library::set_provenance(c, "albums", album_id, &["cover"], origin)?;
    Ok(n > 0)
}

/// Set an artist image unless overridden.
pub fn set_artist_image(c: &Connection, artist_id: &str, art: &StoredArt, origin: &str, force: bool) -> Result<bool> {
    if !force && crate::library::overridden(c, "artist", artist_id)?.contains("image") {
        return Ok(false);
    }
    let n = c.execute(
        "UPDATE artists SET image_hash = ?1, updated_at = ?2 WHERE id = ?3",
        params![art.hash, time::now_ms(), artist_id],
    )?;
    crate::library::set_provenance(c, "artists", artist_id, &["image"], origin)?;
    Ok(n > 0)
}
