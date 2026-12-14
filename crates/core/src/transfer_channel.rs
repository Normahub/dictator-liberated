use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{CoreError, CoreResult};
use crate::persistence::PersistenceManager;

pub const MIN_TRANSFER_BYTES: usize = 256 * 1024; // 256 KiB
pub const MAX_TRANSFER_BYTES: usize = 40 * 1024 * 1024; // 40 MiB
pub const TRANSFER_CHUNK_BYTES: usize = 1024 * 1024; // 1 MiB
pub const TRANSFER_TTL_SECS: u64 = 8 * 60; // 8 minutes
pub const TRANSFER_SWEEP_INTERVAL_SECS: u64 = 5 * 60; // 5 minutes
pub const TRANSFER_FUTURE_SKEW_SECS: u64 = 60;
pub const MAX_TRANSFER_REFS_PER_RESULT: usize = 4;
pub const MAX_TRANSFER_REF_DEPTH: usize = 6;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransferRef {
    pub file_name: String,
    pub key_b64: String,
    pub iv_b64: String,
    pub plaintext_sha256: String,
    pub plaintext_bytes: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SweepReport {
    pub deleted_expired: usize,
    pub deleted_future_skewed: usize,
    pub deleted_invalid_name: usize,
}

/// Encrypted shared file transfer channel (`256 KiB..=40 MiB`, AES-256-CTR + plaintext SHA-256, 8m TTL).
pub struct TransferChannel {
    dir: PathBuf,
    persistence: Arc<PersistenceManager>,
}

impl TransferChannel {
    #[must_use]
    pub fn new(dir: PathBuf, persistence: Arc<PersistenceManager>) -> Self {
        Self { dir, persistence }
    }

    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub async fn write_payload(&self, plaintext: &[u8]) -> CoreResult<TransferRef> {
        self.write_payload_with_bounds(plaintext, MIN_TRANSFER_BYTES, MAX_TRANSFER_BYTES)
            .await
    }

    /// Test-friendly payload writer allowing configurable size bounds while defaulting to `256 KiB..=40 MiB`.
    pub async fn write_payload_with_bounds(
        &self,
        plaintext: &[u8],
        min_bytes: usize,
        max_bytes: usize,
    ) -> CoreResult<TransferRef> {
        if plaintext.len() < min_bytes || plaintext.len() > max_bytes {
            return Err(CoreError::Transfer(format!(
                "transfer payload size {} outside allowed range {}..={}",
                plaintext.len(),
                min_bytes,
                max_bytes
            )));
        }

        self.persistence.ensure_dir_0700(&self.dir).await?;

        let mut name_bytes = [0_u8; 16];
        let mut key = [0_u8; 32];
        let mut iv = [0_u8; 16];
        getrandom::getrandom(&mut name_bytes)
            .map_err(|e| CoreError::Transfer(format!("CSPRNG error: {e}")))?;
        getrandom::getrandom(&mut key)
            .map_err(|e| CoreError::Transfer(format!("CSPRNG error: {e}")))?;
        getrandom::getrandom(&mut iv)
            .map_err(|e| CoreError::Transfer(format!("CSPRNG error: {e}")))?;

        let file_name = hex::encode(name_bytes);
        let path = self.dir.join(&file_name);

        let mut hasher = Sha256::new();
        let mut ciphertext = vec![0_u8; plaintext.len()];
        let mut ctr = Aes256Ctr::new(&key, &iv);
        for (plain_chunk, cipher_chunk) in plaintext
            .chunks(TRANSFER_CHUNK_BYTES)
            .zip(ciphertext.chunks_mut(TRANSFER_CHUNK_BYTES))
        {
            hasher.update(plain_chunk);
            cipher_chunk.copy_from_slice(plain_chunk);
            ctr.apply_keystream(cipher_chunk);
        }
        let sha_hex = hex::encode(hasher.finalize());

        self.persistence
            .write_bytes_atomic(&path, &ciphertext)
            .await?;

        Ok(TransferRef {
            file_name,
            key_b64: B64.encode(key),
            iv_b64: B64.encode(iv),
            plaintext_sha256: sha_hex,
            plaintext_bytes: plaintext.len() as u64,
        })
    }

    pub async fn read_payload(
        &self,
        tref: &TransferRef,
        unlink_on_open: bool,
    ) -> CoreResult<Vec<u8>> {
        if !is_valid_transfer_filename(&tref.file_name) {
            return Err(CoreError::Transfer(format!(
                "invalid transfer filename '{}'",
                tref.file_name
            )));
        }
        let path = self.dir.join(&tref.file_name);
        let meta = tokio::fs::symlink_metadata(&path)
            .await
            .map_err(|e| CoreError::Transfer(format!("transfer file missing: {e}")))?;
        if meta.file_type().is_symlink() || !meta.is_file() {
            return Err(CoreError::Transfer(
                "transfer entry is not a regular non-symlink file".into(),
            ));
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if meta.nlink() != 1 {
                return Err(CoreError::Transfer(
                    "transfer file must have exactly 1 hard link".into(),
                ));
            }
        }

        let ciphertext = tokio::fs::read(&path).await?;
        if unlink_on_open {
            let _ = tokio::fs::remove_file(&path).await;
        }

        if ciphertext.len() as u64 != tref.plaintext_bytes {
            return Err(CoreError::Transfer(format!(
                "transfer size mismatch: expected {}, got {}",
                tref.plaintext_bytes,
                ciphertext.len()
            )));
        }

        let key_bytes = B64
            .decode(tref.key_b64.trim())
            .map_err(|e| CoreError::Transfer(format!("invalid key base64: {e}")))?;
        let iv_bytes = B64
            .decode(tref.iv_b64.trim())
            .map_err(|e| CoreError::Transfer(format!("invalid iv base64: {e}")))?;
        let key: [u8; 32] = key_bytes
            .try_into()
            .map_err(|_| CoreError::Transfer("key must be 32 bytes".into()))?;
        let iv: [u8; 16] = iv_bytes
            .try_into()
            .map_err(|_| CoreError::Transfer("iv must be 16 bytes".into()))?;

        let mut plaintext = ciphertext;
        let mut ctr = Aes256Ctr::new(&key, &iv);
        let mut hasher = Sha256::new();
        for chunk in plaintext.chunks_mut(TRANSFER_CHUNK_BYTES) {
            ctr.apply_keystream(chunk);
            hasher.update(&*chunk);
        }
        let actual_sha = hex::encode(hasher.finalize());
        if !actual_sha.eq_ignore_ascii_case(&tref.plaintext_sha256) {
            return Err(CoreError::Transfer(
                "plaintext SHA-256 verification failed".into(),
            ));
        }
        Ok(plaintext)
    }

    /// Sweeps expired (`> 8m`), future-skewed (`> 60s`), or invalidly named files.
    pub async fn sweep_expired(&self, now: SystemTime) -> CoreResult<SweepReport> {
        let mut report = SweepReport::default();
        let Ok(mut rd) = tokio::fs::read_dir(&self.dir).await else {
            return Ok(report);
        };
        while let Ok(Some(entry)) = rd.next_entry().await {
            let path = entry.path();
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if !is_valid_transfer_filename(&name_str) {
                let _ = tokio::fs::remove_file(&path).await;
                report.deleted_invalid_name += 1;
                continue;
            }
            if let Ok(meta) = entry.metadata().await {
                if let Ok(mtime) = meta.modified() {
                    if let Ok(age) = now.duration_since(mtime) {
                        if age > Duration::from_secs(TRANSFER_TTL_SECS) {
                            let _ = tokio::fs::remove_file(&path).await;
                            report.deleted_expired += 1;
                        }
                    } else if let Ok(future) = mtime.duration_since(now) {
                        if future > Duration::from_secs(TRANSFER_FUTURE_SKEW_SECS) {
                            let _ = tokio::fs::remove_file(&path).await;
                            report.deleted_future_skewed += 1;
                        }
                    }
                }
            }
        }
        Ok(report)
    }
}

#[must_use]
pub fn is_valid_transfer_filename(name: &str) -> bool {
    name.len() == 32 && name.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Validates nested transfer references (`<= 4` refs per result, depth `<= 6`).
pub fn validate_transfer_refs_tree(value: &serde_json::Value) -> CoreResult<usize> {
    fn walk(v: &serde_json::Value, depth: usize, count: &mut usize) -> CoreResult<()> {
        if depth > MAX_TRANSFER_REF_DEPTH {
            return Err(CoreError::Transfer(format!(
                "transfer reference nesting depth exceeds {MAX_TRANSFER_REF_DEPTH}"
            )));
        }
        match v {
            serde_json::Value::Object(map) => {
                if map.contains_key("file_name") && map.contains_key("plaintext_sha256") {
                    *count += 1;
                    if *count > MAX_TRANSFER_REFS_PER_RESULT {
                        return Err(CoreError::Transfer(format!(
                            "transfer reference count exceeds {MAX_TRANSFER_REFS_PER_RESULT}"
                        )));
                    }
                }
                for child in map.values() {
                    walk(child, depth + 1, count)?;
                }
            }
            serde_json::Value::Array(arr) => {
                for child in arr {
                    walk(child, depth + 1, count)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    let mut count = 0;
    walk(value, 0, &mut count)?;
    Ok(count)
}

/// Helper for tests or manual age inspection.
pub fn unix_timestamp_secs(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

// ---------------------------------------------------------------------------
// Pure-Rust FIPS-197 AES-256 + CTR-128 implementation
// ---------------------------------------------------------------------------

const SBOX: [u8; 256] = [
    0x63, 0x7c, 0x77, 0x7b, 0xf2, 0x6b, 0x6f, 0xc5, 0x30, 0x01, 0x67, 0x2b, 0xfe, 0xd7, 0xab, 0x76,
    0xca, 0x82, 0xc9, 0x7d, 0xfa, 0x59, 0x47, 0xf0, 0xad, 0xd4, 0xa2, 0xaf, 0x9c, 0xa4, 0x72, 0xc0,
    0xb7, 0xfd, 0x93, 0x26, 0x36, 0x3f, 0xf7, 0xcc, 0x34, 0xa5, 0xe5, 0xf1, 0x71, 0xd8, 0x31, 0x15,
    0x04, 0xc7, 0x23, 0xc3, 0x18, 0x96, 0x05, 0x9a, 0x07, 0x12, 0x80, 0xe2, 0xeb, 0x27, 0xb2, 0x75,
    0x09, 0x83, 0x2c, 0x1a, 0x1b, 0x6e, 0x5a, 0xa0, 0x52, 0x3b, 0xd6, 0xb3, 0x29, 0xe3, 0x2f, 0x84,
    0x53, 0xd1, 0x00, 0xed, 0x20, 0xfc, 0xb1, 0x5b, 0x6a, 0xcb, 0xbe, 0x39, 0x4a, 0x4c, 0x58, 0xcf,
    0xd0, 0xef, 0xaa, 0xfb, 0x43, 0x4d, 0x33, 0x85, 0x45, 0xf9, 0x02, 0x7f, 0x50, 0x3c, 0x9f, 0xa8,
    0x51, 0xa3, 0x40, 0x8f, 0x92, 0x9d, 0x38, 0xf5, 0xbc, 0xb6, 0xda, 0x21, 0x10, 0xff, 0xf3, 0xd2,
    0xcd, 0x0c, 0x13, 0xec, 0x5f, 0x97, 0x44, 0x17, 0xc4, 0xa7, 0x7e, 0x3d, 0x64, 0x5d, 0x19, 0x73,
    0x60, 0x81, 0x4f, 0xdc, 0x22, 0x2a, 0x90, 0x88, 0x46, 0xee, 0xb8, 0x14, 0xde, 0x5e, 0x0b, 0xdb,
    0xe0, 0x32, 0x3a, 0x0a, 0x49, 0x06, 0x24, 0x5c, 0xc2, 0xd3, 0xac, 0x62, 0x91, 0x95, 0xe4, 0x79,
    0xe7, 0xc8, 0x37, 0x6d, 0x8d, 0xd5, 0x4e, 0xa9, 0x6c, 0x56, 0xf4, 0xea, 0x65, 0x7a, 0xae, 0x08,
    0xba, 0x78, 0x25, 0x2e, 0x1c, 0xa6, 0xb4, 0xc6, 0xe8, 0xdd, 0x74, 0x1f, 0x4b, 0xbd, 0x8b, 0x8a,
    0x70, 0x3e, 0xb5, 0x66, 0x48, 0x03, 0xf6, 0x0e, 0x61, 0x35, 0x57, 0xb9, 0x86, 0xc1, 0x1d, 0x9e,
    0xe1, 0xf8, 0x98, 0x11, 0x69, 0xd9, 0x8e, 0x94, 0x9b, 0x1e, 0x87, 0xe9, 0xce, 0x55, 0x28, 0xdf,
    0x8c, 0xa1, 0x89, 0x0d, 0xbf, 0xe6, 0x42, 0x68, 0x41, 0x99, 0x2d, 0x0f, 0xb0, 0x54, 0xbb, 0x16,
];

const RCON: [u8; 8] = [0x00, 0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40];

#[inline]
fn xtime(x: u8) -> u8 {
    (x << 1) ^ (((x >> 7) & 1) * 0x1b)
}

pub struct Aes256Ctr {
    round_keys: [[u8; 16]; 15],
    counter: [u8; 16],
    keystream_block: [u8; 16],
    offset: usize,
}

impl Aes256Ctr {
    #[must_use]
    pub fn new(key: &[u8; 32], iv: &[u8; 16]) -> Self {
        let mut w = [0_u8; 240];
        w[..32].copy_from_slice(key);

        let mut i = 8; // 32-bit words (Nk = 8)
        while i < 60 {
            let mut temp = [w[4 * i - 4], w[4 * i - 3], w[4 * i - 2], w[4 * i - 1]];
            if i % 8 == 0 {
                temp = [
                    SBOX[temp[1] as usize] ^ RCON[i / 8],
                    SBOX[temp[2] as usize],
                    SBOX[temp[3] as usize],
                    SBOX[temp[0] as usize],
                ];
            } else if i % 8 == 4 {
                temp = [
                    SBOX[temp[0] as usize],
                    SBOX[temp[1] as usize],
                    SBOX[temp[2] as usize],
                    SBOX[temp[3] as usize],
                ];
            }
            for k in 0..4 {
                w[4 * i + k] = w[4 * (i - 8) + k] ^ temp[k];
            }
            i += 1;
        }

        let mut round_keys = [[0_u8; 16]; 15];
        for (rk, chunk) in round_keys.iter_mut().zip(w.as_chunks::<16>().0) {
            *rk = *chunk;
        }

        Self {
            round_keys,
            counter: *iv,
            keystream_block: [0_u8; 16],
            offset: 16,
        }
    }

    pub fn apply_keystream(&mut self, data: &mut [u8]) {
        for byte in data {
            if self.offset == 16 {
                self.keystream_block = self.encrypt_block(self.counter);
                self.increment_counter();
                self.offset = 0;
            }
            *byte ^= self.keystream_block[self.offset];
            self.offset += 1;
        }
    }

    fn increment_counter(&mut self) {
        for b in self.counter.iter_mut().rev() {
            *b = b.wrapping_add(1);
            if *b != 0 {
                break;
            }
        }
    }

    fn encrypt_block(&self, input: [u8; 16]) -> [u8; 16] {
        let mut s = input;
        add_round_key(&mut s, &self.round_keys[0]);
        for round_key in &self.round_keys[1..14] {
            sub_bytes(&mut s);
            shift_rows(&mut s);
            mix_columns(&mut s);
            add_round_key(&mut s, round_key);
        }
        sub_bytes(&mut s);
        shift_rows(&mut s);
        add_round_key(&mut s, &self.round_keys[14]);
        s
    }
}

#[inline]
fn add_round_key(state: &mut [u8; 16], key: &[u8; 16]) {
    for (s, k) in state.iter_mut().zip(key.iter()) {
        *s ^= *k;
    }
}

#[inline]
fn sub_bytes(state: &mut [u8; 16]) {
    for s in state.iter_mut() {
        *s = SBOX[*s as usize];
    }
}

#[inline]
fn shift_rows(s: &mut [u8; 16]) {
    // Column-major layout: col c, row r -> index c*4 + r
    // Row 1: shift left 1
    let t = s[1];
    s[1] = s[5];
    s[5] = s[9];
    s[9] = s[13];
    s[13] = t;
    // Row 2: shift left 2
    s.swap(2, 10);
    s.swap(6, 14);
    // Row 3: shift left 3 (right 1)
    let t = s[15];
    s[15] = s[11];
    s[11] = s[7];
    s[7] = s[3];
    s[3] = t;
}

#[inline]
fn mix_columns(s: &mut [u8; 16]) {
    for col in s.as_chunks_mut::<4>().0 {
        let (a0, a1, a2, a3) = (col[0], col[1], col[2], col[3]);
        let t = a0 ^ a1 ^ a2 ^ a3;
        col[0] ^= t ^ xtime(a0 ^ a1);
        col[1] ^= t ^ xtime(a1 ^ a2);
        col[2] ^= t ^ xtime(a2 ^ a3);
        col[3] ^= t ^ xtime(a3 ^ a0);
    }
}
