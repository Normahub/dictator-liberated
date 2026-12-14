//! Contract 2.14: Windows Win32 Clipboard preservation, `GetClipboardSequenceNumber`,
//! and `ExcludeClipboardContentFromMonitorProcessing` / `CanIncludeInClipboardHistory` protection.

/// Checks if any clipboard format name indicates concealed/password-manager data.
#[must_use]
pub fn is_concealed_windows_format(format_name: &str) -> bool {
    let lower = format_name.to_ascii_lowercase();
    lower.contains("excludeclipboardcontentfrommonitorprocessing")
        || lower.contains("concealed")
        || lower.contains("keepass")
        || lower.contains("bitwarden")
        || lower.contains("1password")
}

#[cfg(target_os = "windows")]
mod win {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::sync::Mutex;

    use async_trait::async_trait;
    use dictator_liberated_platform_common::{
        ClipboardFlavor, ClipboardGuard, ClipboardSnapshot, PlatformError, PlatformResult,
    };

    use super::is_concealed_windows_format;

    const CF_UNICODETEXT: u32 = 13;
    const GMEM_MOVEABLE: u32 = 0x0002;

    #[link(name = "user32")]
    extern "system" {
        fn OpenClipboard(hWndNewOwner: *mut core::ffi::c_void) -> i32;
        fn CloseClipboard() -> i32;
        fn EmptyClipboard() -> i32;
        fn GetClipboardSequenceNumber() -> u32;
        fn EnumClipboardFormats(format: u32) -> u32;
        fn GetClipboardFormatNameW(format: u32, lpszFormatName: *mut u16, cchMaxCount: i32) -> i32;
        fn RegisterClipboardFormatW(lpszFormat: *const u16) -> u32;
        fn SetClipboardData(uFormat: u32, hMem: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
        fn GetClipboardData(uFormat: u32) -> *mut core::ffi::c_void;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GlobalAlloc(uFlags: u32, dwBytes: usize) -> *mut core::ffi::c_void;
        fn GlobalLock(hMem: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
        fn GlobalUnlock(hMem: *mut core::ffi::c_void) -> i32;
        fn GlobalSize(hMem: *mut core::ffi::c_void) -> usize;
    }

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    #[derive(Default)]
    pub struct WindowsClipboardGuard {
        _lock: Mutex<()>,
    }

    #[async_trait]
    impl ClipboardGuard for WindowsClipboardGuard {
        async fn capture_snapshot(&self) -> PlatformResult<ClipboardSnapshot> {
            let seq = u64::from(unsafe { GetClipboardSequenceNumber() });
            if unsafe { OpenClipboard(std::ptr::null_mut()) } == 0 {
                return Err(PlatformError::Other("OpenClipboard failed".into()));
            }
            let mut fmt = 0u32;
            let mut concealed_reason = None;
            let mut flavors = Vec::new();
            loop {
                fmt = unsafe { EnumClipboardFormats(fmt) };
                if fmt == 0 {
                    break;
                }
                let mut name_buf = [0u16; 256];
                let name_len = unsafe { GetClipboardFormatNameW(fmt, name_buf.as_mut_ptr(), 256) };
                let fmt_name = if name_len > 0 {
                    String::from_utf16_lossy(&name_buf[..name_len as usize])
                } else {
                    format!("CF_{fmt}")
                };
                if is_concealed_windows_format(&fmt_name) {
                    concealed_reason = Some(format!("concealed Win32 format: {fmt_name}"));
                    break;
                }
                if fmt == CF_UNICODETEXT {
                    let h = unsafe { GetClipboardData(fmt) };
                    if !h.is_null() {
                        let size = unsafe { GlobalSize(h) };
                        let ptr = unsafe { GlobalLock(h) };
                        if !ptr.is_null() && size > 0 {
                            let bytes =
                                unsafe { std::slice::from_raw_parts(ptr.cast::<u8>(), size) }
                                    .to_vec();
                            flavors.push(ClipboardFlavor {
                                mime_or_format: fmt_name,
                                bytes,
                                synthesized_fallback: false,
                            });
                            unsafe { GlobalUnlock(h) };
                        }
                    }
                }
            }
            unsafe { CloseClipboard() };

            if let Some(reason) = concealed_reason {
                return Ok(ClipboardSnapshot {
                    change_count: seq,
                    is_restorable: false,
                    concealed_reason: Some(reason),
                    flavors: Vec::new(),
                });
            }
            Ok(ClipboardSnapshot {
                change_count: seq,
                is_restorable: true,
                concealed_reason: None,
                flavors,
            })
        }

        async fn write_transient_text(&self, text: &str) -> PlatformResult<u64> {
            let wide: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
            let byte_len = wide.len() * 2;
            if unsafe { OpenClipboard(std::ptr::null_mut()) } == 0 {
                return Err(PlatformError::Other("OpenClipboard failed".into()));
            }
            unsafe { EmptyClipboard() };

            let hmem = unsafe { GlobalAlloc(GMEM_MOVEABLE, byte_len) };
            if !hmem.is_null() {
                let dst = unsafe { GlobalLock(hmem) };
                if !dst.is_null() {
                    unsafe {
                        std::ptr::copy_nonoverlapping(
                            wide.as_ptr().cast::<u8>(),
                            dst.cast(),
                            byte_len,
                        );
                        GlobalUnlock(hmem);
                        SetClipboardData(CF_UNICODETEXT, hmem);
                    }
                }
            }
            // Mark transient payload excluded from clipboard history/cloud sync.
            let exclude_name = to_wide("ExcludeClipboardContentFromMonitorProcessing");
            let history_name = to_wide("CanIncludeInClipboardHistory");
            let exclude_fmt = unsafe { RegisterClipboardFormatW(exclude_name.as_ptr()) };
            let history_fmt = unsafe { RegisterClipboardFormatW(history_name.as_ptr()) };
            if exclude_fmt != 0 {
                let h = unsafe { GlobalAlloc(GMEM_MOVEABLE, 4) };
                if !h.is_null() {
                    unsafe { SetClipboardData(exclude_fmt, h) };
                }
            }
            if history_fmt != 0 {
                let h = unsafe { GlobalAlloc(GMEM_MOVEABLE, 4) };
                if !h.is_null() {
                    let ptr = unsafe { GlobalLock(h) };
                    if !ptr.is_null() {
                        unsafe {
                            *ptr.cast::<u32>() = 0;
                            GlobalUnlock(h);
                            SetClipboardData(history_fmt, h);
                        }
                    }
                }
            }
            unsafe { CloseClipboard() };
            Ok(u64::from(unsafe { GetClipboardSequenceNumber() }))
        }

        async fn change_count(&self) -> PlatformResult<u64> {
            Ok(u64::from(unsafe { GetClipboardSequenceNumber() }))
        }

        async fn restore_if_unchanged(&self, snapshot: &ClipboardSnapshot) -> PlatformResult<bool> {
            if !snapshot.is_restorable {
                return Ok(false);
            }
            let seq = u64::from(unsafe { GetClipboardSequenceNumber() });
            if seq > snapshot.change_count + 1 {
                return Ok(false);
            }
            if let Some(first) = snapshot
                .flavors
                .iter()
                .find(|f| f.mime_or_format == "CF_13")
            {
                if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
                    unsafe { EmptyClipboard() };
                    let hmem = unsafe { GlobalAlloc(GMEM_MOVEABLE, first.bytes.len()) };
                    if !hmem.is_null() {
                        let dst = unsafe { GlobalLock(hmem) };
                        if !dst.is_null() {
                            unsafe {
                                std::ptr::copy_nonoverlapping(
                                    first.bytes.as_ptr(),
                                    dst.cast(),
                                    first.bytes.len(),
                                );
                                GlobalUnlock(hmem);
                                SetClipboardData(CF_UNICODETEXT, hmem);
                            }
                        }
                    }
                    unsafe { CloseClipboard() };
                }
            }
            Ok(true)
        }
    }
}

#[cfg(target_os = "windows")]
pub use win::WindowsClipboardGuard;
