//! Contract 2.6: Windows pure-Rust NoCloud ISO9660 writer, zstd sparse decompression, zip creation & safe extraction.

use std::path::{Path, PathBuf};

use dictator_liberated_platform_common::iso9660::write_nocloud_seed_iso;
use dictator_liberated_platform_common::PlatformResult;

/// Resolves `zstd.exe` from Dictator's private runtime directory first, falling back to `zstd.exe` in `PATH`.
#[must_use]
pub fn resolve_windows_zstd_bin() -> PathBuf {
    let mut candidates = Vec::new();
    if let Ok(home) = std::env::var("DICTATOR_LIBERATED_HOME") {
        let trimmed = home.trim();
        if !trimmed.is_empty() {
            candidates.push(PathBuf::from(trimmed).join("runtimes").join("zstd").join("zstd.exe"));
        }
    }
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let trimmed = profile.trim();
        if !trimmed.is_empty() {
            candidates.push(
                PathBuf::from(trimmed)
                    .join(".dictator-liberated")
                    .join("runtimes")
                    .join("zstd")
                    .join("zstd.exe"),
            );
        }
    }
    for candidate in candidates {
        if candidate.is_file() {
            return candidate;
        }
    }
    PathBuf::from("zstd.exe")
}

/// Pure-Rust ISO-9660 writer used on Windows (no external `mkisofs` needed).
pub fn write_nocloud_iso_pure(
    out_iso: &Path,
    user_data: &[u8],
    meta_data: &[u8],
) -> PlatformResult<()> {
    write_nocloud_seed_iso(out_iso, user_data, meta_data)
}

#[cfg(target_os = "windows")]
mod win {
    use std::fs::{File, OpenOptions};
    use std::io::{Read, Seek, SeekFrom, Write};
    use std::path::{Path, PathBuf};
    use std::process::Stdio;
    use std::time::Duration;

    use async_trait::async_trait;
    use crc32fast::Hasher as Crc32;
    use flate2::read::DeflateDecoder;
    use flate2::write::DeflateEncoder;
    use flate2::Compression;
    use dictator_liberated_platform_common::{
        validate_archive_member_path, ArchiveAndIsoTooling, ArchiveEntrySpec, PlatformError,
        PlatformResult,
    };
    use tokio::io::AsyncReadExt;

    use super::{resolve_windows_zstd_bin, write_nocloud_iso_pure};

    #[derive(Debug, Default, Clone)]
    pub struct WindowsArchiveAndIsoTooling;

    #[async_trait]
    impl ArchiveAndIsoTooling for WindowsArchiveAndIsoTooling {
        async fn build_nocloud_iso(
            &self,
            out_iso: &Path,
            user_data: &[u8],
            meta_data: &[u8],
        ) -> PlatformResult<()> {
            let out_iso = out_iso.to_path_buf();
            let user_data = user_data.to_vec();
            let meta_data = meta_data.to_vec();
            tokio::task::spawn_blocking(move || {
                write_nocloud_iso_pure(&out_iso, &user_data, &meta_data)
            })
            .await
            .map_err(|e| PlatformError::Other(e.to_string()))?
        }

        async fn decompress_zstd_sparse(
            &self,
            src: &Path,
            dst: &Path,
            window_log: u32,
            max_bytes: u64,
        ) -> PlatformResult<u64> {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let zstd_bin = resolve_windows_zstd_bin();
            let mut child = tokio::process::Command::new(zstd_bin)
                .arg("-d")
                .arg(format!("--long={window_log}"))
                .arg("--stdout")
                .arg(src)
                .creation_flags(CREATE_NO_WINDOW)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()?;
            let mut stdout = child
                .stdout
                .take()
                .ok_or_else(|| PlatformError::Other("missing zstd stdout".into()))?;
            let mut dst_file = OpenOptions::new()
                .create(true)
                .truncate(true)
                .write(true)
                .open(dst)?;
            let mut buf = vec![0u8; 64 * 1024];
            let mut total: u64 = 0;
            loop {
                let n = stdout.read(&mut buf).await?;
                if n == 0 {
                    break;
                }
                total = total.saturating_add(n as u64);
                if total > max_bytes {
                    let _ = child.kill().await;
                    drop(dst_file);
                    let _ = tokio::fs::remove_file(dst).await;
                    return Err(PlatformError::ResourceLimit(
                        "zstd output exceeded max_bytes".into(),
                    ));
                }
                if buf[..n].iter().all(|&b| b == 0) {
                    dst_file.seek(SeekFrom::Current(n as i64))?;
                } else {
                    dst_file.write_all(&buf[..n])?;
                }
            }
            dst_file.set_len(total)?;
            dst_file.sync_all()?;
            let out = child.wait_with_output().await?;
            if !out.status.success() {
                return Err(PlatformError::Other("zstd.exe failed".into()));
            }
            Ok(total)
        }

        async fn create_zip_0600(
            &self,
            entries: &[ArchiveEntrySpec],
            out_zip: &Path,
        ) -> PlatformResult<()> {
            for entry in entries {
                validate_archive_member_path(&entry.archive_path)?;
            }
            let entries = entries.to_vec();
            let out_zip = out_zip.to_path_buf();
            tokio::task::spawn_blocking(move || -> PlatformResult<()> {
                let mut out = File::create(&out_zip)?;
                let mut cd = Vec::new();
                let mut offset: u32 = 0;
                let count = entries.len() as u16;
                for entry in &entries {
                    let data = std::fs::read(&entry.source_path)?;
                    let uncomp = data.len() as u32;
                    let mut crc = Crc32::new();
                    crc.update(&data);
                    let crc_val = crc.finalize();
                    let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
                    enc.write_all(&data)?;
                    let comp = enc.finish()?;
                    let comp_size = comp.len() as u32;
                    let name = entry.archive_path.as_bytes();
                    let name_len = name.len() as u16;

                    let local_off = offset;
                    let mut lfh = Vec::new();
                    lfh.extend_from_slice(&0x0403_4B50u32.to_le_bytes());
                    lfh.extend_from_slice(&20u16.to_le_bytes());
                    lfh.extend_from_slice(&0x0800u16.to_le_bytes());
                    lfh.extend_from_slice(&8u16.to_le_bytes());
                    lfh.extend_from_slice(&0u32.to_le_bytes());
                    lfh.extend_from_slice(&crc_val.to_le_bytes());
                    lfh.extend_from_slice(&comp_size.to_le_bytes());
                    lfh.extend_from_slice(&uncomp.to_le_bytes());
                    lfh.extend_from_slice(&name_len.to_le_bytes());
                    lfh.extend_from_slice(&0u16.to_le_bytes());
                    lfh.extend_from_slice(name);
                    out.write_all(&lfh)?;
                    out.write_all(&comp)?;
                    offset += lfh.len() as u32 + comp_size;

                    cd.extend_from_slice(&0x0201_4B50u32.to_le_bytes());
                    cd.extend_from_slice(&20u16.to_le_bytes());
                    cd.extend_from_slice(&20u16.to_le_bytes());
                    cd.extend_from_slice(&0x0800u16.to_le_bytes());
                    cd.extend_from_slice(&8u16.to_le_bytes());
                    cd.extend_from_slice(&0u32.to_le_bytes());
                    cd.extend_from_slice(&crc_val.to_le_bytes());
                    cd.extend_from_slice(&comp_size.to_le_bytes());
                    cd.extend_from_slice(&uncomp.to_le_bytes());
                    cd.extend_from_slice(&name_len.to_le_bytes());
                    cd.extend_from_slice(&[0u8; 12]);
                    cd.extend_from_slice(&local_off.to_le_bytes());
                    cd.extend_from_slice(name);
                }
                let cd_off = offset;
                out.write_all(&cd)?;
                let mut eocd = Vec::new();
                eocd.extend_from_slice(&0x0605_4B50u32.to_le_bytes());
                eocd.extend_from_slice(&0u32.to_le_bytes());
                eocd.extend_from_slice(&count.to_le_bytes());
                eocd.extend_from_slice(&count.to_le_bytes());
                eocd.extend_from_slice(&(cd.len() as u32).to_le_bytes());
                eocd.extend_from_slice(&cd_off.to_le_bytes());
                eocd.extend_from_slice(&0u16.to_le_bytes());
                out.write_all(&eocd)?;
                out.sync_all()?;
                Ok(())
            })
            .await
            .map_err(|e| PlatformError::Other(e.to_string()))?
        }

        async fn extract_archive_safe(
            &self,
            src: &Path,
            dst: &Path,
            timeout_secs: u64,
        ) -> PlatformResult<Vec<PathBuf>> {
            let src = src.to_path_buf();
            let dst = dst.to_path_buf();
            let timeout = Duration::from_secs(if timeout_secs == 0 { 600 } else { timeout_secs });
            tokio::time::timeout(
                timeout,
                tokio::task::spawn_blocking(move || -> PlatformResult<Vec<PathBuf>> {
                    let bytes = std::fs::read(&src)?;
                    let eocd = bytes
                        .windows(4)
                        .rposition(|w| w == [0x50, 0x4B, 0x05, 0x06])
                        .ok_or_else(|| PlatformError::InvalidInput("missing zip EOCD".into()))?;
                    let total = u16::from_le_bytes([bytes[eocd + 10], bytes[eocd + 11]]) as usize;
                    let mut cur = u32::from_le_bytes([
                        bytes[eocd + 16],
                        bytes[eocd + 17],
                        bytes[eocd + 18],
                        bytes[eocd + 19],
                    ]) as usize;
                    std::fs::create_dir_all(&dst)?;
                    let mut extracted = Vec::new();
                    for _ in 0..total {
                        if cur + 46 > bytes.len() || &bytes[cur..cur + 4] != b"PK\x01\x02" {
                            return Err(PlatformError::InvalidInput(
                                "invalid zip central directory header".into(),
                            ));
                        }
                        let method = u16::from_le_bytes([bytes[cur + 10], bytes[cur + 11]]);
                        let expected_crc = u32::from_le_bytes([
                            bytes[cur + 16],
                            bytes[cur + 17],
                            bytes[cur + 18],
                            bytes[cur + 19],
                        ]);
                        let comp_size = u32::from_le_bytes([
                            bytes[cur + 20],
                            bytes[cur + 21],
                            bytes[cur + 22],
                            bytes[cur + 23],
                        ]) as usize;
                        let name_len =
                            u16::from_le_bytes([bytes[cur + 28], bytes[cur + 29]]) as usize;
                        let extra_len =
                            u16::from_le_bytes([bytes[cur + 30], bytes[cur + 31]]) as usize;
                        let comment_len =
                            u16::from_le_bytes([bytes[cur + 32], bytes[cur + 33]]) as usize;
                        let ext_attrs = u32::from_le_bytes([
                            bytes[cur + 38],
                            bytes[cur + 39],
                            bytes[cur + 40],
                            bytes[cur + 41],
                        ]);
                        let local_off = u32::from_le_bytes([
                            bytes[cur + 42],
                            bytes[cur + 43],
                            bytes[cur + 44],
                            bytes[cur + 45],
                        ]) as usize;
                        let name = std::str::from_utf8(&bytes[cur + 46..cur + 46 + name_len])
                            .map_err(|_| PlatformError::InvalidInput("non-UTF-8 member".into()))?;
                        let unix_mode = (ext_attrs >> 16) & 0o170000;
                        let win_reparse = (ext_attrs & 0x0400) != 0;
                        if unix_mode == 0o120000 || win_reparse {
                            return Err(PlatformError::InvalidInput(format!(
                                "symlinks/reparse points rejected in safe extraction: {name}"
                            )));
                        }
                        validate_archive_member_path(name.trim_end_matches('/'))?;
                        let ln = u16::from_le_bytes([bytes[local_off + 26], bytes[local_off + 27]])
                            as usize;
                        let le = u16::from_le_bytes([bytes[local_off + 28], bytes[local_off + 29]])
                            as usize;
                        let data_start = local_off + 30 + ln + le;
                        let out_path = dst.join(name.trim_end_matches('/'));
                        if name.ends_with('/') {
                            std::fs::create_dir_all(&out_path)?;
                        } else {
                            if let Some(p) = out_path.parent() {
                                std::fs::create_dir_all(p)?;
                            }
                            let payload = match method {
                                0 => bytes[data_start..data_start + comp_size].to_vec(),
                                8 => {
                                    let mut dec = DeflateDecoder::new(
                                        &bytes[data_start..data_start + comp_size],
                                    );
                                    let mut out = Vec::new();
                                    dec.read_to_end(&mut out)?;
                                    out
                                }
                                other => {
                                    return Err(PlatformError::InvalidInput(format!(
                                        "unsupported zip method: {other}"
                                    )));
                                }
                            };
                            let mut crc = Crc32::new();
                            crc.update(&payload);
                            if crc.finalize() != expected_crc {
                                return Err(PlatformError::VerifyFailed(format!(
                                    "zip CRC-32 mismatch for {name}"
                                )));
                            }
                            std::fs::write(&out_path, payload)?;
                            extracted.push(out_path);
                        }
                        cur += 46 + name_len + extra_len + comment_len;
                    }
                    Ok(extracted)
                }),
            )
            .await
            .map_err(|_| PlatformError::Timeout(timeout.as_millis() as u64))?
            .map_err(|e| PlatformError::Other(e.to_string()))?
        }
    }
}

#[cfg(target_os = "windows")]
pub use win::WindowsArchiveAndIsoTooling;
