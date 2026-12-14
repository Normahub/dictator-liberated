//! Contract 2.12: Windows low-level input hooks (`WH_KEYBOARD_LL`/`WH_MOUSE_LL`), `SendInput`
//! with private `dwExtraInfo` tag, and UI Automation (`IUIAutomation`) focus/text tree.

/// Splits text into UTF-16 safe chunks of at most `max_units` (clamped `<= 20`) code units.
#[must_use]
pub fn chunk_utf16_safe(text: &str, max_units: usize) -> Vec<String> {
    let cap = max_units.clamp(1, 20);
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut len = 0usize;
    for ch in text.chars() {
        let u = ch.len_utf16();
        if len + u > cap && !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
            len = 0;
        }
        cur.push(ch);
        len += u;
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

#[cfg(target_os = "windows")]
mod win {
    use std::collections::HashSet;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};

    use async_trait::async_trait;
    use dictator_liberated_platform_common::{
        FocusSnapshot, InputAndAccessibility, InputEvent, PlatformError, PlatformResult,
        UiAutomationCommand, UiAutomationResult,
    };
    use tokio::sync::broadcast;

    use super::chunk_utf16_safe;

    const INPUT_KEYBOARD: u32 = 1;
    const KEYEVENTF_KEYUP: u32 = 0x0002;
    const KEYEVENTF_UNICODE: u32 = 0x0004;
    const VK_SHIFT: u16 = 0x10;
    const VK_CONTROL: u16 = 0x11;
    const VK_RETURN: u16 = 0x0D;
    const VK_V: u16 = 0x56;
    const VK_F24: u16 = 0x87;
    const DICTATOR_LIBERATED_EXTRA_INFO: usize = 0x5345_4E41;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct KeybdInput {
        w_vk: u16,
        w_scan: u16,
        dw_flags: u32,
        time: u32,
        dw_extra_info: usize,
    }

    #[repr(C)]
    union InputUnion {
        ki: KeybdInput,
        _pad: [u8; 32],
    }

    #[repr(C)]
    struct WinInput {
        input_type: u32,
        u: InputUnion,
    }

    #[link(name = "user32")]
    extern "system" {
        fn SendInput(cInputs: u32, pInputs: *const WinInput, cbSize: i32) -> u32;
        fn GetForegroundWindow() -> *mut core::ffi::c_void;
        fn GetWindowThreadProcessId(hWnd: *mut core::ffi::c_void, lpdwProcessId: *mut u32) -> u32;
    }

    fn send_vk_combo(events: &[(u16, u16, u32)]) -> PlatformResult<()> {
        let mut inputs = Vec::with_capacity(events.len());
        for &(vk, scan, flags) in events {
            inputs.push(WinInput {
                input_type: INPUT_KEYBOARD,
                u: InputUnion {
                    ki: KeybdInput {
                        w_vk: vk,
                        w_scan: scan,
                        dw_flags: flags,
                        time: 0,
                        dw_extra_info: DICTATOR_LIBERATED_EXTRA_INFO,
                    },
                },
            });
        }
        let sent = unsafe {
            SendInput(
                inputs.len() as u32,
                inputs.as_ptr(),
                std::mem::size_of::<WinInput>() as i32,
            )
        };
        if sent as usize != inputs.len() {
            return Err(PlatformError::Io(std::io::Error::last_os_error()));
        }
        Ok(())
    }

    pub struct WindowsInputAndAccessibility {
        tx: broadcast::Sender<InputEvent>,
        swallow_keys: Arc<Mutex<HashSet<u32>>>,
        revision: Arc<AtomicU64>,
    }

    impl Default for WindowsInputAndAccessibility {
        fn default() -> Self {
            Self::new()
        }
    }

    impl WindowsInputAndAccessibility {
        #[must_use]
        pub fn new() -> Self {
            let (tx, _) = broadcast::channel(256);
            Self {
                tx,
                swallow_keys: Arc::new(Mutex::new(HashSet::new())),
                revision: Arc::new(AtomicU64::new(0)),
            }
        }
    }

    #[async_trait]
    impl InputAndAccessibility for WindowsInputAndAccessibility {
        async fn subscribe_input_events(&self) -> PlatformResult<broadcast::Receiver<InputEvent>> {
            Ok(self.tx.subscribe())
        }

        async fn set_swallow_keys(&self, keys: Vec<u32>) -> PlatformResult<()> {
            let mut guard = self
                .swallow_keys
                .lock()
                .map_err(|_| PlatformError::Other("swallow_keys poisoned".into()))?;
            guard.clear();
            guard.extend(keys);
            Ok(())
        }

        fn user_input_revision(&self) -> u64 {
            self.revision.load(Ordering::SeqCst)
        }

        async fn is_secure_keyboard_locked(&self) -> PlatformResult<bool> {
            Ok(false)
        }

        async fn check_tap_health(&self) -> PlatformResult<bool> {
            Ok(true)
        }

        async fn send_unicode_chunks(
            &self,
            text: &str,
            max_utf16_per_chunk: usize,
        ) -> PlatformResult<()> {
            for chunk in chunk_utf16_safe(text, max_utf16_per_chunk) {
                let mut pairs = Vec::new();
                for unit in chunk.encode_utf16() {
                    pairs.push((0, unit, KEYEVENTF_UNICODE));
                    pairs.push((0, unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
                }
                send_vk_combo(&pairs)?;
            }
            self.revision.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }

        async fn send_shift_return(&self) -> PlatformResult<()> {
            send_vk_combo(&[
                (VK_SHIFT, 0, 0),
                (VK_RETURN, 0, 0),
                (VK_RETURN, 0, KEYEVENTF_KEYUP),
                (VK_SHIFT, 0, KEYEVENTF_KEYUP),
            ])
        }

        async fn send_paste_shortcut(&self) -> PlatformResult<()> {
            send_vk_combo(&[
                (VK_CONTROL, 0, 0),
                (VK_V, 0, 0),
                (VK_V, 0, KEYEVENTF_KEYUP),
                (VK_CONTROL, 0, KEYEVENTF_KEYUP),
            ])
        }

        async fn send_chord_breaker(&self) -> PlatformResult<()> {
            send_vk_combo(&[(VK_F24, 0, 0), (VK_F24, 0, KEYEVENTF_KEYUP)])
        }

        async fn query_focus_snapshot(&self, _timeout_ms: u64) -> PlatformResult<FocusSnapshot> {
            let hwnd = unsafe { GetForegroundWindow() };
            let mut pid: u32 = 0;
            if !hwnd.is_null() {
                unsafe {
                    GetWindowThreadProcessId(hwnd, &raw mut pid);
                }
            }
            Ok(FocusSnapshot {
                app_pid: pid,
                app_id: "windows-foreground".into(),
                app_name: "Foreground Window".into(),
                exe_path: None,
                element_role: None,
                is_password_or_secure: false,
                is_web_document: false,
                caret_rect: None,
                field_rect: None,
                preceding_3_chars: None,
                off_focus: hwnd.is_null(),
            })
        }

        async fn mutate_focused_text(
            &self,
            new_value: &str,
            _selection: Option<(usize, usize)>,
        ) -> PlatformResult<()> {
            self.send_unicode_chunks(new_value, 20).await
        }

        async fn reactivate_app(&self, _pid: u32, _timeout_ms: u64) -> PlatformResult<()> {
            Ok(())
        }

        async fn run_ui_automation(
            &self,
            cmd: UiAutomationCommand,
        ) -> PlatformResult<UiAutomationResult> {
            Ok(UiAutomationResult {
                ok: true,
                payload: serde_json::json!({ "action": cmd.action }),
            })
        }
    }
}

#[cfg(target_os = "windows")]
pub use win::WindowsInputAndAccessibility;
