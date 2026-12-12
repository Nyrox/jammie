//! Streamed album downloads: `Artist - Album (Year).zip` with `NN Title.ext` entries (library
//! tags written into temporary copies) and `cover.jpg`. Entries are stored (audio doesn't
//! compress); the archive is produced on a blocking thread and forwarded through a bounded
//! channel, so memory stays flat and a disconnecting client stops the work.

use std::collections::{HashSet, VecDeque};
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use axum::body::Body;
use bytes::{Bytes, BytesMut};
use jammie_core::{Error, Result, time};
use tokio::sync::mpsc;
use zip::ZipWriter;
use zip::write::{SimpleFileOptions, StreamWriter};

use super::export::{self, ExportAlbum, ExportTrack};
use crate::state::AppState;
use crate::util::safe_component;

const CHUNK: usize = 256 * 1024;

/// `std::io::Write` end of the response body.
struct ChannelWriter {
    tx: mpsc::Sender<io::Result<Bytes>>,
    buf: BytesMut,
    /// Set on failure: the writer may then be dropped anywhere (its `Drop` tries to finalise the
    /// archive) without ever blocking an async thread.
    abort: Arc<AtomicBool>,
}

impl ChannelWriter {
    fn push(&mut self) -> io::Result<()> {
        if self.abort.load(Ordering::SeqCst) {
            return Err(io::Error::new(io::ErrorKind::BrokenPipe, "aborted"));
        }
        if self.buf.is_empty() {
            return Ok(());
        }
        let chunk = self.buf.split().freeze();
        self.tx.blocking_send(Ok(chunk)).map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "client disconnected"))
    }
}

impl Write for ChannelWriter {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        self.buf.extend_from_slice(b);
        if self.buf.len() >= CHUNK {
            self.push()?;
        }
        Ok(b.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        self.push()
    }
}

type Zw = Arc<Mutex<Option<ZipWriter<StreamWriter<ChannelWriter>>>>>;

/// Run a closure on the zip writer in a blocking thread.
async fn with_zip<T: Send + 'static>(zw: &Zw, f: impl FnOnce(&mut ZipWriter<StreamWriter<ChannelWriter>>) -> io::Result<T> + Send + 'static) -> Result<T> {
    let zw = zw.clone();
    tokio::task::spawn_blocking(move || {
        let mut g = zw.lock().map_err(|_| io::Error::other("zip writer poisoned"))?;
        let w = g.as_mut().ok_or_else(|| io::Error::other("zip already finished"))?;
        f(w)
    })
    .await
    .map_err(|e| Error::other(e.to_string()))?
    .map_err(Error::from)
}

fn zip_err(e: zip::result::ZipError) -> io::Error {
    match e {
        zip::result::ZipError::Io(e) => e,
        e => io::Error::other(e.to_string()),
    }
}

/// Current time as a DOS timestamp (UTC; zip has no time zone).
fn dos_now() -> zip::DateTime {
    let secs = time::now_ms() / 1000;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // Civil-from-days (Howard Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    zip::DateTime::from_date_and_time(y as u16, m as u8, d as u8, (rem / 3600) as u8, (rem % 3600 / 60) as u8, (rem % 60) as u8)
        .unwrap_or_default()
}

fn options(size: u64) -> SimpleFileOptions {
    SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Stored)
        .large_file(size >= u32::MAX as u64)
        .unix_permissions(0o644)
        .last_modified_time(dos_now())
}

/// RFC 6266 `Content-Disposition` with an ASCII fallback and RFC 5987 `filename*`.
pub fn content_disposition(name: &str) -> String {
    let ascii: String = name
        .chars()
        .map(|c| if c.is_ascii() && !c.is_ascii_control() && c != '"' && c != '\\' && c != '%' { c } else { '_' })
        .collect();
    let mut enc = String::new();
    for b in name.as_bytes() {
        let c = *b as char;
        if c.is_ascii_alphanumeric() || "!#$&+-.^_`|~".contains(c) {
            enc.push(c);
        } else {
            enc.push_str(&format!("%{b:02X}"));
        }
    }
    format!("attachment; filename=\"{ascii}\"; filename*=UTF-8''{enc}")
}

/// Unique entry names (`Title.flac`, `Title (2).flac`, …).
fn unique(name: String, used: &mut HashSet<String>) -> String {
    if used.insert(name.to_lowercase()) {
        return name;
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) => (s.to_string(), format!(".{e}")),
        None => (name.clone(), String::new()),
    };
    for i in 2.. {
        let n = format!("{stem} ({i}){ext}");
        if used.insert(n.to_lowercase()) {
            return n;
        }
    }
    unreachable!()
}

/// A tagged temporary copy ready to be added.
struct Prepared {
    entry: String,
    path: PathBuf,
    size: u64,
}

async fn prepare(s: AppState, dir: PathBuf, i: usize, t: ExportTrack, entry: String, cover: Option<jammie_media::Picture>) -> Result<Prepared> {
    let dest = dir.join(format!("{i:04}.{}", t.ext));
    let size = export::materialise(&s, &t, &dest, true, cover.as_ref()).await?;
    Ok(Prepared { entry, path: dest, size })
}

/// Build the zip response body for an album. Returns (download file name, body).
pub async fn album_zip(s: &AppState, album_id: &str) -> Result<(String, Body)> {
    let id = album_id.to_string();
    let album: ExportAlbum = s.db.read(move |c| export::load_album(c, &id)).await?;
    if album.tracks.is_empty() {
        return Err(Error::not_found("downloadable files for this album (stream-only tracks cannot be zipped)"));
    }
    let base = match album.year {
        Some(y) => format!("{} - {} ({y})", album.artist_credit, album.title),
        None => format!("{} - {}", album.artist_credit, album.title),
    };
    let file_name = format!("{}.zip", safe_component(&base));
    let (tx, mut rx) = mpsc::channel::<io::Result<Bytes>>(8);
    let state = s.clone();
    tokio::spawn(async move {
        let err_tx = tx.clone();
        if let Err(e) = write_zip(&state, &album, tx).await {
            tracing::warn!(album = %album.id, error = %e, "album zip aborted");
            let _ = err_tx.send(Err(io::Error::other(e.to_string()))).await;
        }
    });
    let stream = async_stream::stream! {
        while let Some(item) = rx.recv().await {
            yield item;
        }
    };
    Ok((file_name, Body::from_stream(stream)))
}

async fn write_zip(s: &AppState, album: &ExportAlbum, tx: mpsc::Sender<io::Result<Bytes>>) -> Result<()> {
    let tmp = s.cache.temp_dir()?;
    let res = write_entries(s, album, &tx, &tmp).await;
    let _ = tokio::fs::remove_dir_all(&tmp).await;
    res
}

async fn write_entries(s: &AppState, album: &ExportAlbum, tx: &mpsc::Sender<io::Result<Bytes>>, tmp: &std::path::Path) -> Result<()> {
    let abort = Arc::new(AtomicBool::new(false));
    let writer = ChannelWriter { tx: tx.clone(), buf: BytesMut::with_capacity(CHUNK), abort: abort.clone() };
    let zw: Zw = Arc::new(Mutex::new(Some(ZipWriter::new_stream(writer))));
    let res = write_all_entries(s, album, tx, tmp, &zw).await;
    if res.is_err() {
        abort.store(true, Ordering::SeqCst);
    }
    res
}

async fn write_all_entries(s: &AppState, album: &ExportAlbum, tx: &mpsc::Sender<io::Result<Bytes>>, tmp: &std::path::Path, zw: &Zw) -> Result<()> {
    let zw = zw.clone();
    let mut used = HashSet::new();

    let cover = match &album.cover_hash {
        Some(h) => export::cover_bytes(s, h).await,
        None => None,
    };
    if let Some((bytes, ext, _)) = &cover {
        let name = unique(format!("cover.{ext}"), &mut used);
        let data = bytes.clone();
        with_zip(&zw, move |w| {
            w.start_file(name, options(data.len() as u64)).map_err(zip_err)?;
            w.write_all(&data)
        })
        .await?;
    }
    let pic = cover.as_ref().map(|(b, _, mime)| export::front_picture(b, mime));

    let entries: Vec<(usize, ExportTrack, String)> =
        album.tracks.iter().enumerate().map(|(i, t)| (i, t.clone(), unique(album.file_name(t), &mut used))).collect();
    // Prepare the next track (fetch from the bucket + tag) while the current one streams out.
    let mut pending = entries.into_iter();
    let mut queue: VecDeque<tokio::task::JoinHandle<Result<Prepared>>> = VecDeque::new();
    let spawn_next = |pending: &mut std::vec::IntoIter<(usize, ExportTrack, String)>, queue: &mut VecDeque<_>| {
        if let Some((i, t, entry)) = pending.next() {
            queue.push_back(tokio::spawn(prepare(s.clone(), tmp.to_path_buf(), i, t, entry, pic.clone())));
        }
    };
    spawn_next(&mut pending, &mut queue);
    spawn_next(&mut pending, &mut queue);
    while let Some(handle) = queue.pop_front() {
        if tx.is_closed() {
            for h in queue {
                h.abort();
            }
            return Err(Error::Cancelled);
        }
        let p = match handle.await {
            Ok(Ok(p)) => p,
            Ok(Err(e)) => {
                for h in queue {
                    h.abort();
                }
                return Err(e);
            }
            Err(e) => return Err(Error::other(e.to_string())),
        };
        spawn_next(&mut pending, &mut queue);
        let path = p.path.clone();
        with_zip(&zw, move |w| {
            w.start_file(p.entry, options(p.size)).map_err(zip_err)?;
            let mut f = std::fs::File::open(&p.path)?;
            io::copy(&mut f, w)?;
            Ok(())
        })
        .await?;
        let _ = tokio::fs::remove_file(&path).await;
    }

    let zw2 = zw.clone();
    tokio::task::spawn_blocking(move || -> io::Result<()> {
        let w = zw2.lock().map_err(|_| io::Error::other("zip writer poisoned"))?.take().ok_or_else(|| io::Error::other("zip already finished"))?;
        let mut inner = w.finish().map_err(zip_err)?.into_inner();
        inner.flush()
    })
    .await
    .map_err(|e| Error::other(e.to_string()))??;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disposition() {
        let d = content_disposition("Кино - Группа крови (1988).zip");
        assert!(d.starts_with("attachment; filename=\""));
        assert!(d.contains("filename*=UTF-8''%D0%9A%D0%B8%D0%BD%D0%BE%20-%20"));
        assert!(d.contains("%281988%29.zip"));
        let d = content_disposition("a\"b*c.zip");
        assert!(d.contains("filename=\"a_b*c.zip\""));
        assert!(d.contains("UTF-8''a%22b%2Ac.zip"));
    }

    #[test]
    fn unique_names() {
        let mut u = HashSet::new();
        assert_eq!(unique("01 Intro.flac".into(), &mut u), "01 Intro.flac");
        assert_eq!(unique("01 intro.flac".into(), &mut u), "01 intro (2).flac");
    }

    #[test]
    fn dos_time_is_valid() {
        let t = dos_now();
        assert!(t.year() >= 2024);
    }
}
