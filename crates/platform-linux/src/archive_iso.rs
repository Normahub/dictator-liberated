//! Contract 2.6: Linux archive, zstd sparse decompression, 0600 zip creation, safe extraction & NoCloud ISO9660 tooling.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use async_trait::async_trait;
use crc32fast::Hasher as Crc32;
use flate2::read::{DeflateDecoder, GzDecoder};
use flate2::write::DeflateEncoder;
use flate2::Compression;
use dictator_liberated_platform_common::iso9660::write_nocloud_seed_iso;
use dictator_liberated_platform_common::{
    validate_archive_member_path, ArchiveAndIsoTooling, ArchiveEntrySpec, PlatformError,
    PlatformResult,
};
use tokio::io::AsyncReadExt;

#[derive(Debug, Default, Clone)]
pub struct LinuxArchiveAndIsoTooling;

/// Pure-Rust ISO-9660 + Rock Ridge `NM` NoCloud seed image writer (`cidata` volume label).
pub fn write_nocloud_iso_pure(
    out_iso: &Path,
    user_data: &[u8],
    meta_data: &[u8],
) -> PlatformResult<()> {
    write_nocloud_seed_iso(out_iso, user_data, meta_data)
}

fn find_tool(names: &[&str]) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for name in names {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn create_zip_0600_sync(entries: &[ArchiveEntrySpec], out_zip: &Path) -> PlatformResult<()> {
    for entry in entries {
        validate_archive_member_path(&entry.archive_path)?;
    }
    if let Some(parent) = out_zip.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let mut out = OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .mode(0o600)
        .open(out_zip)?;

    struct CentralEntry {
        name: Vec<u8>,
        crc32: u32,
        comp_size: u32,
        uncomp_size: u32,
        local_offset: u32,
        method: u16,
    }

    let mut central_dir = Vec::new();
    let mut offset: u32 = 0;

    for entry in entries {
        let data = std::fs::read(&entry.source_path)?;
        let uncomp_size = u32::try_from(data.len()).map_err(|_| {
            PlatformError::ResourceLimit("zip entry exceeds 4 GiB ZIP32 limit".into())
        })?;
        let mut crc_hasher = Crc32::new();
        crc_hasher.update(&data);
        let crc32 = crc_hasher.finalize();

        let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(&data)?;
        let deflated = encoder.finish()?;
        let (method, payload) = if deflated.len() < data.len() {
            (8u16, deflated)
        } else {
            (0u16, data)
        };
        let comp_size = payload.len() as u32;
        let name = entry.archive_path.as_bytes().to_vec();
        let name_len = name.len() as u16;

        let local_offset = offset;
        let mut lfh = Vec::with_capacity(30 + name.len());
        lfh.extend_from_slice(&0x0403_4B50u32.to_le_bytes());
        lfh.extend_from_slice(&20u16.to_le_bytes()); // version needed
        lfh.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 flag
        lfh.extend_from_slice(&method.to_le_bytes());
        lfh.extend_from_slice(&0u16.to_le_bytes()); // mod time
        lfh.extend_from_slice(&0x5421u16.to_le_bytes()); // mod date
        lfh.extend_from_slice(&crc32.to_le_bytes());
        lfh.extend_from_slice(&comp_size.to_le_bytes());
        lfh.extend_from_slice(&uncomp_size.to_le_bytes());
        lfh.extend_from_slice(&name_len.to_le_bytes());
        lfh.extend_from_slice(&0u16.to_le_bytes()); // extra len
        lfh.extend_from_slice(&name);

        out.write_all(&lfh)?;
        out.write_all(&payload)?;
        offset = offset
            .checked_add(lfh.len() as u32 + comp_size)
            .ok_or_else(|| PlatformError::ResourceLimit("zip offset overflow".into()))?;

        central_dir.push(CentralEntry {
            name,
            crc32,
            comp_size,
            uncomp_size,
            local_offset,
            method,
        });
    }

    let cd_offset = offset;
    let mut cd_bytes = Vec::new();
    for ce in &central_dir {
        let name_len = ce.name.len() as u16;
        cd_bytes.extend_from_slice(&0x0201_4B50u32.to_le_bytes());
        cd_bytes.extend_from_slice(&0x031Eu16.to_le_bytes()); // version made by (Unix)
        cd_bytes.extend_from_slice(&20u16.to_le_bytes()); // version needed
        cd_bytes.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 flag
        cd_bytes.extend_from_slice(&ce.method.to_le_bytes());
        cd_bytes.extend_from_slice(&0u16.to_le_bytes());
        cd_bytes.extend_from_slice(&0x5421u16.to_le_bytes());
        cd_bytes.extend_from_slice(&ce.crc32.to_le_bytes());
        cd_bytes.extend_from_slice(&ce.comp_size.to_le_bytes());
        cd_bytes.extend_from_slice(&ce.uncomp_size.to_le_bytes());
        cd_bytes.extend_from_slice(&name_len.to_le_bytes());
        cd_bytes.extend_from_slice(&0u16.to_le_bytes()); // extra len
        cd_bytes.extend_from_slice(&0u16.to_le_bytes()); // comment len
        cd_bytes.extend_from_slice(&0u16.to_le_bytes()); // disk start
        cd_bytes.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
        cd_bytes.extend_from_slice(&(0o100600u32 << 16).to_le_bytes()); // external attrs (0600)
        cd_bytes.extend_from_slice(&ce.local_offset.to_le_bytes());
        cd_bytes.extend_from_slice(&ce.name);
    }
    out.write_all(&cd_bytes)?;

    let count = central_dir.len() as u16;
    let mut eocd = Vec::with_capacity(22);
    eocd.extend_from_slice(&0x0605_4B50u32.to_le_bytes());
    eocd.extend_from_slice(&0u16.to_le_bytes());
    eocd.extend_from_slice(&0u16.to_le_bytes());
    eocd.extend_from_slice(&count.to_le_bytes());
    eocd.extend_from_slice(&count.to_le_bytes());
    eocd.extend_from_slice(&(cd_bytes.len() as u32).to_le_bytes());
    eocd.extend_from_slice(&cd_offset.to_le_bytes());
    eocd.extend_from_slice(&0u16.to_le_bytes());
    out.write_all(&eocd)?;
    out.sync_all()?;
    Ok(())
}

fn read_u16_le(slice: &[u8]) -> u16 {
    u16::from_le_bytes([slice[0], slice[1]])
}

fn read_u32_le(slice: &[u8]) -> u32 {
    u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]])
}

fn extract_zip_safe_sync(src: &Path, dst: &Path) -> PlatformResult<Vec<PathBuf>> {
    let bytes = std::fs::read(src)?;
    if bytes.len() < 22 {
        return Err(PlatformError::InvalidInput("truncated zip archive".into()));
    }
    let eocd_pos = bytes
        .windows(4)
        .rposition(|w| w == [0x50, 0x4B, 0x05, 0x06])
        .ok_or_else(|| PlatformError::InvalidInput("zip EOCD signature not found".into()))?;
    if eocd_pos + 22 > bytes.len() {
        return Err(PlatformError::InvalidInput("corrupt zip EOCD".into()));
    }
    let total_entries = read_u16_le(&bytes[eocd_pos + 10..eocd_pos + 12]) as usize;
    let cd_offset = read_u32_le(&bytes[eocd_pos + 16..eocd_pos + 20]) as usize;

    std::fs::create_dir_all(dst)?;
    let mut cursor = cd_offset;
    let mut extracted = Vec::new();

    for _ in 0..total_entries {
        if cursor + 46 > bytes.len() || &bytes[cursor..cursor + 4] != b"PK\x01\x02" {
            return Err(PlatformError::InvalidInput(
                "invalid zip central directory header".into(),
            ));
        }
        let method = read_u16_le(&bytes[cursor + 10..cursor + 12]);
        let expected_crc = read_u32_le(&bytes[cursor + 16..cursor + 20]);
        let comp_size = read_u32_le(&bytes[cursor + 20..cursor + 24]) as usize;
        let name_len = read_u16_le(&bytes[cursor + 28..cursor + 30]) as usize;
        let extra_len = read_u16_le(&bytes[cursor + 30..cursor + 32]) as usize;
        let comment_len = read_u16_le(&bytes[cursor + 32..cursor + 34]) as usize;
        let ext_attrs = read_u32_le(&bytes[cursor + 38..cursor + 42]);
        let local_offset = read_u32_le(&bytes[cursor + 42..cursor + 46]) as usize;

        let name_start = cursor + 46;
        let name_end = name_start + name_len;
        if name_end + extra_len + comment_len > bytes.len() {
            return Err(PlatformError::InvalidInput(
                "truncated zip entry name".into(),
            ));
        }
        let member_name = std::str::from_utf8(&bytes[name_start..name_end])
            .map_err(|_| PlatformError::InvalidInput("non-UTF-8 archive member path".into()))?;
        let unix_mode = (ext_attrs >> 16) & 0o170000;
        if unix_mode == 0o120000 {
            return Err(PlatformError::InvalidInput(format!(
                "symlinks are rejected in safe extraction: {member_name}"
            )));
        }

        let trimmed_dir = member_name.trim_end_matches('/');
        if !trimmed_dir.is_empty() {
            validate_archive_member_path(trimmed_dir)?;
        } else {
            validate_archive_member_path(member_name)?;
        }

        if local_offset + 30 > bytes.len()
            || &bytes[local_offset..local_offset + 4] != b"PK\x03\x04"
        {
            return Err(PlatformError::InvalidInput(
                "invalid zip local file header".into(),
            ));
        }
        let l_name_len = read_u16_le(&bytes[local_offset + 26..local_offset + 28]) as usize;
        let l_extra_len = read_u16_le(&bytes[local_offset + 28..local_offset + 30]) as usize;
        let data_start = local_offset + 30 + l_name_len + l_extra_len;
        let data_end = data_start + comp_size;
        if data_end > bytes.len() {
            return Err(PlatformError::InvalidInput(
                "truncated zip entry data".into(),
            ));
        }

        let out_path = dst.join(trimmed_dir);
        if member_name.ends_with('/') {
            std::fs::create_dir_all(&out_path)?;
        } else {
            if let Some(parent) = out_path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let payload = match method {
                0 => bytes[data_start..data_end].to_vec(),
                8 => {
                    let mut dec = DeflateDecoder::new(&bytes[data_start..data_end]);
                    let mut buf = Vec::new();
                    dec.read_to_end(&mut buf)?;
                    buf
                }
                other => {
                    return Err(PlatformError::InvalidInput(format!(
                        "unsupported zip compression method: {other}"
                    )))
                }
            };
            let mut crc_hasher = Crc32::new();
            crc_hasher.update(&payload);
            if crc_hasher.finalize() != expected_crc {
                return Err(PlatformError::VerifyFailed(format!(
                    "zip CRC-32 mismatch for {member_name}"
                )));
            }
            let mut f = OpenOptions::new()
                .create(true)
                .truncate(true)
                .write(true)
                .mode(0o600)
                .open(&out_path)?;
            f.write_all(&payload)?;
            extracted.push(out_path);
        }

        cursor = name_end + extra_len + comment_len;
    }

    Ok(extracted)
}

fn parse_octal(field: &[u8]) -> u64 {
    let s = std::str::from_utf8(field)
        .unwrap_or("")
        .trim_matches(|c: char| c == '\0' || c == ' ');
    u64::from_str_radix(s, 8).unwrap_or(0)
}

fn extract_tar_stream_safe(mut reader: impl Read, dst: &Path) -> PlatformResult<Vec<PathBuf>> {
    std::fs::create_dir_all(dst)?;
    let mut header = [0u8; 512];
    let mut extracted = Vec::new();
    let mut pax_next_path: Option<String> = None;

    loop {
        match reader.read_exact(&mut header) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(PlatformError::Io(e)),
        }
        if header.iter().all(|&b| b == 0) {
            break;
        }
        let typeflag = header[156];
        let size = parse_octal(&header[124..136]);

        let raw_name = std::str::from_utf8(&header[0..100])
            .map_err(|_| PlatformError::InvalidInput("non-UTF-8 tar member name".into()))?
            .trim_end_matches('\0');
        let raw_prefix = std::str::from_utf8(&header[345..500])
            .unwrap_or("")
            .trim_end_matches('\0');
        let full_name = if let Some(pax_p) = pax_next_path.take() {
            pax_p
        } else if raw_prefix.is_empty() {
            raw_name.to_string()
        } else {
            format!("{raw_prefix}/{raw_name}")
        };

        let mut data = vec![0u8; size as usize];
        reader.read_exact(&mut data)?;
        let pad = (512 - (size % 512)) % 512;
        if pad > 0 {
            let mut skip = vec![0u8; pad as usize];
            reader.read_exact(&mut skip)?;
        }

        if typeflag == b'L' {
            pax_next_path = Some(
                String::from_utf8_lossy(&data)
                    .trim_end_matches('\0')
                    .to_string(),
            );
            continue;
        }
        if typeflag == b'x' || typeflag == b'g' {
            continue;
        }
        if typeflag == b'K' {
            // GNU long linkname: reject if associated with link entries; skip metadata only safely.
            continue;
        }
        if typeflag == b'1'
            || typeflag == b'2'
            || typeflag == b'3'
            || typeflag == b'4'
            || typeflag == b'6'
        {
            return Err(PlatformError::InvalidInput(format!(
                "symlinks, hardlinks, and special devices rejected in safe archive extraction: {full_name}"
            )));
        }

        let trimmed = full_name.trim_start_matches("./");
        let check_path = trimmed.trim_end_matches('/');
        if check_path.is_empty() {
            if trimmed == "./" || trimmed.is_empty() {
                continue;
            }
            validate_archive_member_path(trimmed)?;
        } else {
            validate_archive_member_path(check_path)?;
        }

        let out_path = dst.join(check_path);
        if typeflag == b'5' || full_name.ends_with('/') {
            std::fs::create_dir_all(&out_path)?;
        } else {
            if let Some(parent) = out_path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut f = OpenOptions::new()
                .create(true)
                .truncate(true)
                .write(true)
                .mode(0o600)
                .open(&out_path)?;
            f.write_all(&data)?;
            extracted.push(out_path);
        }
    }

    Ok(extracted)
}

#[async_trait]
impl ArchiveAndIsoTooling for LinuxArchiveAndIsoTooling {
    async fn build_nocloud_iso(
        &self,
        out_iso: &Path,
        user_data: &[u8],
        meta_data: &[u8],
    ) -> PlatformResult<()> {
        let out_iso_owned = out_iso.to_path_buf();
        let user_data_owned = user_data.to_vec();
        let meta_data_owned = meta_data.to_vec();

        // Native pure-Rust ISO-9660 + Rock Ridge writer (zero external xorriso/genisoimage/mkisofs dependency).
        tokio::task::spawn_blocking(move || {
            write_nocloud_seed_iso(&out_iso_owned, &user_data_owned, &meta_data_owned)
        })
        .await
        .map_err(|e| PlatformError::Other(format!("blocking ISO build failed: {e}")))?
    }

    async fn decompress_zstd_sparse(
        &self,
        src: &Path,
        dst: &Path,
        window_log: u32,
        max_bytes: u64,
    ) -> PlatformResult<u64> {
        let zstd_bin = find_tool(&["zstd"])
            .ok_or_else(|| PlatformError::NotFound("zstd binary not found in PATH".into()))?;
        if let Some(parent) = dst.parent() {
            if !parent.as_os_str().is_empty() {
                tokio::fs::create_dir_all(parent).await?;
            }
        }
        let mut child = tokio::process::Command::new(zstd_bin)
            .arg("-d")
            .arg(format!("--long={window_log}"))
            .arg("--stdout")
            .arg(src)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;

        let mut stdout = child
            .stdout
            .take()
            .ok_or_else(|| PlatformError::Other("missing zstd stdout pipe".into()))?;

        let mut dst_file = OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .mode(0o600)
            .open(dst)?;

        let mut buf = vec![0u8; 64 * 1024];
        let mut total_written: u64 = 0;

        loop {
            let n = stdout.read(&mut buf).await?;
            if n == 0 {
                break;
            }
            total_written = total_written.saturating_add(n as u64);
            if total_written > max_bytes {
                let _ = child.kill().await;
                drop(dst_file);
                let _ = tokio::fs::remove_file(dst).await;
                return Err(PlatformError::ResourceLimit(format!(
                    "zstd output exceeded max_bytes ({max_bytes})"
                )));
            }
            let chunk = &buf[..n];
            if chunk.iter().all(|&b| b == 0) {
                dst_file.seek(SeekFrom::Current(n as i64))?;
            } else {
                dst_file.write_all(chunk)?;
            }
        }

        dst_file.set_len(total_written)?;
        dst_file.sync_all()?;

        let output = child.wait_with_output().await?;
        if !output.status.success() {
            let _ = tokio::fs::remove_file(dst).await;
            return Err(PlatformError::Other(format!(
                "zstd decompression failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        Ok(total_written)
    }

    async fn create_zip_0600(
        &self,
        entries: &[ArchiveEntrySpec],
        out_zip: &Path,
    ) -> PlatformResult<()> {
        let entries = entries.to_vec();
        let out_zip = out_zip.to_path_buf();
        tokio::task::spawn_blocking(move || create_zip_0600_sync(&entries, &out_zip))
            .await
            .map_err(|e| PlatformError::Other(format!("blocking zip creation failed: {e}")))?
    }

    async fn extract_archive_safe(
        &self,
        src: &Path,
        dst: &Path,
        timeout_secs: u64,
    ) -> PlatformResult<Vec<PathBuf>> {
        let src_owned = src.to_path_buf();
        let dst_owned = dst.to_path_buf();
        let effective_timeout = if timeout_secs == 0 { 600 } else { timeout_secs };
        let name_lower = src
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();

        let fut = async move {
            if name_lower.ends_with(".zip") {
                tokio::task::spawn_blocking(move || extract_zip_safe_sync(&src_owned, &dst_owned))
                    .await
                    .map_err(|e| PlatformError::Other(format!("zip extract task failed: {e}")))?
            } else if name_lower.ends_with(".tar") {
                tokio::task::spawn_blocking(move || {
                    let f = File::open(&src_owned)?;
                    extract_tar_stream_safe(f, &dst_owned)
                })
                .await
                .map_err(|e| PlatformError::Other(format!("tar extract task failed: {e}")))?
            } else if name_lower.ends_with(".tar.gz") || name_lower.ends_with(".tgz") {
                tokio::task::spawn_blocking(move || {
                    let f = File::open(&src_owned)?;
                    let gz = GzDecoder::new(f);
                    extract_tar_stream_safe(gz, &dst_owned)
                })
                .await
                .map_err(|e| PlatformError::Other(format!("tar.gz extract task failed: {e}")))?
            } else if name_lower.ends_with(".tar.zst") || name_lower.ends_with(".tzst") {
                let zstd_bin = find_tool(&["zstd"]).ok_or_else(|| {
                    PlatformError::NotFound("zstd binary not found in PATH for tar.zst".into())
                })?;
                tokio::task::spawn_blocking(move || -> PlatformResult<Vec<PathBuf>> {
                    let mut child = std::process::Command::new(zstd_bin)
                        .args(["-d", "--stdout"])
                        .arg(&src_owned)
                        .stdin(Stdio::null())
                        .stdout(Stdio::piped())
                        .stderr(Stdio::piped())
                        .spawn()?;
                    let stdout = child
                        .stdout
                        .take()
                        .ok_or_else(|| PlatformError::Other("missing zstd stdout stream".into()))?;
                    let res = extract_tar_stream_safe(stdout, &dst_owned);
                    let out = child.wait_with_output()?;
                    let extracted = res?;
                    if !out.status.success() {
                        return Err(PlatformError::Other(format!(
                            "zstd decompression failed during tar.zst extraction: {}",
                            String::from_utf8_lossy(&out.stderr).trim()
                        )));
                    }
                    Ok(extracted)
                })
                .await
                .map_err(|e| PlatformError::Other(format!("tar.zst extract task failed: {e}")))?
            } else {
                Err(PlatformError::InvalidInput(format!(
                    "unsupported archive extension: {}",
                    src_owned.display()
                )))
            }
        };

        tokio::time::timeout(Duration::from_secs(effective_timeout), fut)
            .await
            .map_err(|_| PlatformError::Timeout(effective_timeout.saturating_mul(1000)))?
    }
}
