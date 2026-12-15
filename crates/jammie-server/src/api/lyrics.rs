//! Lyrics for a library track or an online song: synced (LRC, word timings when the source
//! has them) from the file's tags or LRCLIB, else plain text. Japanese lines come romanized.

use axum::Json;
use axum::extract::{Query, State};
use jammie_api::*;
use jammie_core::Error;
use rusqlite::OptionalExtension;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::api::rd;
use crate::auth::AuthDevice;
use crate::error::ApiResult;
use crate::state::AppState;

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(lyrics))
}

#[utoipa::path(get, path = "/lyrics", tag = "library", params(LyricsQuery), responses((status = 200, body = Lyrics)))]
async fn lyrics(State(s): State<AppState>, _d: AuthDevice, Query(q): Query<LyricsQuery>) -> ApiResult<Lyrics> {
    // What the song is, and lyrics stored in its tags.
    let (title, artist, album, duration_ms, stored) = match q.track_id.clone() {
        Some(id) => {
            let row: Option<(String, String, Option<String>, Option<i64>, Option<String>)> = rd(&s, move |c| {
                Ok(c.query_row(
                    "SELECT t.title, COALESCE((SELECT ar.name FROM track_artists ta JOIN artists ar ON ar.id = ta.artist_id
                                               WHERE ta.track_id = t.id AND ta.role = 'main' ORDER BY ta.position LIMIT 1), t.artist_credit),
                            a.title, t.duration_ms, t.lyrics
                     FROM tracks t JOIN albums a ON a.id = t.album_id WHERE t.id = ?1",
                    [id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )
                .optional()?)
            })
            .await?;
            row.ok_or_else(|| Error::not_found("track"))?
        }
        None => (
            q.title.clone().ok_or_else(|| Error::invalid("track_id or title is required"))?,
            q.artist.clone().unwrap_or_default(),
            q.album.clone(),
            q.duration_ms,
            None,
        ),
    };
    let stored = stored.filter(|l| !l.trim().is_empty());

    // Synced lyrics in the tags win; then LRCLIB; then plain lyrics from the tags.
    if let Some(text) = &stored
        && let lines = parse_lrc(text)
        && !lines.is_empty()
    {
        return Ok(Json(finish(Lyrics { synced: true, instrumental: false, lines, source: "Tags".into() })));
    }
    let lrclib = s.integrations.get(&s.settings).meta.lrclib.clone();
    let found = lrclib.find(&title, &artist, album.as_deref(), duration_ms).await.ok().flatten();
    if let Some(r) = &found {
        if let Some(lines) = r.synced_lyrics.as_deref().map(parse_lrc).filter(|l| !l.is_empty()) {
            return Ok(Json(finish(Lyrics { synced: true, instrumental: false, lines, source: "LRCLIB".into() })));
        }
        if stored.is_none()
            && let Some(plain) = r.plain_lyrics.as_deref().filter(|p| !p.trim().is_empty())
        {
            return Ok(Json(finish(Lyrics { synced: false, instrumental: false, lines: plain_lines(plain), source: "LRCLIB".into() })));
        }
    }
    if let Some(plain) = &stored {
        return Ok(Json(finish(Lyrics { synced: false, instrumental: false, lines: plain_lines(plain), source: "Tags".into() })));
    }
    let instrumental = found.as_ref().is_some_and(|r| r.instrumental);
    Ok(Json(Lyrics { synced: false, instrumental, lines: vec![], source: if instrumental { "LRCLIB".into() } else { String::new() } }))
}

fn plain_lines(text: &str) -> Vec<LyricLine> {
    text.lines().map(|l| LyricLine { time_ms: None, text: l.trim().to_string(), romaji: None, words: vec![] }).collect()
}

/// `mm:ss.xx` (or `mm:ss`, `mm:ss:xx`) → ms.
fn parse_time(t: &str) -> Option<i64> {
    let (m, rest) = t.split_once(':')?;
    let m: i64 = m.trim().parse().ok()?;
    let (sec, frac) = match rest.find(['.', ':']) {
        Some(i) => (&rest[..i], &rest[i + 1..]),
        None => (rest, ""),
    };
    let sec: i64 = sec.trim().parse().ok()?;
    let frac_ms = if frac.is_empty() {
        0
    } else {
        let digits: String = frac.chars().take(3).collect();
        let v: i64 = digits.parse().ok()?;
        match digits.len() {
            1 => v * 100,
            2 => v * 10,
            _ => v,
        }
    };
    Some(m * 60_000 + sec * 1000 + frac_ms)
}

/// Parse LRC: `[mm:ss.xx]line`, several stamps per line allowed, `<mm:ss.xx>` word timings
/// (enhanced LRC). Metadata tags (`[ar:…]`) are skipped. Empty if the text has no timings.
pub fn parse_lrc(text: &str) -> Vec<LyricLine> {
    let mut out: Vec<LyricLine> = Vec::new();
    for raw in text.lines() {
        let mut rest = raw.trim();
        let mut stamps = Vec::new();
        while let Some(stripped) = rest.strip_prefix('[') {
            let Some(end) = stripped.find(']') else { break };
            match parse_time(&stripped[..end]) {
                Some(t) => stamps.push(t),
                None if stamps.is_empty() => {
                    // A metadata tag line.
                    rest = "";
                    break;
                }
                None => break,
            }
            rest = stripped[end + 1..].trim_start();
        }
        if stamps.is_empty() {
            continue;
        }
        // Word timings.
        let mut words = Vec::new();
        let mut plain = String::new();
        if rest.contains('<') {
            let mut s = rest;
            let mut cur: Option<i64> = None;
            loop {
                match s.find('<') {
                    Some(i) => {
                        let chunk = &s[..i];
                        if let Some(t) = cur
                            && !chunk.is_empty()
                        {
                            words.push(LyricWord { time_ms: t, text: chunk.to_string() });
                        }
                        plain.push_str(chunk);
                        let Some(j) = s[i..].find('>') else {
                            plain.push_str(&s[i..]);
                            break;
                        };
                        cur = parse_time(&s[i + 1..i + j]);
                        s = &s[i + j + 1..];
                    }
                    None => {
                        if let Some(t) = cur
                            && !s.is_empty()
                        {
                            words.push(LyricWord { time_ms: t, text: s.to_string() });
                        }
                        plain.push_str(s);
                        break;
                    }
                }
            }
        } else {
            plain = rest.to_string();
        }
        let text = plain.trim().to_string();
        for t in stamps {
            out.push(LyricLine { time_ms: Some(t), text: text.clone(), romaji: None, words: words.clone() });
        }
    }
    out.sort_by_key(|l| l.time_ms.unwrap_or(0));
    out
}

/// Romanize Japanese lyrics. Kanji alone could be Chinese, so only songs with kana count.
fn finish(mut l: Lyrics) -> Lyrics {
    let japanese = l.lines.iter().any(|x| kakasi::is_japanese(&x.text) == kakasi::IsJapanese::True);
    if japanese {
        for line in &mut l.lines {
            if kakasi::is_japanese(&line.text) != kakasi::IsJapanese::False {
                let r = kakasi::convert(&line.text).romaji;
                let r = r.split_whitespace().collect::<Vec<_>>().join(" ");
                if !r.is_empty() && r != line.text {
                    line.romaji = Some(r);
                }
            }
        }
    }
    l
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lrc_lines_words_and_tags() {
        let l = parse_lrc("[ar:Someone]\n[00:12.34]Hello there\n[01:02.5][01:30.00]Again\n[00:20.00]<00:20.00>Word <00:20.50>by <00:21.00>word\n[00:25.00]");
        assert_eq!(l.len(), 5);
        assert_eq!(l[0].time_ms, Some(12_340));
        assert_eq!(l[0].text, "Hello there");
        assert_eq!(l[1].text, "Word by word");
        assert_eq!(l[1].words.len(), 3);
        assert_eq!(l[1].words[1].time_ms, 20_500);
        assert_eq!(l[2].text, "");
        assert_eq!(l[3].time_ms, Some(62_500));
        assert_eq!(l[4].time_ms, Some(90_000));
        assert!(parse_lrc("just plain\nlyrics").is_empty());
    }

    #[test]
    fn romanizes_japanese_only() {
        let l = finish(Lyrics { synced: false, instrumental: false, lines: plain_lines("突然のキスや\nhello"), source: String::new() });
        assert!(l.lines[0].romaji.as_deref().is_some_and(|r| r.contains("kisu")), "{:?}", l.lines[0].romaji);
        assert_eq!(l.lines[1].romaji, None);
        let zh = finish(Lyrics { synced: false, instrumental: false, lines: plain_lines("我爱你"), source: String::new() });
        assert_eq!(zh.lines[0].romaji, None);
    }
}
