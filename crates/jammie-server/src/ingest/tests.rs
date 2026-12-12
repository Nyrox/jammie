//! End-to-end ingest tests with real ffmpeg-generated audio, the filesystem storage backend and
//! a full `AppState` in a temp dir. Skipped (with a message) when ffmpeg/ffprobe are missing.

use std::io::Read;
use std::path::Path;
use std::process::Command;

use jammie_api::{ExportRequest, FolderImportRequest};
use jammie_core::config::{BackupConfig, Config, StorageConfig, WorkerConfig};
use tokio_util::sync::CancellationToken;

use super::file::{Hints, ImportReport, ImportSession};
use crate::jobs::JobCtx;
use crate::state::AppState;

fn have_ffmpeg() -> bool {
    let ok = |b: &str| Command::new(b).arg("-version").output().is_ok_and(|o| o.status.success());
    let have = ok("ffmpeg") && ok("ffprobe");
    if !have {
        eprintln!("ffmpeg/ffprobe not found: skipping ingest end-to-end test");
    }
    have
}

fn config(root: &Path) -> Config {
    Config {
        listen: "127.0.0.1:0".into(),
        public_url: None,
        data_dir: root.join("data"),
        cache_dir: root.join("cache"),
        cache_max_bytes: 1 << 30,
        storage: StorageConfig::Filesystem { root: root.join("media") },
        owner_username: None,
        owner_password: None,
        ffmpeg: "ffmpeg".into(),
        ffprobe: "ffprobe".into(),
        ytdlp: "jammie-test-no-ytdlp".into(),
        ytdlp_auto_update: false,
        web_dir: None,
        secure_cookies: false,
        http_contact: None,
        import_roots: vec![root.join("music")],
        backup: BackupConfig { interval_hours: 0, keep: 1, restore_on_empty: false },
        workers: WorkerConfig { downloads: 1, analysis: 2, general: 1 },
        log_json: false,
    }
}

async fn state(root: &Path) -> AppState {
    std::fs::create_dir_all(root.join("music")).unwrap();
    crate::app::build_state(config(root)).await.expect("state")
}

/// A sine tone with metadata. `fmt_args` select the codec/container.
fn tone(dest: &Path, freq: u32, meta: &[(&str, &str)], fmt_args: &[&str]) -> bool {
    std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
    let mut c = Command::new("ffmpeg");
    c.args(["-v", "error", "-nostdin", "-y", "-f", "lavfi", "-i"]).arg(format!("sine=frequency={freq}:duration=6"));
    for (k, v) in meta {
        c.arg("-metadata").arg(format!("{k}={v}"));
    }
    c.args(fmt_args).arg(dest);
    c.status().is_ok_and(|s| s.success())
}

fn image(dest: &Path) -> bool {
    Command::new("ffmpeg")
        .args(["-v", "error", "-nostdin", "-y", "-f", "lavfi", "-i", "color=c=0x3366cc:s=96x96", "-frames:v", "1"])
        .arg(dest)
        .status()
        .is_ok_and(|s| s.success())
}

fn ctx(s: &AppState, kind: &str, payload: impl serde::Serialize) -> JobCtx {
    JobCtx {
        id: jammie_core::ids::new_id(),
        kind: kind.into(),
        payload: serde_json::to_value(payload).unwrap(),
        state: s.clone(),
        cancel: CancellationToken::new(),
        attempt: 1,
    }
}

async fn q_i64(s: &AppState, sql: &'static str) -> i64 {
    s.db.read(move |c| Ok(c.query_row(sql, [], |r| r.get(0))?)).await.unwrap()
}

#[tokio::test]
async fn folder_import_zip_and_export() {
    if !have_ffmpeg() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let s = state(root).await;
    let album_dir = root.join("music").join("Кино").join("Группа крови (1988)");
    let flac = ["-c:a", "flac"];
    assert!(tone(
        &album_dir.join("01 - Группа крови.flac"),
        440,
        &[("title", "Группа крови"), ("artist", "Кино"), ("album", "Группа крови"), ("track", "1"), ("date", "1988"), ("genre", "Post-Punk")],
        &flac
    ));
    // No tags at all: title, number, album, year and artist come from the path.
    assert!(tone(&album_dir.join("02 - Закрой за мной дверь.flac"), 660, &[], &flac));
    assert!(image(&album_dir.join("cover.png")));
    assert!(tone(
        &root.join("music").join("YOASOBI").join("THE BOOK").join("01 夜に駆ける.flac"),
        550,
        &[("title", "夜に駆ける"), ("artist", "YOASOBI"), ("album", "THE BOOK"), ("track", "1")],
        &flac
    ));

    let req = FolderImportRequest { path: root.join("music").to_string_lossy().to_string(), delete_after_import: false };
    let out = super::jobs::job_folder(ctx(&s, super::jobs::KIND_FOLDER, &req)).await.unwrap().unwrap();
    let report: ImportReport = serde_json::from_value(out).unwrap();
    assert_eq!(report.failed, 0, "{:?}", report.errors);
    assert_eq!(report.imported, 3);
    assert_eq!(report.new_albums, 2);

    assert_eq!(q_i64(&s, "SELECT COUNT(*) FROM albums").await, 2);
    assert_eq!(q_i64(&s, "SELECT COUNT(*) FROM artists WHERE name = 'Кино'").await, 1);
    let (album_id, year, cover): (String, Option<i32>, Option<String>) = s
        .db
        .read(|c| Ok(c.query_row("SELECT id, year, cover_hash FROM albums WHERE title = 'Группа крови'", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?))
        .await
        .unwrap();
    assert_eq!(year, Some(1988));
    assert!(cover.is_some(), "folder cover.png should become the album cover");
    let pid = album_id.clone();
    let prov = s.db.read(move |c| crate::library::provenance(c, "albums", &pid)).await.unwrap();
    assert_eq!(prov.get("cover").map(String::as_str), Some("folder"), "file art is not replaceable by CAA");
    let titles: Vec<(i32, String)> = {
        let id = album_id.clone();
        s.db.read(move |c| {
            let mut st = c.prepare("SELECT track_number, title FROM tracks WHERE album_id = ?1 ORDER BY track_number")?;
            Ok(st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<Vec<_>, _>>()?)
        })
        .await
        .unwrap()
    };
    assert_eq!(titles, vec![(1, "Группа крови".to_string()), (2, "Закрой за мной дверь".to_string())]);
    // Analysis and storage.
    assert_eq!(q_i64(&s, "SELECT COUNT(*) FROM sources WHERE fingerprint IS NOT NULL AND loudness_lufs IS NOT NULL AND lossless = 1").await, 3);
    let keys: Vec<String> = s
        .db
        .read(|c| {
            let mut st = c.prepare("SELECT object_key FROM sources")?;
            Ok(st.query_map([], |r| r.get(0))?.collect::<Result<Vec<_>, _>>()?)
        })
        .await
        .unwrap();
    for k in &keys {
        assert!(s.storage.exists(k).await.unwrap(), "{k} uploaded");
        assert!(k.ends_with(".flac"));
    }
    // File genre resolved against the taxonomy.
    let gid = album_id.clone();
    let genres: i64 = s
        .db
        .read(move |c| Ok(c.query_row("SELECT COUNT(*) FROM entity_genres WHERE entity_id = ?1 AND source = 'file'", [gid], |r| r.get(0))?))
        .await
        .unwrap();
    assert_eq!(genres, 1);
    // New albums are queued for enrichment.
    assert!(q_i64(&s, "SELECT COUNT(*) FROM jobs WHERE kind = 'enrich.album'").await >= 1);

    // Re-running is a no-op.
    let out = super::jobs::job_folder(ctx(&s, super::jobs::KIND_FOLDER, &req)).await.unwrap().unwrap();
    let again: ImportReport = serde_json::from_value(out).unwrap();
    assert_eq!((again.imported, again.duplicates), (0, 3));
    assert_eq!(q_i64(&s, "SELECT COUNT(*) FROM sources").await, 3);

    // Zip download.
    let (name, body) = super::zip::album_zip(&s, &album_id).await.unwrap();
    assert_eq!(name, "Кино - Группа крови (1988).zip");
    let bytes = axum::body::to_bytes(body, usize::MAX).await.unwrap();
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes.to_vec())).unwrap();
    let names: Vec<String> = zip.file_names().map(|n| n.unwrap().to_string()).collect();
    assert!(names.contains(&"cover.png".to_string()), "{names:?}");
    assert!(names.contains(&"01 Группа крови.flac".to_string()), "{names:?}");
    assert!(names.contains(&"02 Закрой за мной дверь.flac".to_string()), "{names:?}");
    let mut data = Vec::new();
    zip.by_name("02 Закрой за мной дверь.flac").unwrap().read_to_end(&mut data).unwrap();
    let extracted = root.join("extracted.flac");
    std::fs::write(&extracted, &data).unwrap();
    let tags = jammie_media::read_tags(&extracted).await.unwrap();
    assert_eq!(tags.album.as_deref(), Some("Группа крови"));
    assert_eq!(tags.artist.as_deref(), Some("Кино"));
    assert_eq!(tags.track_number, Some(2));

    // Export with tags.
    let req = ExportRequest { path: "out".into(), album_ids: None, write_tags: true };
    let out = super::export::job_export(ctx(&s, super::export::KIND_EXPORT, &req)).await.unwrap().unwrap();
    assert_eq!(out["tracks"], 3);
    let dir = root.join("data").join("exports").join("out").join("Кино").join("Группа крови (1988)");
    assert!(dir.join("01 Группа крови.flac").is_file());
    assert!(dir.join("02 Закрой за мной дверь.flac").is_file());
    assert!(dir.join("cover.png").is_file());
    assert!(root.join("data").join("exports").join("out").join("YOASOBI").join("THE BOOK").join("01 夜に駆ける.flac").is_file());
    let tags = jammie_media::read_tags(&dir.join("02 Закрой за мной дверь.flac")).await.unwrap();
    assert_eq!(tags.title.as_deref(), Some("Закрой за мной дверь"));

    // Export targets outside the allowed folders are refused.
    let bad = ExportRequest { path: tmp.path().parent().unwrap().to_string_lossy().to_string(), album_ids: None, write_tags: false };
    assert!(super::export::job_export(ctx(&s, super::export::KIND_EXPORT, &bad)).await.is_err());
}

#[tokio::test]
async fn upload_batch_remux_hints_and_delete() {
    if !have_ffmpeg() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let s = state(root).await;

    // Staged upload: a WebM/Opus file (remuxed to .opus) and an MP3 with embedded tags.
    let batch = jammie_core::ids::new_id();
    let staged = super::jobs::staging_dir(&s, &batch);
    let webm_ok = tone(
        &staged.join("Sigur Rós").join("Hoppípolla.webm"),
        330,
        &[("title", "Hoppípolla"), ("artist", "Sigur Rós"), ("album", "Takk...")],
        &["-c:a", "libopus", "-b:a", "96k"],
    );
    assert!(tone(
        &staged.join("Björk - Jóga.mp3"),
        220,
        &[("title", "Jóga"), ("artist", "Björk"), ("album", "Homogenic")],
        &["-c:a", "libmp3lame", "-b:a", "192k"]
    ));
    std::fs::write(staged.join("notes.txt"), "not audio").unwrap();
    let job = super::jobs::ImportFilesJob { batch: batch.clone(), dir: None, origin: None, keep: false };
    let out = super::jobs::job_files(ctx(&s, super::jobs::KIND_FILES, &job)).await.unwrap().unwrap();
    let report: ImportReport = serde_json::from_value(out).unwrap();
    assert_eq!(report.failed, 0, "{:?}", report.errors);
    assert_eq!(report.imported, 1 + webm_ok as usize);
    assert_eq!(report.skipped, 1);
    assert!(!staged.exists(), "staging is cleaned up");
    if webm_ok {
        let (key, container): (String, String) = s
            .db
            .read(|c| {
                Ok(c.query_row(
                    "SELECT s.object_key, s.container FROM sources s JOIN tracks t ON t.id = s.track_id WHERE t.title = 'Hoppípolla'",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?)
            })
            .await
            .unwrap();
        assert!(key.ends_with(".opus"), "{key}");
        assert_eq!(container, "ogg");
    }

    // Provider hints: same provider id twice = one source, even with different bytes.
    let a = root.join("dl-a.mp3");
    let b = root.join("dl-b.mp3");
    assert!(tone(&a, 500, &[("title", "video title (Official Video)")], &["-c:a", "libmp3lame"]));
    assert!(tone(&b, 501, &[("title", "video title (Official Video)")], &["-c:a", "libmp3lame"]));
    let hints = Hints {
        title: Some("Ágætis byrjun".into()),
        artist: Some("Sigur Rós".into()),
        album: Some("Ágætis byrjun".into()),
        provider: Some("youtube".into()),
        external_id: Some("dQw4w9WgXcQ".into()),
        play_count: Some(5),
        favorite: true,
        ..Default::default()
    };
    let session = ImportSession::new(&s, "youtube", "b1");
    let p1 = session.import(&a, Some(&hints)).await.unwrap();
    let p2 = session.import(&b, Some(&hints)).await.unwrap();
    assert!(!p1.duplicate && p2.duplicate);
    assert_eq!(p1.track_id, p2.track_id);
    assert_eq!(session.finish().await.len(), 1);
    let id = p1.track_id.clone();
    let (title, loved, plays): (String, Option<i64>, i64) = s
        .db
        .read(move |c| {
            Ok(c.query_row(
                "SELECT t.title, t.loved_at, st.imported_plays FROM tracks t JOIN track_stats st ON st.track_id = t.id WHERE t.id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?)
        })
        .await
        .unwrap();
    assert_eq!(title, "Ágætis byrjun");
    assert!(loved.is_some());
    assert_eq!(plays, 5);

    // Folder import with delete_after_import removes imported files and leftovers.
    let album = root.join("music").join("Low").join("Things We Lost in the Fire");
    assert!(tone(&album.join("01 Sunflower.flac"), 300, &[("artist", "Low"), ("album", "Things We Lost in the Fire")], &["-c:a", "flac"]));
    std::fs::write(album.join("rip.log"), "log").unwrap();
    let req = FolderImportRequest { path: root.join("music").join("Low").to_string_lossy().to_string(), delete_after_import: true };
    let out = super::jobs::job_folder(ctx(&s, super::jobs::KIND_FOLDER, &req)).await.unwrap().unwrap();
    let report: ImportReport = serde_json::from_value(out).unwrap();
    assert_eq!(report.imported, 1);
    assert!(!album.exists(), "imported folder removed");
    assert!(root.join("music").exists(), "import root kept");

    // Paths outside the import roots are refused.
    let bad = FolderImportRequest { path: root.join("data").to_string_lossy().to_string(), delete_after_import: false };
    assert!(super::jobs::job_folder(ctx(&s, super::jobs::KIND_FOLDER, &bad)).await.is_err());
    let bad = FolderImportRequest { path: format!("{}/../data", root.join("music").display()), delete_after_import: false };
    assert!(super::jobs::job_folder(ctx(&s, super::jobs::KIND_FOLDER, &bad)).await.is_err());

    // Folder browsing.
    let roots = super::paths::list(&s, None).unwrap();
    assert_eq!(roots.entries.len(), 1);
    let listing = super::paths::list(&s, Some(&roots.entries[0].path)).unwrap();
    assert!(listing.parent.is_none());
    assert!(listing.entries.iter().all(|e| e.is_dir), "{:?}", listing.entries.iter().map(|e| &e.name).collect::<Vec<_>>());

    // A stream-only source for a track already in the library joins it; a new one gets an album.
    let meta = super::place::meta_from_tags(
        &jammie_media::TagSet { title: Some("Ágætis byrjun".into()), artist: Some("Sigur Ros".into()), album: Some("Agætis Byrjun".into()), ..Default::default() },
        Some(p1_duration(&s, &p1.track_id).await),
        None,
    );
    let src = super::NewSource { provider: "bandcamp".into(), external_id: Some("bc-1".into()), ..Default::default() };
    let opts = super::PlaceOptions { target_album_id: None, origin: "bandcamp".into() };
    let r = super::file::place_remote(&s, meta, src, opts, None, vec![]).await.unwrap();
    assert_eq!(r.track_id, p1.track_id);
    assert_eq!(q_i64(&s, "SELECT COUNT(*) FROM sources WHERE kind = 'remote'").await, 1);

    // The full API router builds (no route conflicts).
    let _ = crate::api::router(s.clone());
}

async fn p1_duration(s: &AppState, track_id: &str) -> i64 {
    let id = track_id.to_string();
    s.db.read(move |c| Ok(c.query_row("SELECT duration_ms FROM tracks WHERE id = ?1", [id], |r| r.get(0))?)).await.unwrap()
}

#[test]
fn provider_covers_are_replaceable() {
    use super::file::{THUMBNAIL_ORIGIN, replaceable_cover_origin};
    assert_eq!(replaceable_cover_origin("youtube"), "youtube");
    assert_eq!(replaceable_cover_origin("soundcloud"), "soundcloud");
    assert_eq!(replaceable_cover_origin("bandcamp"), THUMBNAIL_ORIGIN);
    assert_eq!(replaceable_cover_origin("jellyfin"), THUMBNAIL_ORIGIN);
}

/// An import interrupted mid-album (pod restart) never reached `finish()`, so the album it
/// created was never enriched. The resumed run sees the album as existing, not new; `finish()`
/// must still schedule it — but not albums that were already enriched.
#[tokio::test]
async fn interrupted_import_still_enriches_the_album() {
    if !have_ffmpeg() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let s = state(root).await;
    let meta = |t: &'static str, n: &'static str| [("artist", "Múm"), ("album", "Finally We Are No One"), ("title", t), ("track", n)];
    let one = root.join("in").join("01.flac");
    let two = root.join("in").join("02.flac");
    assert!(tone(&one, 440, &meta("Sleep/Swim", "1"), &["-c:a", "flac"]));
    assert!(tone(&two, 550, &meta("Green Grass of Tunnel", "2"), &["-c:a", "flac"]));
    let enrich_jobs = || q_i64(&s, "SELECT COUNT(*) FROM jobs WHERE kind = 'enrich.album'");

    // First run: one track in, then the process dies (no finish()).
    let first = ImportSession::new(&s, "upload", "run-1");
    let p1 = first.import(&one, None).await.unwrap();
    assert!(p1.new_album);
    drop(first);
    assert_eq!(enrich_jobs().await, 0, "nothing scheduled before finish()");

    // Resumed run: the first track is a duplicate, the second lands on the existing album.
    let resumed = ImportSession::new(&s, "upload", "run-2");
    assert!(resumed.import(&one, None).await.unwrap().duplicate);
    let p2 = resumed.import(&two, None).await.unwrap();
    assert!(!p2.new_album && p2.album_id == p1.album_id);
    assert!(resumed.finish().await.is_empty(), "no album is new in the resumed run");
    assert_eq!(enrich_jobs().await, 1, "the pending album is enriched anyway");

    // Jellyfin-style resume: every track was already imported and is only touched.
    s.db.write(|tx| Ok(tx.execute("DELETE FROM jobs", [])?)).await.unwrap();
    let touched = ImportSession::new(&s, "jellyfin", "run-3");
    touched.touch(&p1.album_id);
    touched.finish().await;
    assert_eq!(enrich_jobs().await, 1, "touched pending album is enriched");

    // Albums that were enriched before are not re-identified by a re-import.
    s.db.write(|tx| Ok(tx.execute("DELETE FROM jobs", [])?)).await.unwrap();
    let id = p1.album_id.clone();
    s.db.write(move |tx| Ok(tx.execute("UPDATE albums SET metadata_state = 'unmatched' WHERE id = ?1", [id])?)).await.unwrap();
    let again = ImportSession::new(&s, "upload", "run-4");
    assert!(again.import(&two, None).await.unwrap().duplicate);
    again.finish().await;
    assert_eq!(enrich_jobs().await, 0, "already-enriched album left alone");
}
