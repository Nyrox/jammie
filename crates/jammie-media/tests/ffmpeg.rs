//! End-to-end checks against the real ffmpeg/ffprobe binaries (skipped when missing).

use std::path::Path;

use jammie_media::{MediaTools, TranscodeCodec, TranscodeOptions};

async fn tools() -> Option<MediaTools> {
    let t = MediaTools::new("ffmpeg", "ffprobe");
    let (a, b) = t.versions().await;
    (a.is_some() && b.is_some()).then_some(t)
}

async fn make_flac(dir: &Path, name: &str, freq: u32, title: &str) -> std::path::PathBuf {
    let out = dir.join(name);
    let status = tokio::process::Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        // A stepped "melody" whose pattern depends on `freq`, so fingerprints differ meaningfully.
        .arg(format!(
            "aevalsrc='0.4*sin(2*PI*({freq}+{freq}/4*mod(floor(t*3)*7,11))*t)+0.2*sin(2*PI*({freq}*3/2+{freq}/3*mod(floor(t*5)*3,7))*t)':s=44100:d=30"
        ))
        .args(["-ac", "2", "-ar", "44100"])
        .args(["-metadata", &format!("title={title}"), "-metadata", "artist=Сплин", "-metadata", "album=Гранатовый альбом"])
        .args(["-metadata", "track=3/12", "-metadata", "date=1998", "-metadata", "genre=Rock; Russian Rock"])
        .args(["-c:a", "flac", "-sample_fmt", "s16"])
        .arg(&out)
        .status()
        .await
        .unwrap();
    assert!(status.success());
    out
}

#[tokio::test]
async fn probe_fingerprint_loudness_transcode() {
    let Some(t) = tools().await else {
        eprintln!("ffmpeg not available; skipping");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let a = make_flac(dir.path(), "a.flac", 440, "Орбит без сахара").await;

    let p = t.probe(&a).await.unwrap();
    assert_eq!(p.codec, "flac");
    assert_eq!(p.extension, "flac");
    assert!(p.lossless);
    assert_eq!(p.bit_depth, Some(16));
    assert_eq!(p.sample_rate, Some(44_100));
    assert!((29_000..31_000).contains(&p.duration_ms.unwrap()));
    assert_eq!(p.tags.title.as_deref(), Some("Орбит без сахара"));
    assert_eq!(p.tags.artist.as_deref(), Some("Сплин"));
    assert_eq!(p.tags.track_number, Some(3));
    assert_eq!(p.tags.track_total, Some(12));
    assert_eq!(p.tags.genres, vec!["Rock", "Russian Rock"]);

    let fp = t.fingerprint(&a, p.duration_ms).await.unwrap();
    assert!(fp.raw.len() > 100);
    assert!(!fp.compressed().is_empty());
    let restored = jammie_media::Fingerprint::from_storage(&fp.to_storage()).unwrap();
    assert_eq!(restored, fp);

    // Same audio re-encoded lossy should still match; a different tone should not.
    let opus = dir.path().join("a.opus");
    t.transcode(&a, &opus, &TranscodeOptions { codec: TranscodeCodec::Opus, bitrate_kbps: 96 }).await.unwrap();
    let po = t.probe(&opus).await.unwrap();
    assert_eq!(po.codec, "opus");
    assert_eq!(po.extension, "opus");
    let fpo = t.fingerprint(&opus, po.duration_ms).await.unwrap();
    let b = make_flac(dir.path(), "b.flac", 311, "other").await;
    let fpb = t.fingerprint(&b, None).await.unwrap();
    let same = fp.similarity(&fpo);
    let diff = fp.similarity(&fpb);
    assert!(same > diff, "same={same} diff={diff}");

    let l = t.loudness(&a).await.unwrap();
    assert!(l.integrated_lufs < 0.0 && l.integrated_lufs > -40.0, "{l:?}");

    // Tag writing round-trip on a copy.
    let c = dir.path().join("c.flac");
    std::fs::copy(&a, &c).unwrap();
    let mut tags = p.tags.clone();
    tags.title = Some("新しいタイトル".into());
    jammie_media::write_tags(&c, &tags, None).unwrap();
    let pc = t.probe(&c).await.unwrap();
    assert_eq!(pc.tags.title.as_deref(), Some("新しいタイトル"));
}
