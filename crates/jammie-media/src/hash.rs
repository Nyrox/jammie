use std::io::Read;
use std::path::Path;

use jammie_core::{Error, Result};
use sha2::{Digest, Sha256};

/// Streaming sha256 of a file. Returns (hex digest, size in bytes).
pub async fn sha256_file(path: &Path) -> Result<(String, u64)> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || -> Result<(String, u64)> {
        let mut f = std::fs::File::open(&path)?;
        let mut hasher = Sha256::new();
        let mut buf = vec![0u8; 1 << 20];
        let mut total = 0u64;
        loop {
            let n = f.read(&mut buf)?;
            if n == 0 {
                break;
            }
            total += n as u64;
            hasher.update(&buf[..n]);
        }
        Ok((hex::encode(hasher.finalize()), total))
    })
    .await
    .map_err(|e| Error::other(e))?
}
