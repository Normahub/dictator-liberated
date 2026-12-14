//! Contract 2.5: Linux filesystem volume inspection, CoW/sparse cloning, atomic swaps, 0700/0600 ACLs, and reverse JSONL reader.

use std::ffi::{CString, OsString};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use async_trait::async_trait;
use dictator_liberated_platform_common::{
    AtomicFs, FileStamp, FsVolumeInspector, PlatformError, PlatformResult, VolumeCapabilities,
};

const FICLONE_IOCTL: libc::c_ulong = 0x4004_9409;
const SEEK_DATA: libc::c_int = 3;
const SEEK_HOLE: libc::c_int = 4;
const RENAME_EXCHANGE_FLAG: libc::c_uint = 2;
const ECRYPTFS_SUPER_MAGIC: u64 = 0xf15f;
const SPARSE_COPY_BUF_BYTES: usize = 2 * 1024 * 1024;

static TEMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Default, Clone)]
pub struct LinuxFsAndVolume;

fn path_to_cstring(path: &Path) -> PlatformResult<CString> {
    CString::new(path.as_os_str().as_bytes())
        .map_err(|_| PlatformError::InvalidInput("path contains interior NUL byte".into()))
}

fn find_existing_ancestor(path: &Path) -> PlatformResult<std::path::PathBuf> {
    let mut cur = path.to_path_buf();
    loop {
        if cur.exists() {
            return Ok(cur);
        }
        if !cur.pop() {
            return Ok(std::path::PathBuf::from("/"));
        }
    }
}

fn resolve_fs_type_from_mounts(target: &Path, mounts: &str) -> String {
    let canonical = target
        .canonicalize()
        .unwrap_or_else(|_| target.to_path_buf());
    let mut best: Option<(usize, String)> = None;
    for line in mounts.lines() {
        let mut parts = line.split_whitespace();
        let _dev = parts.next();
        let Some(mp_raw) = parts.next() else {
            continue;
        };
        let Some(fstype) = parts.next() else {
            continue;
        };
        let mp = std::path::PathBuf::from(mp_raw.replace("\\040", " "));
        if canonical.starts_with(&mp) {
            let depth = mp.as_os_str().len();
            if best.as_ref().is_none_or(|(d, _)| depth > *d) {
                best = Some((depth, fstype.to_string()));
            }
        }
    }
    best.map(|(_, fs)| fs).unwrap_or_else(|| "unknown".into())
}

fn fs_capabilities_for_type(fs_type: &str) -> (bool, bool, u64) {
    match fs_type {
        "vfat" | "msdos" => (false, false, (4u64 * 1024 * 1024 * 1024) - 1),
        "exfat" => (false, false, u64::MAX),
        "ecryptfs" => (false, true, 16u64 * 1024 * 1024 * 1024 * 1024),
        "ntfs" | "ntfs3" | "fuseblk" => (true, false, 16u64 * 1024 * 1024 * 1024 * 1024),
        "ext4" | "ext3" | "btrfs" | "xfs" | "tmpfs" | "zfs" | "f2fs" | "overlay" => {
            (true, true, 16u64 * 1024 * 1024 * 1024 * 1024)
        }
        _ => (true, true, 16u64 * 1024 * 1024 * 1024 * 1024),
    }
}

/// Returns `true` when `path` (or its nearest existing ancestor) resides on an eCryptfs mount
/// (`statfs.f_type == ECRYPTFS_SUPER_MAGIC (0xf15f)`).
#[must_use]
pub fn is_ecryptfs_path(path: &Path) -> bool {
    let Ok(target) = find_existing_ancestor(path) else {
        return false;
    };
    let Ok(c_target) = path_to_cstring(&target) else {
        return false;
    };
    // SAFETY: `statfs` initialized to zero before kernel fills it.
    let mut st: libc::statfs = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::statfs(c_target.as_ptr(), &raw mut st) };
    if rc < 0 {
        return false;
    }
    (st.f_type as u64) == ECRYPTFS_SUPER_MAGIC
}

fn sibling_temp_path(dst: &Path) -> PathBuf {
    let seq = TEMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut os = OsString::from(dst.as_os_str());
    os.push(format!(".tmp.{}.{seq}", std::process::id()));
    PathBuf::from(os)
}

struct TempFileGuard {
    path: Option<PathBuf>,
}

impl TempFileGuard {
    fn new(path: PathBuf) -> Self {
        Self { path: Some(path) }
    }

    fn defuse(&mut self) {
        self.path = None;
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if let Some(p) = self.path.take() {
            let _ = std::fs::remove_file(p);
        }
    }
}

fn sequential_copy_chunked(src: &mut File, dst: &mut File, buf: &mut [u8]) -> io::Result<()> {
    loop {
        let n = src.read(buf)?;
        if n == 0 {
            break;
        }
        dst.write_all(&buf[..n])?;
    }
    Ok(())
}

fn sync_parent_dir(dst: &Path) {
    if let Some(parent) = dst.parent() {
        if !parent.as_os_str().is_empty() {
            if let Ok(dir) = File::open(parent) {
                let _ = dir.sync_all();
            }
        }
    }
}

fn advise_dontneed(file: &File) {
    // SAFETY: `posix_fadvise` on a valid open fd with len=0 advises the kernel for the
    // entire file so large VM disk copies do not evict working RAM into swap. Best-effort.
    unsafe {
        let _ = libc::posix_fadvise(file.as_raw_fd(), 0, 0, libc::POSIX_FADV_DONTNEED);
    }
}

/// Acquires an exclusive OS-level open file description lock (`F_OFD_SETLKW`) on `path`,
/// falling back to `flock(LOCK_EX)` on older kernels that return `EINVAL`.
/// The lock is held for the lifetime of the returned `File`.
pub fn acquire_ofd_lock(path: &Path) -> PlatformResult<File> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .mode(0o600)
        .open(path)?;

    let fl = libc::flock {
        l_type: libc::F_WRLCK as libc::c_short,
        l_whence: libc::SEEK_SET as libc::c_short,
        l_start: 0,
        l_len: 0,
        l_pid: 0,
    };

    loop {
        // SAFETY: `fcntl(F_OFD_SETLKW)` with a valid open fd and initialized `libc::flock`.
        let rc = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_OFD_SETLKW, &fl) };
        if rc == 0 {
            return Ok(file);
        }
        let err = io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::EINTR) {
            continue;
        }
        if err.raw_os_error() == Some(libc::EINVAL) {
            loop {
                // SAFETY: Fallback `flock(LOCK_EX)` on valid open fd for older kernels.
                let frc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) };
                if frc == 0 {
                    return Ok(file);
                }
                let ferr = io::Error::last_os_error();
                if ferr.raw_os_error() == Some(libc::EINTR) {
                    continue;
                }
                return Err(PlatformError::Io(ferr));
            }
        }
        return Err(PlatformError::Io(err));
    }
}

pub(crate) fn sparse_copy_sync(src: &Path, dst: &Path) -> PlatformResult<()> {
    let mut src_file = File::open(src)?;
    let meta = src_file.metadata()?;
    let total_len = meta.len();

    if let Some(parent) = dst.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }

    // Write into a sibling temporary file and atomically rename on completion so `dst`
    // is never visible half-written to another thread or QEMU.
    let tmp_path = sibling_temp_path(dst);
    let mut tmp_guard = TempFileGuard::new(tmp_path.clone());

    let mut dst_file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&tmp_path)?;

    if total_len > 0 {
        let dst_is_ecryptfs = is_ecryptfs_path(&tmp_path);

        if !dst_is_ecryptfs {
            // Attempt CoW reflink first (zero-copy on btrfs/xfs).
            // SAFETY: `FICLONE` expects an open readable fd on the source and open writable fd on dst.
            let rc = unsafe { libc::ioctl(dst_file.as_raw_fd(), FICLONE_IOCTL, src_file.as_raw_fd()) };
            if rc == 0 {
                dst_file.sync_all()?;
                advise_dontneed(&src_file);
                advise_dontneed(&dst_file);
                drop(dst_file);
                std::fs::rename(&tmp_path, dst)?;
                tmp_guard.defuse();
                sync_parent_dir(dst);
                return Ok(());
            }

            // NEVER call `dst_file.set_len(total_len)` before copying (avoids pre-zeroing write amp).
            let mut offset: u64 = 0;
            let mut max_written: u64 = 0;
            let mut buf = vec![0u8; SPARSE_COPY_BUF_BYTES];
            while offset < total_len {
                // SAFETY: `lseek64` with `SEEK_DATA` on valid fd.
                let data_start = unsafe {
                    libc::lseek64(src_file.as_raw_fd(), offset as libc::off64_t, SEEK_DATA)
                };
                if data_start < 0 {
                    let err = io::Error::last_os_error();
                    if err.raw_os_error() == Some(libc::ENXIO) {
                        break;
                    }
                    // Fallback to single sequential 2 MiB buffered copy if SEEK_DATA is unsupported.
                    src_file.seek(SeekFrom::Start(0))?;
                    dst_file.seek(SeekFrom::Start(0))?;
                    if max_written > 0 {
                        dst_file.set_len(0)?;
                    }
                    sequential_copy_chunked(&mut src_file, &mut dst_file, &mut buf)?;
                    max_written = total_len;
                    break;
                }
                let data_start_u = data_start as u64;
                // SAFETY: `lseek64` with `SEEK_HOLE` on valid fd.
                let hole_start =
                    unsafe { libc::lseek64(src_file.as_raw_fd(), data_start, SEEK_HOLE) };
                let data_end_u = if hole_start < 0 {
                    total_len
                } else {
                    (hole_start as u64).min(total_len)
                };

                let mut cur = data_start_u;
                src_file.seek(SeekFrom::Start(cur))?;
                dst_file.seek(SeekFrom::Start(cur))?;
                while cur < data_end_u {
                    let to_read = ((data_end_u - cur) as usize).min(buf.len());
                    let n = src_file.read(&mut buf[..to_read])?;
                    if n == 0 {
                        break;
                    }
                    dst_file.write_all(&buf[..n])?;
                    cur += n as u64;
                }
                max_written = max_written.max(cur);
                offset = data_end_u;
            }

            // Preserve trailing sparse hole on non-eCryptfs filesystems without pre-zeroing.
            if max_written < total_len {
                dst_file.set_len(total_len)?;
            }
        } else {
            // eCryptfs does not support sparse holes or FICLONE, and `set_len` triggers 4 KiB
            // page-by-page encrypted zero-filling. Perform a single sequential 2 MiB chunked copy.
            let mut buf = vec![0u8; SPARSE_COPY_BUF_BYTES];
            sequential_copy_chunked(&mut src_file, &mut dst_file, &mut buf)?;
        }
    }

    dst_file.sync_all()?;
    advise_dontneed(&src_file);
    advise_dontneed(&dst_file);
    drop(dst_file);
    std::fs::rename(&tmp_path, dst)?;
    tmp_guard.defuse();
    sync_parent_dir(dst);
    Ok(())
}

#[async_trait]
impl FsVolumeInspector for LinuxFsAndVolume {
    async fn inspect_volume(&self, path: &Path) -> PlatformResult<VolumeCapabilities> {
        let target = find_existing_ancestor(path)?;
        let c_target = path_to_cstring(&target)?;
        // SAFETY: `statvfs` initialized to zero before kernel fills it.
        let mut vfs: libc::statvfs = unsafe { std::mem::zeroed() };
        let rc = unsafe { libc::statvfs(c_target.as_ptr(), &raw mut vfs) };
        if rc < 0 {
            return Err(PlatformError::Io(io::Error::last_os_error()));
        }

        let mounts = tokio::fs::read_to_string("/proc/mounts")
            .await
            .unwrap_or_default();
        let mut fs_type = resolve_fs_type_from_mounts(&target, &mounts);
        if is_ecryptfs_path(&target) {
            fs_type = "ecryptfs".into();
        }
        let (supports_sparse, case_sensitive, max_file_size) = fs_capabilities_for_type(&fs_type);
        let free_bytes = (vfs.f_bavail as u64).saturating_mul(vfs.f_frsize as u64);
        let writable = (vfs.f_flag & libc::ST_RDONLY) == 0;

        Ok(VolumeCapabilities {
            fs_type,
            supports_sparse,
            case_sensitive,
            max_file_size,
            writable,
            free_bytes,
            reclaimable_bytes: 0,
        })
    }
}

#[async_trait]
impl AtomicFs for LinuxFsAndVolume {
    async fn clone_cow_or_sparse(&self, src: &Path, dst: &Path) -> PlatformResult<()> {
        let src = src.to_path_buf();
        let dst = dst.to_path_buf();
        tokio::task::spawn_blocking(move || sparse_copy_sync(&src, &dst))
            .await
            .map_err(|e| PlatformError::Other(format!("blocking sparse copy failed: {e}")))?
    }

    async fn atomic_replace(&self, tmp: &Path, dst: &Path) -> PlatformResult<()> {
        let tmp = tmp.to_path_buf();
        let dst = dst.to_path_buf();
        tokio::task::spawn_blocking(move || -> PlatformResult<()> {
            if let Ok(f) = File::open(&tmp) {
                let _ = f.sync_all();
            }
            if let Some(parent) = dst.parent() {
                if !parent.as_os_str().is_empty() {
                    std::fs::create_dir_all(parent)?;
                }
            }
            std::fs::rename(&tmp, &dst)?;
            if let Some(parent) = dst.parent() {
                if let Ok(dir) = File::open(parent) {
                    let _ = dir.sync_all();
                }
            }
            Ok(())
        })
        .await
        .map_err(|e| PlatformError::Other(format!("blocking atomic_replace failed: {e}")))?
    }

    async fn atomic_swap(&self, a: &Path, b: &Path) -> PlatformResult<()> {
        let a = a.to_path_buf();
        let b = b.to_path_buf();
        tokio::task::spawn_blocking(move || -> PlatformResult<()> {
            if !a.exists() {
                return Err(PlatformError::NotFound(a.display().to_string()));
            }
            if !b.exists() {
                return Err(PlatformError::NotFound(b.display().to_string()));
            }
            let ca = path_to_cstring(&a)?;
            let cb = path_to_cstring(&b)?;
            // SAFETY: `renameat2` syscall with valid C strings and `RENAME_EXCHANGE`.
            let rc = unsafe {
                libc::syscall(
                    libc::SYS_renameat2,
                    libc::AT_FDCWD,
                    ca.as_ptr(),
                    libc::AT_FDCWD,
                    cb.as_ptr(),
                    RENAME_EXCHANGE_FLAG,
                )
            };
            if rc == 0 {
                return Ok(());
            }
            let err = io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::EINVAL) || err.raw_os_error() == Some(libc::ENOSYS)
            {
                let tmp = a.with_extension(format!("swap.{}", std::process::id()));
                std::fs::rename(&a, &tmp)?;
                if let Err(e) = std::fs::rename(&b, &a) {
                    let _ = std::fs::rename(&tmp, &a);
                    return Err(PlatformError::Io(e));
                }
                std::fs::rename(&tmp, &b)?;
                return Ok(());
            }
            Err(PlatformError::Io(err))
        })
        .await
        .map_err(|e| PlatformError::Other(format!("blocking atomic_swap failed: {e}")))?
    }

    async fn append_exclusive(&self, path: &Path, data: &[u8]) -> PlatformResult<()> {
        let path = path.to_path_buf();
        let data = data.to_vec();
        tokio::task::spawn_blocking(move || -> PlatformResult<()> {
            if let Some(parent) = path.parent() {
                if !parent.as_os_str().is_empty() {
                    std::fs::create_dir_all(parent)?;
                }
            }
            let mut file = OpenOptions::new()
                .create(true)
                .append(true)
                .mode(0o600)
                .open(&path)?;
            // SAFETY: `flock(LOCK_EX)` on valid owned fd.
            let lock_rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) };
            if lock_rc < 0 {
                return Err(PlatformError::Io(io::Error::last_os_error()));
            }
            let write_res = file.write_all(&data).and_then(|()| file.sync_all());
            // SAFETY: Release lock before dropping file.
            unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_UN) };
            write_res?;
            Ok(())
        })
        .await
        .map_err(|e| PlatformError::Other(format!("blocking append_exclusive failed: {e}")))?
    }

    async fn set_owner_only_acl(&self, path: &Path, is_dir: bool) -> PlatformResult<()> {
        let mode = if is_dir { 0o700 } else { 0o600 };
        let perms = std::fs::Permissions::from_mode(mode);
        tokio::fs::set_permissions(path, perms).await?;
        Ok(())
    }

    async fn read_jsonl_reverse_64kb(
        &self,
        path: &Path,
        max_bytes: usize,
    ) -> PlatformResult<Vec<String>> {
        let path = path.to_path_buf();
        tokio::task::spawn_blocking(move || -> PlatformResult<Vec<String>> {
            if !path.exists() {
                return Ok(Vec::new());
            }
            let mut file = File::open(&path)?;
            let total_len = file.metadata()?.len();
            if total_len == 0 {
                return Ok(Vec::new());
            }
            let cap = max_bytes.min(64 * 1024) as u64;
            let read_len = total_len.min(cap);
            let start = total_len - read_len;
            file.seek(SeekFrom::Start(start))?;
            let mut buf = vec![0u8; read_len as usize];
            file.read_exact(&mut buf)?;

            let text = String::from_utf8_lossy(&buf);
            let mut lines: Vec<&str> = text.lines().collect();
            // If we started mid-file and didn't land exactly after a newline, drop partial first line.
            if start > 0 && !lines.is_empty() {
                lines.remove(0);
            }
            Ok(lines
                .into_iter()
                .rev()
                .filter(|l| !l.trim().is_empty())
                .map(ToString::to_string)
                .collect())
        })
        .await
        .map_err(|e| PlatformError::Other(format!("blocking reverse jsonl read failed: {e}")))?
    }

    async fn file_stamp(&self, path: &Path) -> PlatformResult<FileStamp> {
        let meta = tokio::fs::metadata(path).await.map_err(|e| {
            if e.kind() == io::ErrorKind::NotFound {
                PlatformError::NotFound(path.display().to_string())
            } else {
                PlatformError::Io(e)
            }
        })?;
        let secs = u128::try_from(meta.mtime()).unwrap_or(0);
        let nsec = u128::try_from(meta.mtime_nsec()).unwrap_or(0);
        Ok(FileStamp {
            file_id: meta.ino(),
            modified_unix_ns: secs.saturating_mul(1_000_000_000).saturating_add(nsec),
            size_bytes: meta.size(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    struct TestDir(PathBuf);
    impl TestDir {
        fn new(label: &str) -> Self {
            let p = std::env::temp_dir().join(format!(
                "dictator-fs-atomic-{label}-{}-{}",
                std::process::id(),
                Uuid::new_v4()
            ));
            std::fs::create_dir_all(&p).unwrap();
            Self(p)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn ecryptfs_capabilities_disable_sparse() {
        let (supports_sparse, case_sensitive, _) = fs_capabilities_for_type("ecryptfs");
        assert!(!supports_sparse);
        assert!(case_sensitive);
    }

    #[test]
    fn sparse_copy_sync_is_atomic_and_leaves_no_partial_dst_or_tmp_on_error() {
        let dir = TestDir::new("atomic");
        let src = dir.path().join("src.img");
        let dst = dir.path().join("dst.img");

        // 1. Multi-chunk (> 2 MiB) file with leading data + sparse hole + trailing data + trailing hole.
        let total_len: u64 = 5 * 1024 * 1024 + 4096;
        {
            let mut f = File::create(&src).unwrap();
            f.write_all(b"MAGIC-HEADER-START").unwrap();
            f.seek(SeekFrom::Start(3 * 1024 * 1024)).unwrap();
            f.write_all(b"MID-PAYLOAD").unwrap();
            f.set_len(total_len).unwrap();
        }

        sparse_copy_sync(&src, &dst).unwrap();
        assert_eq!(std::fs::metadata(&dst).unwrap().len(), total_len);
        let mode = std::fs::metadata(&dst).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);

        // Verify contents at start and mid offset.
        {
            let mut f = File::open(&dst).unwrap();
            let mut hdr = [0u8; 18];
            f.read_exact(&mut hdr).unwrap();
            assert_eq!(&hdr, b"MAGIC-HEADER-START");
            f.seek(SeekFrom::Start(3 * 1024 * 1024)).unwrap();
            let mut mid = [0u8; 11];
            f.read_exact(&mut mid).unwrap();
            assert_eq!(&mid, b"MID-PAYLOAD");
        }

        // No leftover `.tmp.*` sibling files.
        let leftovers: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp."))
            .collect();
        assert!(leftovers.is_empty(), "leftover tmp files: {leftovers:?}");

        // 2. On error (missing source), existing dst is preserved untouched and no tmp file remains.
        let missing_src = dir.path().join("does-not-exist.img");
        let dst_existing = dir.path().join("existing.img");
        std::fs::write(&dst_existing, b"ORIGINAL-GOOD-IMAGE").unwrap();
        assert!(sparse_copy_sync(&missing_src, &dst_existing).is_err());
        assert_eq!(
            std::fs::read(&dst_existing).unwrap(),
            b"ORIGINAL-GOOD-IMAGE"
        );

        // 3. On error (non-existent dst when rename target is a directory), tmp file is cleaned up and no partial file exists.
        let dst_is_dir = dir.path().join("target_dir");
        std::fs::create_dir_all(&dst_is_dir).unwrap();
        assert!(sparse_copy_sync(&src, &dst_is_dir).is_err());
        let leftovers_after_err: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp."))
            .collect();
        assert!(
            leftovers_after_err.is_empty(),
            "tmp file leaked after failed rename: {leftovers_after_err:?}"
        );
    }

    #[test]
    fn acquire_ofd_lock_serializes_concurrent_open_file_descriptions() {
        let dir = TestDir::new("ofd-lock");
        let lock_path = dir.path().join(".vm-disk.lock");

        let guard = acquire_ofd_lock(&lock_path).expect("first OFD lock should succeed");
        let mode = std::fs::metadata(&lock_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);

        // Open an independent file description and verify non-blocking F_OFD_SETLK fails with EAGAIN.
        let second = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&lock_path)
            .unwrap();
        let fl = libc::flock {
            l_type: libc::F_WRLCK as libc::c_short,
            l_whence: libc::SEEK_SET as libc::c_short,
            l_start: 0,
            l_len: 0,
            l_pid: 0,
        };
        let rc = unsafe { libc::fcntl(second.as_raw_fd(), libc::F_OFD_SETLK, &fl) };
        if rc < 0 {
            let err = io::Error::last_os_error();
            assert!(
                err.raw_os_error() == Some(libc::EAGAIN)
                    || err.raw_os_error() == Some(libc::EACCES)
                    || err.raw_os_error() == Some(libc::EINVAL),
                "unexpected fcntl error: {err}"
            );
        } else {
            panic!("expected second F_OFD_SETLK to fail while lock is held");
        }
        drop(second);

        // Release first lock and verify lock can be re-acquired cleanly.
        drop(guard);
        let guard2 = acquire_ofd_lock(&lock_path).expect("lock should be acquirable after drop");
        drop(guard2);
    }
}
