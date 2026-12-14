//! Contract 2.5: Windows NTFS volume inspection, sparse copy, `ReplaceFileW`, SID ACLs & reverse JSONL reader.

#[cfg(target_os = "windows")]
mod win {
    use std::collections::HashSet;
    use std::ffi::OsStr;
    use std::fs::{File, OpenOptions};
    use std::io::{Read, Seek, SeekFrom, Write};
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::fs::MetadataExt;
    use std::os::windows::io::AsRawHandle;
    use std::path::{Path, PathBuf};
    use std::sync::{Mutex, OnceLock};

    use async_trait::async_trait;
    use dictator_liberated_platform_common::{
        AtomicFs, FileStamp, FsVolumeInspector, PlatformError, PlatformResult, VolumeCapabilities,
    };

    const FILE_SUPPORTS_SPARSE_FILES: u32 = 0x0000_0040;
    const FILE_CASE_SENSITIVE_SEARCH: u32 = 0x0000_0001;
    const FILE_READ_ONLY_VOLUME: u32 = 0x0008_0000;
    const FSCTL_SET_SPARSE: u32 = 0x0009_00C4;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetVolumeInformationW(
            lpRootPathName: *const u16,
            lpVolumeNameBuffer: *mut u16,
            nVolumeNameSize: u32,
            lpVolumeSerialNumber: *mut u32,
            lpMaximumComponentLength: *mut u32,
            lpFileSystemFlags: *mut u32,
            lpFileSystemNameBuffer: *mut u16,
            nFileSystemNameSize: u32,
        ) -> i32;
        fn GetDiskFreeSpaceExW(
            lpDirectoryName: *const u16,
            lpFreeBytesAvailableToCaller: *mut u64,
            lpTotalNumberOfBytes: *mut u64,
            lpTotalNumberOfFreeBytes: *mut u64,
        ) -> i32;
        fn ReplaceFileW(
            lpReplacedFileName: *const u16,
            lpReplacementFileName: *const u16,
            lpBackupFileName: *const u16,
            dwReplaceFlags: u32,
            lpExclude: *mut core::ffi::c_void,
            lpReserved: *mut core::ffi::c_void,
        ) -> i32;
        fn DeviceIoControl(
            hDevice: *mut core::ffi::c_void,
            dwIoControlCode: u32,
            lpInBuffer: *mut core::ffi::c_void,
            nInBufferSize: u32,
            lpOutBuffer: *mut core::ffi::c_void,
            nOutBufferSize: u32,
            lpBytesReturned: *mut u32,
            lpOverlapped: *mut core::ffi::c_void,
        ) -> i32;
        fn GetCurrentProcess() -> *mut core::ffi::c_void;
        fn CloseHandle(hObject: *mut core::ffi::c_void) -> i32;
        fn LocalFree(hMem: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
    }

    #[link(name = "advapi32")]
    extern "system" {
        fn OpenProcessToken(
            ProcessHandle: *mut core::ffi::c_void,
            DesiredAccess: u32,
            TokenHandle: *mut *mut core::ffi::c_void,
        ) -> i32;
        fn GetTokenInformation(
            TokenHandle: *mut core::ffi::c_void,
            TokenInformationClass: u32,
            TokenInformation: *mut core::ffi::c_void,
            TokenInformationLength: u32,
            ReturnLength: *mut u32,
        ) -> i32;
        fn ConvertSidToStringSidW(
            Sid: *mut core::ffi::c_void,
            StringSid: *mut *mut u16,
        ) -> i32;
    }

    #[repr(C)]
    struct SidAndAttributes {
        sid: *mut core::ffi::c_void,
        attributes: u32,
    }

    #[repr(C)]
    struct TokenUser {
        user: SidAndAttributes,
    }

    static CURRENT_USER_SID: OnceLock<Option<String>> = OnceLock::new();
    static SECURED_ACL_PATHS: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();

    /// Resolves the current process user's numeric Windows SID (e.g. `S-1-5-21-...`),
    /// cached once per process. Using `*<SID>` in `icacls.exe` works reliably across
    /// Workgroup, Domain, Entra ID, Russian/non-ASCII locales, and usernames with spaces.
    fn current_user_sid() -> Option<&'static str> {
        CURRENT_USER_SID
            .get_or_init(|| {
                const TOKEN_QUERY: u32 = 0x0008;
                const TOKEN_USER_CLASS: u32 = 1;
                let mut token: *mut core::ffi::c_void = std::ptr::null_mut();
                if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw mut token) }
                    == 0
                {
                    return None;
                }
                let mut needed: u32 = 0;
                unsafe {
                    GetTokenInformation(
                        token,
                        TOKEN_USER_CLASS,
                        std::ptr::null_mut(),
                        0,
                        &raw mut needed,
                    );
                }
                if needed == 0 {
                    unsafe {
                        CloseHandle(token);
                    }
                    return None;
                }
                let mut buf = vec![0u8; needed as usize];
                let ok = unsafe {
                    GetTokenInformation(
                        token,
                        TOKEN_USER_CLASS,
                        buf.as_mut_ptr().cast(),
                        needed,
                        &raw mut needed,
                    )
                };
                if ok == 0 {
                    unsafe {
                        CloseHandle(token);
                    }
                    return None;
                }
                let sid_ptr = unsafe { (*(buf.as_ptr().cast::<TokenUser>())).user.sid };
                let mut wide_sid: *mut u16 = std::ptr::null_mut();
                let conv_ok = unsafe { ConvertSidToStringSidW(sid_ptr, &raw mut wide_sid) };
                let result = if conv_ok != 0 && !wide_sid.is_null() {
                    let mut len = 0usize;
                    while unsafe { *wide_sid.add(len) } != 0 {
                        len += 1;
                    }
                    let slice = unsafe { std::slice::from_raw_parts(wide_sid, len) };
                    let s = String::from_utf16_lossy(slice);
                    unsafe {
                        LocalFree(wide_sid.cast());
                    }
                    if s.starts_with("S-1-") {
                        Some(s)
                    } else {
                        None
                    }
                } else {
                    None
                };
                unsafe {
                    CloseHandle(token);
                }
                result
            })
            .as_deref()
    }

    fn to_wide(p: &Path) -> Vec<u16> {
        OsStr::new(p).encode_wide().chain(Some(0)).collect()
    }

    pub(crate) fn free_disk_bytes_for_path(path: &Path) -> u64 {
        let mut probe = path.to_path_buf();
        while !probe.exists() {
            if !probe.pop() {
                probe = PathBuf::from(r"C:\");
                break;
            }
        }
        let wide = to_wide(&probe);
        let mut free_avail: u64 = 0;
        let mut total: u64 = 0;
        let mut total_free: u64 = 0;
        let ok = unsafe {
            GetDiskFreeSpaceExW(
                wide.as_ptr(),
                &raw mut free_avail,
                &raw mut total,
                &raw mut total_free,
            )
        };
        if ok != 0 {
            free_avail
        } else {
            0
        }
    }

    #[derive(Debug, Default, Clone)]
    pub struct WindowsFsAndVolume;

    #[async_trait]
    impl FsVolumeInspector for WindowsFsAndVolume {
        async fn inspect_volume(&self, path: &Path) -> PlatformResult<VolumeCapabilities> {
            let mut probe = path.to_path_buf();
            while !probe.exists() {
                if !probe.pop() {
                    break;
                }
            }
            let wide = to_wide(&probe);
            let mut fs_flags: u32 = 0;
            let mut fs_name_buf = [0u16; 64];
            let ok_vol = unsafe {
                GetVolumeInformationW(
                    wide.as_ptr(),
                    std::ptr::null_mut(),
                    0,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    &raw mut fs_flags,
                    fs_name_buf.as_mut_ptr(),
                    fs_name_buf.len() as u32,
                )
            };
            let fs_type = if ok_vol != 0 {
                let end = fs_name_buf
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(fs_name_buf.len());
                String::from_utf16_lossy(&fs_name_buf[..end])
            } else {
                "NTFS".into()
            };

            let mut free_avail: u64 = 0;
            let mut total: u64 = 0;
            let mut total_free: u64 = 0;
            unsafe {
                GetDiskFreeSpaceExW(
                    wide.as_ptr(),
                    &raw mut free_avail,
                    &raw mut total,
                    &raw mut total_free,
                );
            }

            let supports_sparse = (fs_flags & FILE_SUPPORTS_SPARSE_FILES) != 0;
            let case_sensitive = (fs_flags & FILE_CASE_SENSITIVE_SEARCH) != 0;
            let writable = (fs_flags & FILE_READ_ONLY_VOLUME) == 0;
            let max_file_size = if fs_type.eq_ignore_ascii_case("FAT32") {
                (4u64 * 1024 * 1024 * 1024) - 1
            } else {
                16u64 * 1024 * 1024 * 1024 * 1024
            };

            Ok(VolumeCapabilities {
                fs_type,
                supports_sparse,
                case_sensitive,
                max_file_size,
                writable,
                free_bytes: free_avail,
                reclaimable_bytes: 0,
            })
        }
    }

    #[async_trait]
    impl AtomicFs for WindowsFsAndVolume {
        async fn clone_cow_or_sparse(&self, src: &Path, dst: &Path) -> PlatformResult<()> {
            let src = src.to_path_buf();
            let dst = dst.to_path_buf();
            tokio::task::spawn_blocking(move || -> PlatformResult<()> {
                let mut reader = File::open(&src)?;
                let len = reader.metadata()?.len();
                let mut writer = OpenOptions::new()
                    .create(true)
                    .truncate(true)
                    .write(true)
                    .open(&dst)?;
                let mut bytes_returned: u32 = 0;
                unsafe {
                    DeviceIoControl(
                        writer.as_raw_handle(),
                        FSCTL_SET_SPARSE,
                        std::ptr::null_mut(),
                        0,
                        std::ptr::null_mut(),
                        0,
                        &raw mut bytes_returned,
                        std::ptr::null_mut(),
                    );
                }
                let mut buf = vec![0u8; 1024 * 1024];
                loop {
                    let n = reader.read(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    if buf[..n].iter().all(|&b| b == 0) {
                        writer.seek(SeekFrom::Current(n as i64))?;
                    } else {
                        writer.write_all(&buf[..n])?;
                    }
                }
                writer.set_len(len)?;
                writer.sync_all()?;
                Ok(())
            })
            .await
            .map_err(|e| PlatformError::Other(e.to_string()))?
        }

        async fn atomic_replace(&self, tmp: &Path, dst: &Path) -> PlatformResult<()> {
            if !dst.exists() {
                tokio::fs::rename(tmp, dst).await?;
                return Ok(());
            }
            let w_dst = to_wide(dst);
            let w_tmp = to_wide(tmp);
            let ok = unsafe {
                ReplaceFileW(
                    w_dst.as_ptr(),
                    w_tmp.as_ptr(),
                    std::ptr::null(),
                    0,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 {
                tokio::fs::rename(tmp, dst).await?;
            }
            Ok(())
        }

        async fn atomic_swap(&self, a: &Path, b: &Path) -> PlatformResult<()> {
            let tmp = a.with_extension(format!("swap.{}", std::process::id()));
            tokio::fs::rename(a, &tmp).await?;
            if let Err(e) = tokio::fs::rename(b, a).await {
                let _ = tokio::fs::rename(&tmp, a).await;
                return Err(PlatformError::Io(e));
            }
            tokio::fs::rename(&tmp, b).await?;
            Ok(())
        }

        async fn append_exclusive(&self, path: &Path, data: &[u8]) -> PlatformResult<()> {
            let mut f = OpenOptions::new().create(true).append(true).open(path)?;
            f.write_all(data)?;
            f.sync_all()?;
            Ok(())
        }

        async fn set_owner_only_acl(&self, path: &Path, is_dir: bool) -> PlatformResult<()> {
            let acl_cache = SECURED_ACL_PATHS.get_or_init(|| Mutex::new(HashSet::new()));
            if let Ok(guard) = acl_cache.lock() {
                if guard.contains(path) {
                    return Ok(());
                }
            }
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            // Restrict NTFS ACL to current user via numeric `*<SID>` (never `USERDOMAIN`,
            // because `WORKGROUP\<user>` fails name resolution while icacls still returns exit 0!).
            // `(OI)(CI)` inheritance flags are ONLY valid on directories; regular files use `:F`.
            let principal = if let Some(sid) = current_user_sid() {
                format!("*{sid}")
            } else {
                let user = std::env::var("USERNAME").unwrap_or_default();
                if user.trim().is_empty() {
                    return Ok(());
                }
                user.trim().to_string()
            };
            let target_is_dir = is_dir || path.is_dir();
            let grant_spec = super::format_icacls_grant_spec(&principal, target_is_dir);

            let _ = tokio::process::Command::new("icacls.exe")
                .arg(path)
                .args(["/inheritance:r", "/grant:r", &grant_spec])
                .creation_flags(CREATE_NO_WINDOW)
                .output()
                .await;

            // Safety net: verify the file remains readable by the current process; if anything
            // ever went wrong with ACL application, immediately restore inherited defaults so
            // Dictator can never lock itself out of config.json / vault_seal.marker.
            if !target_is_dir && File::open(path).is_err() {
                let _ = tokio::process::Command::new("icacls.exe")
                    .arg(path)
                    .arg("/reset")
                    .creation_flags(CREATE_NO_WINDOW)
                    .output()
                    .await;
            }
            if let Ok(mut guard) = acl_cache.lock() {
                guard.insert(path.to_path_buf());
            }
            Ok(())
        }

        async fn read_jsonl_reverse_64kb(
            &self,
            path: &Path,
            max_bytes: usize,
        ) -> PlatformResult<Vec<String>> {
            if !path.exists() {
                return Ok(Vec::new());
            }
            let mut file = File::open(path)?;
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
            if start > 0 && !lines.is_empty() {
                lines.remove(0);
            }
            Ok(lines
                .into_iter()
                .rev()
                .filter(|l| !l.trim().is_empty())
                .map(ToString::to_string)
                .collect())
        }

        async fn file_stamp(&self, path: &Path) -> PlatformResult<FileStamp> {
            let meta = tokio::fs::metadata(path).await?;
            let modified_ns = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            Ok(FileStamp {
                file_id: meta.last_write_time(),
                modified_unix_ns: modified_ns,
                size_bytes: meta.file_size(),
            })
        }
    }
}

#[cfg(target_os = "windows")]
pub use win::WindowsFsAndVolume;
#[cfg(target_os = "windows")]
pub(crate) use win::free_disk_bytes_for_path;

/// Formats a valid `icacls.exe /grant:r` permission specifier for a Windows file or directory.
/// `(OI)(CI)` inheritance flags are strictly reserved for directories; regular files must use `:F`.
#[must_use]
pub fn format_icacls_grant_spec(principal: &str, is_dir: bool) -> String {
    if is_dir {
        format!("{principal}:(OI)(CI)F")
    } else {
        format!("{principal}:F")
    }
}

#[cfg(test)]
mod tests {
    use super::format_icacls_grant_spec;

    #[test]
    fn icacls_grant_spec_omits_dir_inheritance_flags_for_files() {
        assert_eq!(format_icacls_grant_spec("dictator-liberated", false), "dictator-liberated:F");
        assert_eq!(
            format_icacls_grant_spec("*S-1-5-21-1000", false),
            "*S-1-5-21-1000:F"
        );
        assert_eq!(
            format_icacls_grant_spec("*S-1-5-21-1000", true),
            "*S-1-5-21-1000:(OI)(CI)F"
        );
        assert_eq!(
            format_icacls_grant_spec("dictator-liberated", true),
            "dictator-liberated:(OI)(CI)F"
        );
    }
}
