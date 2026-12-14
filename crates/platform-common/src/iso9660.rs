//! Pure-Rust ISO-9660 + Rock Ridge `NM` NoCloud seed image writer (`cidata` volume label).
//!
//! Eliminates external `xorriso` / `genisoimage` / `mkisofs` dependencies on both Linux and Windows.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;

use crate::error::{PlatformError, PlatformResult};

const ISO_SECTOR: usize = 2048;

fn write_both_endian_u16(buf: &mut [u8], val: u16) {
    buf[0..2].copy_from_slice(&val.to_le_bytes());
    buf[2..4].copy_from_slice(&val.to_be_bytes());
}

fn write_both_endian_u32(buf: &mut [u8], val: u32) {
    buf[0..4].copy_from_slice(&val.to_le_bytes());
    buf[4..8].copy_from_slice(&val.to_be_bytes());
}

fn build_dir_record(
    extent_lba: u32,
    data_len: u32,
    is_dir: bool,
    iso_ident: &[u8],
    rock_ridge_name: Option<&[u8]>,
) -> Vec<u8> {
    let mut rec = Vec::with_capacity(64);
    rec.push(0); // placeholder length
    rec.push(0); // extended attribute record length
    rec.extend_from_slice(&[0; 8]);
    write_both_endian_u32(&mut rec[2..10], extent_lba);
    rec.extend_from_slice(&[0; 8]);
    write_both_endian_u32(&mut rec[10..18], data_len);
    // Recording date/time: 2026-01-01 00:00:00 UTC
    rec.extend_from_slice(&[126, 1, 1, 0, 0, 0, 0]);
    rec.push(if is_dir { 0x02 } else { 0x00 }); // file flags
    rec.push(0); // file unit size
    rec.push(0); // interleave gap
    rec.extend_from_slice(&[0; 4]);
    let vol_seq_pos = rec.len() - 4;
    write_both_endian_u16(&mut rec[vol_seq_pos..vol_seq_pos + 4], 1);
    rec.push(iso_ident.len() as u8);
    rec.extend_from_slice(iso_ident);
    if iso_ident.len().is_multiple_of(2) {
        rec.push(0); // padding so system use starts on even offset
    }

    // Minimal Rock Ridge NM entry so Linux mounts exact lowercase `user-data` / `meta-data`.
    if let Some(rr_name) = rock_ridge_name {
        let nm_len = 5 + rr_name.len();
        rec.push(b'N');
        rec.push(b'M');
        rec.push(nm_len as u8);
        rec.push(1); // version
        rec.push(0); // flags
        rec.extend_from_slice(rr_name);
    }

    if rec.len() % 2 != 0 {
        rec.push(0);
    }
    rec[0] = rec.len() as u8;
    rec
}

/// Builds a complete ISO-9660 + Rock Ridge `NM` NoCloud seed image in memory.
pub fn build_nocloud_seed_iso_bytes(
    user_data: &[u8],
    meta_data: &[u8],
) -> PlatformResult<Vec<u8>> {
    let root_lba: u32 = 20;
    let user_sectors = user_data.len().div_ceil(ISO_SECTOR).max(1) as u32;
    let meta_sectors = meta_data.len().div_ceil(ISO_SECTOR).max(1) as u32;
    let user_lba = root_lba + 1;
    let meta_lba = user_lba + user_sectors;
    let total_sectors = meta_lba + meta_sectors;

    let mut root_dir = Vec::new();
    root_dir.extend_from_slice(&build_dir_record(
        root_lba,
        ISO_SECTOR as u32,
        true,
        &[0],
        None,
    ));
    root_dir.extend_from_slice(&build_dir_record(
        root_lba,
        ISO_SECTOR as u32,
        true,
        &[1],
        None,
    ));
    root_dir.extend_from_slice(&build_dir_record(
        user_lba,
        user_data.len() as u32,
        false,
        b"USERDATA;1",
        Some(b"user-data"),
    ));
    root_dir.extend_from_slice(&build_dir_record(
        meta_lba,
        meta_data.len() as u32,
        false,
        b"METADATA;1",
        Some(b"meta-data"),
    ));
    if root_dir.len() > ISO_SECTOR {
        return Err(PlatformError::ResourceLimit(
            "root directory exceeded single ISO sector".into(),
        ));
    }
    root_dir.resize(ISO_SECTOR, 0);

    let mut image = vec![0u8; (total_sectors as usize) * ISO_SECTOR];

    // Primary Volume Descriptor at LBA 16
    let pvd = &mut image[16 * ISO_SECTOR..17 * ISO_SECTOR];
    pvd[0] = 1; // Primary Volume Descriptor
    pvd[1..6].copy_from_slice(b"CD001");
    pvd[6] = 1; // Version
    pvd[8..40].fill(b' '); // System Identifier
    pvd[40..72].fill(b' ');
    pvd[40..46].copy_from_slice(b"cidata");
    write_both_endian_u32(&mut pvd[80..88], total_sectors);
    write_both_endian_u16(&mut pvd[120..124], 1); // Volume set size
    write_both_endian_u16(&mut pvd[124..128], 1); // Volume sequence number
    write_both_endian_u16(&mut pvd[128..132], ISO_SECTOR as u16); // Logical block size
    write_both_endian_u32(&mut pvd[132..140], 10); // Path table size
    pvd[140..144].copy_from_slice(&18u32.to_le_bytes()); // L-table LBA
    pvd[148..152].copy_from_slice(&19u32.to_be_bytes()); // M-table LBA
    let root_rec = build_dir_record(root_lba, ISO_SECTOR as u32, true, &[0], None);
    pvd[156..156 + root_rec.len()].copy_from_slice(&root_rec);
    pvd[881] = 1; // File structure version

    // Volume Descriptor Set Terminator at LBA 17
    let term = &mut image[17 * ISO_SECTOR..18 * ISO_SECTOR];
    term[0] = 255;
    term[1..6].copy_from_slice(b"CD001");
    term[6] = 1;

    // L-Path Table at LBA 18
    let lpt = &mut image[18 * ISO_SECTOR..19 * ISO_SECTOR];
    lpt[0] = 1;
    lpt[2..6].copy_from_slice(&root_lba.to_le_bytes());
    lpt[6..8].copy_from_slice(&1u16.to_le_bytes());

    // M-Path Table at LBA 19
    let mpt = &mut image[19 * ISO_SECTOR..20 * ISO_SECTOR];
    mpt[0] = 1;
    mpt[2..6].copy_from_slice(&root_lba.to_be_bytes());
    mpt[6..8].copy_from_slice(&1u16.to_be_bytes());

    // Root Directory at LBA 20
    image[20 * ISO_SECTOR..21 * ISO_SECTOR].copy_from_slice(&root_dir);

    // user-data payload
    let user_off = (user_lba as usize) * ISO_SECTOR;
    image[user_off..user_off + user_data.len()].copy_from_slice(user_data);

    // meta-data payload
    let meta_off = (meta_lba as usize) * ISO_SECTOR;
    image[meta_off..meta_off + meta_data.len()].copy_from_slice(meta_data);

    Ok(image)
}

/// Pure-Rust ISO-9660 NoCloud seed writer shared across Windows and Linux.
///
/// Writes with mode `0600` on Unix and fsyncs before returning.
pub fn write_nocloud_seed_iso(
    out_iso: &Path,
    user_data: &[u8],
    meta_data: &[u8],
) -> PlatformResult<()> {
    let image = build_nocloud_seed_iso_bytes(user_data, meta_data)?;

    if let Some(parent) = out_iso.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }

    let mut opts = OpenOptions::new();
    opts.create(true).truncate(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(out_iso)?;
    file.write_all(&image)?;
    file.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nocloud_seed_iso_contains_cd001_cidata_metadata_and_userdata() {
        let user_data = b"#cloud-config\nhostname: dictator-liberated-vm\n";
        let meta_data = b"instance-id: iid-test-001\nlocal-hostname: dictator-liberated-vm\n";
        let iso = build_nocloud_seed_iso_bytes(user_data, meta_data)
            .expect("ISO generation should succeed");

        assert_eq!(iso.len() % ISO_SECTOR, 0);
        // Primary Volume Descriptor magic
        assert_eq!(&iso[16 * ISO_SECTOR + 1..16 * ISO_SECTOR + 6], b"CD001");
        // Volume Descriptor Set Terminator magic
        assert_eq!(iso[17 * ISO_SECTOR], 255);
        assert_eq!(&iso[17 * ISO_SECTOR + 1..17 * ISO_SECTOR + 6], b"CD001");
        // Volume label matches CIDATA (cloud-init NoCloud label)
        let vol_id = std::str::from_utf8(&iso[16 * ISO_SECTOR + 40..16 * ISO_SECTOR + 72])
            .expect("ASCII volume ID")
            .trim();
        assert!(
            vol_id.eq_ignore_ascii_case("CIDATA"),
            "expected CIDATA volume label, got {vol_id:?}"
        );
        // Rock Ridge NM directory entries for lowercase `user-data` and `meta-data`
        let root_sector = &iso[20 * ISO_SECTOR..21 * ISO_SECTOR];
        assert!(root_sector.windows(b"user-data".len()).any(|w| w == b"user-data"));
        assert!(root_sector.windows(b"meta-data".len()).any(|w| w == b"meta-data"));
        // File payloads present
        assert!(iso.windows(user_data.len()).any(|w| w == user_data));
        assert!(iso.windows(meta_data.len()).any(|w| w == meta_data));
    }

    #[test]
    fn write_nocloud_seed_iso_writes_file_to_disk() {
        let tmp = std::env::temp_dir().join(format!(
            "dictator-liberated-iso9660-test-{}.iso",
            uuid::Uuid::new_v4()
        ));
        let user_data = b"#cloud-config\n";
        let meta_data = b"instance-id: disk-test\n";
        write_nocloud_seed_iso(&tmp, user_data, meta_data).expect("write should succeed");
        let bytes = std::fs::read(&tmp).expect("read back ISO");
        let _ = std::fs::remove_file(&tmp);

        assert_eq!(&bytes[16 * ISO_SECTOR + 1..16 * ISO_SECTOR + 6], b"CD001");
        let vol_id = std::str::from_utf8(&bytes[16 * ISO_SECTOR + 40..16 * ISO_SECTOR + 72])
            .unwrap()
            .trim();
        assert!(vol_id.eq_ignore_ascii_case("CIDATA"));
        assert!(bytes.windows(user_data.len()).any(|w| w == user_data));
        assert!(bytes.windows(meta_data.len()).any(|w| w == meta_data));
    }
}
