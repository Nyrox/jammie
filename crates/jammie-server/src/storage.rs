//! Object storage (S3-compatible or local filesystem) for audio, artwork and backups.
//!
//! Keys are content addressed: `audio/ab/cd/<sha256>.<ext>`, `art/ab/<sha256>`.

use std::ops::Range;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use futures::{StreamExt, TryStreamExt};
use jammie_core::config::{Config, StorageConfig};
use jammie_core::{Error, Result};
use object_store::aws::{AmazonS3, AmazonS3Builder};
use object_store::local::LocalFileSystem;
use object_store::path::Path as ObjPath;
use object_store::signer::Signer;
use object_store::{GetOptions, GetRange, ObjectMeta, ObjectStore, ObjectStoreExt, PutPayload, WriteMultipart};
use tokio::io::AsyncReadExt;

#[derive(Clone)]
pub struct Storage {
    store: Arc<dyn ObjectStore>,
    s3: Option<Arc<AmazonS3>>,
    prefix: String,
    pub kind: &'static str,
    pub redirect: bool,
}

fn map_err(e: object_store::Error) -> Error {
    match e {
        object_store::Error::NotFound { path, .. } => Error::NotFound(format!("object {path}")),
        other => Error::upstream("storage", other),
    }
}

impl Storage {
    pub fn from_config(cfg: &Config) -> Result<Storage> {
        match &cfg.storage {
            StorageConfig::Filesystem { root } => {
                std::fs::create_dir_all(root)?;
                let fs = LocalFileSystem::new_with_prefix(root).map_err(map_err)?;
                Ok(Storage { store: Arc::new(fs), s3: None, prefix: String::new(), kind: "fs", redirect: false })
            }
            StorageConfig::S3(s) => {
                let mut b = AmazonS3Builder::new().with_bucket_name(&s.bucket).with_region(&s.region);
                if let Some(ep) = &s.endpoint {
                    b = b.with_endpoint(ep).with_allow_http(ep.starts_with("http://"));
                }
                if let (Some(k), Some(sec)) = (&s.access_key_id, &s.secret_access_key) {
                    b = b.with_access_key_id(k).with_secret_access_key(sec);
                }
                b = b.with_virtual_hosted_style_request(!s.path_style);
                let s3 = Arc::new(b.build().map_err(map_err)?);
                Ok(Storage { store: s3.clone(), s3: Some(s3), prefix: s.prefix.clone(), kind: "s3", redirect: s.redirect })
            }
        }
    }

    fn path(&self, key: &str) -> ObjPath {
        ObjPath::from(format!("{}{}", self.prefix, key))
    }

    pub fn audio_key(hash: &str, ext: &str) -> String {
        format!("audio/{}/{}/{}.{}", &hash[0..2], &hash[2..4], hash, ext)
    }

    pub fn art_key(hash: &str) -> String {
        format!("art/{}/{}", &hash[0..2], hash)
    }

    pub async fn exists(&self, key: &str) -> Result<bool> {
        match self.store.head(&self.path(key)).await {
            Ok(_) => Ok(true),
            Err(object_store::Error::NotFound { .. }) => Ok(false),
            Err(e) => Err(map_err(e)),
        }
    }

    pub async fn head(&self, key: &str) -> Result<ObjectMeta> {
        self.store.head(&self.path(key)).await.map_err(map_err)
    }

    pub async fn put_bytes(&self, key: &str, bytes: Bytes) -> Result<()> {
        self.store.put(&self.path(key), PutPayload::from(bytes)).await.map_err(map_err)?;
        Ok(())
    }

    /// Upload a local file (multipart for large files). Skips the upload if the object exists.
    pub async fn put_file(&self, key: &str, file: &Path) -> Result<()> {
        if self.exists(key).await? {
            return Ok(());
        }
        let size = tokio::fs::metadata(file).await?.len();
        if size < 16 * 1024 * 1024 {
            let data = tokio::fs::read(file).await?;
            return self.put_bytes(key, Bytes::from(data)).await;
        }
        let upload = self.store.put_multipart(&self.path(key)).await.map_err(map_err)?;
        let mut w = WriteMultipart::new_with_chunk_size(upload, 8 * 1024 * 1024);
        let mut f = tokio::fs::File::open(file).await?;
        let mut buf = vec![0u8; 1024 * 1024];
        loop {
            let n = f.read(&mut buf).await?;
            if n == 0 {
                break;
            }
            w.wait_for_capacity(4).await.map_err(map_err)?;
            w.write(&buf[..n]);
        }
        w.finish().await.map_err(map_err)?;
        Ok(())
    }

    pub async fn get_bytes(&self, key: &str) -> Result<Bytes> {
        self.store.get(&self.path(key)).await.map_err(map_err)?.bytes().await.map_err(map_err)
    }

    /// Download an object to a local file (atomically via a temp file).
    pub async fn get_to_file(&self, key: &str, dest: &Path) -> Result<()> {
        use tokio::io::AsyncWriteExt;
        let res = self.store.get(&self.path(key)).await.map_err(map_err)?;
        let tmp = dest.with_extension("part");
        if let Some(p) = tmp.parent() {
            tokio::fs::create_dir_all(p).await?;
        }
        let mut f = tokio::fs::File::create(&tmp).await?;
        let mut stream = res.into_stream();
        while let Some(chunk) = stream.next().await {
            f.write_all(&chunk.map_err(map_err)?).await?;
        }
        f.flush().await?;
        drop(f);
        tokio::fs::rename(&tmp, dest).await?;
        Ok(())
    }

    /// Stream a byte range (or the whole object). Returns (total size, range served, stream).
    pub async fn get_stream(
        &self,
        key: &str,
        range: Option<Range<u64>>,
    ) -> Result<(u64, Range<u64>, futures::stream::BoxStream<'static, Result<Bytes>>)> {
        let opts = GetOptions { range: range.map(GetRange::Bounded), ..Default::default() };
        let res = self.store.get_opts(&self.path(key), opts).await.map_err(map_err)?;
        let size = res.meta.size;
        let r = res.range.clone();
        Ok((size, r, res.into_stream().map_err(map_err).boxed()))
    }

    pub async fn delete(&self, key: &str) -> Result<()> {
        match self.store.delete(&self.path(key)).await {
            Ok(()) | Err(object_store::Error::NotFound { .. }) => Ok(()),
            Err(e) => Err(map_err(e)),
        }
    }

    pub async fn list(&self, prefix: &str) -> Result<Vec<ObjectMeta>> {
        let p = self.path(prefix);
        let items: Vec<ObjectMeta> = self.store.list(Some(&p)).try_collect().await.map_err(map_err)?;
        Ok(items)
    }

    /// Strip our prefix from an object location.
    pub fn key_of(&self, meta: &ObjectMeta) -> String {
        let s = meta.location.to_string();
        s.strip_prefix(&self.prefix).unwrap_or(&s).to_string()
    }

    /// Presigned GET URL (S3 only).
    pub async fn presign(&self, key: &str, ttl: Duration) -> Option<String> {
        let s3 = self.s3.as_ref()?;
        s3.signed_url(http::Method::GET, &self.path(key), ttl).await.ok().map(|u| u.to_string())
    }

    /// Cheap connectivity check for readiness probes.
    pub async fn ping(&self) -> Result<()> {
        let mut s = self.store.list(Some(&self.path("health/")));
        match s.next().await {
            None | Some(Ok(_)) => Ok(()),
            Some(Err(e)) => Err(map_err(e)),
        }
    }
}
