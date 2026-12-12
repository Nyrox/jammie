//! Identifier helpers. All entity ids are ULID strings (26 chars, Crockford base32).

/// A new, time-sortable, globally unique id.
pub fn new_id() -> String {
    ulid::Ulid::generate().to_string()
}

/// A cryptographically random token, hex encoded (64 chars for 32 bytes).
pub fn random_token(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    getrandom::fill(&mut buf).expect("OS RNG unavailable");
    hex::encode(buf)
}

/// Hex encoded sha256 of `data`.
pub fn sha256_hex(data: impl AsRef<[u8]>) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(data.as_ref()))
}

/// Is `s` shaped like one of our ids? (Cheap validation for path params.)
pub fn looks_like_id(s: &str) -> bool {
    s.len() == 26 && s.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// Is `s` a MusicBrainz-style UUID?
pub fn looks_like_mbid(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 36
        && b.iter().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => *c == b'-',
            _ => c.is_ascii_hexdigit(),
        })
}
