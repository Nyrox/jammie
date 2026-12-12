//! Live network tests. Run with `cargo test -p jammie-metadata -- --ignored`.

use jammie_core::cache::ProviderCache;
use jammie_core::http::{build_client, user_agent};
use jammie_metadata::matcher::{LocalAlbum, LocalTrack, identify};
use jammie_metadata::*;

fn client() -> reqwest::Client {
    build_client(&user_agent(None))
}

#[tokio::test]
#[ignore]
async fn musicbrainz_lookups() {
    let mb = MusicBrainz::new(client(), ProviderCache::memory_only());
    let rg = mb.release_group("cb76227e-3ac0-3002-9a10-615a5b73cc59").await.unwrap();
    assert!(rg.releases.len() > 5);
    assert!(rg.releases.iter().any(|r| r.track_count == 11), "release-group media inc should provide track counts");
    let rec = mb.recording("af87f70f-14e1-452b-ba66-b3e1be7fbdf1").await.unwrap();
    assert!(!rec.releases.is_empty());
    let a = mb.artist("f6f2326f-6b25-4170-b89d-e235b25508e8").await.unwrap();
    assert_eq!(a.name, "Sigur Rós");
    let found = mb.search_artists("Sigur Ros", 3).await.unwrap();
    assert_eq!(found[0].id, a.id);
    let recs = mb.search_recordings("Кино", "Группа крови", 5).await.unwrap();
    let got: Vec<(String, String)> = recs.iter().map(|r| (r.title.clone(), jammie_metadata::musicbrainz::credit_string(&r.artist_credit))).collect();
    assert!(recs.iter().any(|r| r.title == "Группа крови"), "{got:?}");
    // Artist tagged in Latin script, title in Cyrillic.
    let mixed = mb.search_recordings("Kino", "Группа крови", 5).await.unwrap();
    assert!(mixed.iter().any(|r| r.title == "Группа крови"));
}

#[tokio::test]
#[ignore]
async fn identify_without_acoustid() {
    let mb = MusicBrainz::new(client(), ProviderCache::memory_only());
    let titles = ["Only Shallow", "Loomer", "Touched", "To Here Knows When", "When You Sleep", "I Only Said", "Come in Alone", "Sometimes", "Blown a Wish", "What You Want", "Soon"];
    let local = LocalAlbum {
        title: "Loveless".into(),
        artist: "my bloody valentine".into(),
        year: Some(1991),
        track_count: Some(11),
        tracks: titles
            .iter()
            .enumerate()
            .map(|(i, t)| LocalTrack { key: i.to_string(), title: t.to_string(), disc: 1, number: Some(i as i32 + 1), ..Default::default() })
            .collect(),
        ..Default::default()
    };
    let matches = identify(&mb, None, &local, &[], 5).await.unwrap();
    assert!(!matches.is_empty());
    assert_eq!(matches[0].release.release_group.id, "cb76227e-3ac0-3002-9a10-615a5b73cc59");
    assert!(matches[0].score > 0.85, "{}", matches[0].score);
}

#[tokio::test]
#[ignore]
async fn cover_art_deezer_wikidata() {
    let caa = CoverArtArchive::new(client());
    let imgs = caa.release_images("2fd724cb-63f0-4c50-a7bc-7a156d3d3f5a").await.unwrap();
    assert!(imgs[0].front);
    let front = caa.release_group_front("cb76227e-3ac0-3002-9a10-615a5b73cc59").await.unwrap();
    assert!(front.is_some());
    let bytes = caa.fetch(imgs[0].thumbnail_url.as_deref().unwrap()).await.unwrap();
    assert!(bytes.len() > 1000);
    assert!(caa.release_images("00000000-0000-0000-0000-000000000000").await.unwrap().is_empty());

    let dz = Deezer::new(client(), ProviderCache::memory_only());
    assert!(dz.artist_image("Sigur Rós").await.unwrap().is_some());
    assert!(dz.album_cover("My Bloody Valentine", "Loveless").await.unwrap().is_some());

    let wd = Wikidata::new(client(), ProviderCache::memory_only());
    assert!(wd.entity_image("Q483828").await.unwrap().is_some());
    let (text, url) = wd.wikipedia_extract("Q483828", "ja").await.unwrap().unwrap();
    assert!(!text.is_empty());
    assert!(url.contains("ja.wikipedia.org"));
}
