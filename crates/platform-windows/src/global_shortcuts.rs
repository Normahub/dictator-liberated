//! Windows system-wide dictation shortcut manager using Win32 `RegisterHotKey`
//! on a dedicated hidden message-loop thread.

use std::sync::Arc;

use tokio::sync::{broadcast, Mutex};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowsShortcutSpec {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub super_key: bool,
    pub key_label: String,
    pub is_modifier_only: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowsShortcutEvent {
    Triggered,
}

pub const MOD_ALT: u32 = 0x0001;
pub const MOD_CONTROL: u32 = 0x0002;
pub const MOD_SHIFT: u32 = 0x0004;
pub const MOD_WIN: u32 = 0x0008;
pub const MOD_NOREPEAT: u32 = 0x4000;

/// Converts a `WindowsShortcutSpec` into Win32 `(fs_modifiers, virtual_key)`.
#[must_use]
pub fn shortcut_to_win32_hotkey(spec: &WindowsShortcutSpec) -> Option<(u32, u32)> {
    let mut mods = MOD_NOREPEAT;
    if spec.alt {
        mods |= MOD_ALT;
    }
    if spec.ctrl {
        mods |= MOD_CONTROL;
    }
    if spec.shift {
        mods |= MOD_SHIFT;
    }
    if spec.super_key {
        mods |= MOD_WIN;
    }

    if spec.is_modifier_only {
        // Win32 RegisterHotKey requires a non-modifier virtual-key; default single-modifier
        // fallback maps to Space with the chosen modifier(s), or F19 if bare.
        let vk = if mods != MOD_NOREPEAT { 0x20 } else { 0x82 }; // VK_SPACE or VK_F19
        return Some((mods, vk));
    }

    let raw = spec.key_label.trim().to_ascii_lowercase();
    let vk: u32 = match raw.as_str() {
        "" | "space" | " " => 0x20,
        "return" | "enter" => 0x0D,
        "tab" => 0x09,
        "escape" | "esc" => 0x1B,
        "backspace" => 0x08,
        "delete" | "del" => 0x2E,
        "insert" | "ins" => 0x2D,
        "home" => 0x24,
        "end" => 0x23,
        "pageup" | "prior" => 0x21,
        "pagedown" | "next" => 0x22,
        "up" => 0x26,
        "down" => 0x28,
        "left" => 0x25,
        "right" => 0x27,
        ";" | "semicolon" => 0xBA,
        "=" | "equal" | "plus" => 0xBB,
        "," | "comma" => 0xBC,
        "-" | "minus" => 0xBD,
        "." | "period" => 0xBE,
        "/" | "slash" => 0xBF,
        "`" | "grave" | "backquote" => 0xC0,
        "[" | "bracketleft" => 0xDB,
        "\\" | "backslash" => 0xDC,
        "]" | "bracketright" => 0xDD,
        "'" | "quote" => 0xDE,
        s if s.starts_with('f') && s.len() >= 2 => {
            let num: u32 = s[1..].parse().ok()?;
            if (1..=24).contains(&num) {
                0x70 + (num - 1)
            } else {
                return None;
            }
        }
        s if s.len() == 1 => {
            let ch = s.as_bytes()[0];
            if ch.is_ascii_lowercase() {
                u32::from(ch.to_ascii_uppercase())
            } else if ch.is_ascii_digit() {
                u32::from(ch)
            } else {
                return None;
            }
        }
        _ => return None,
    };

    Some((mods, vk))
}

#[derive(Default)]
struct WindowsHotkeyThread {
    #[cfg(target_os = "windows")]
    thread_id: u32,
    #[cfg(target_os = "windows")]
    join_handle: Option<std::thread::JoinHandle<()>>,
    active: bool,
    detail: String,
}

pub struct WindowsGlobalShortcutManager {
    inner: Arc<Mutex<WindowsHotkeyThread>>,
    events_tx: broadcast::Sender<WindowsShortcutEvent>,
}

impl Default for WindowsGlobalShortcutManager {
    fn default() -> Self {
        Self::new()
    }
}

impl WindowsGlobalShortcutManager {
    #[must_use]
    pub fn new() -> Self {
        let (events_tx, _) = broadcast::channel(32);
        Self {
            inner: Arc::new(Mutex::new(WindowsHotkeyThread::default())),
            events_tx,
        }
    }

    #[must_use]
    pub fn subscribe_events(&self) -> broadcast::Receiver<WindowsShortcutEvent> {
        self.events_tx.subscribe()
    }

    pub async fn apply_binding(&self, spec: &WindowsShortcutSpec) -> (bool, String) {
        self.unbind_all().await;
        let Some((mods, vk)) = shortcut_to_win32_hotkey(spec) else {
            return (
                false,
                "Unsupported shortcut key for Win32 RegisterHotKey".into(),
            );
        };

        #[cfg(target_os = "windows")]
        {
            return self.spawn_win32_hotkey_thread(mods, vk).await;
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (mods, vk);
            let mut st = self.inner.lock().await;
            st.active = false;
            st.detail = "Win32 RegisterHotKey is only active on Windows hosts".into();
            (false, st.detail.clone())
        }
    }

    pub async fn status(&self) -> (bool, String) {
        let st = self.inner.lock().await;
        (st.active, st.detail.clone())
    }

    pub async fn unbind_all(&self) {
        let mut st = self.inner.lock().await;
        #[cfg(target_os = "windows")]
        {
            if st.thread_id != 0 {
                win32::post_quit(st.thread_id);
            }
            if let Some(handle) = st.join_handle.take() {
                let _ = handle.join();
            }
            st.thread_id = 0;
        }
        st.active = false;
        st.detail.clear();
    }

    #[cfg(target_os = "windows")]
    async fn spawn_win32_hotkey_thread(&self, mods: u32, vk: u32) -> (bool, String) {
        let tx = self.events_tx.clone();
        let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<Result<u32, String>>(1);

        let handle = std::thread::Builder::new()
            .name("dictator-liberated-win32-hotkey".into())
            .spawn(move || {
                win32::run_hotkey_loop(mods, vk, ready_tx, tx);
            });

        let Ok(join_handle) = handle else {
            return (false, "Failed to spawn Win32 hotkey thread".into());
        };

        match ready_rx.recv() {
            Ok(Ok(tid)) => {
                let mut st = self.inner.lock().await;
                st.thread_id = tid;
                st.join_handle = Some(join_handle);
                st.active = true;
                st.detail = "Windows RegisterHotKey active".into();
                (true, st.detail.clone())
            }
            Ok(Err(err)) => {
                let _ = join_handle.join();
                let mut st = self.inner.lock().await;
                st.active = false;
                st.detail = err.clone();
                (false, err)
            }
            Err(_) => {
                let _ = join_handle.join();
                (false, "Win32 hotkey thread terminated before ready".into())
            }
        }
    }
}

#[cfg(target_os = "windows")]
mod win32 {
    use core::ffi::c_void;
    use std::sync::mpsc::SyncSender;
    use tokio::sync::broadcast;

    use super::WindowsShortcutEvent;

    const HOTKEY_ID: i32 = 0x534E;
    const WM_HOTKEY: u32 = 0x0312;
    const WM_QUIT: u32 = 0x0012;

    #[repr(C)]
    #[derive(Default)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct Msg {
        hwnd: *mut c_void,
        message: u32,
        w_param: usize,
        l_param: isize,
        time: u32,
        pt: Point,
        l_private: u32,
    }

    #[link(name = "user32")]
    extern "system" {
        fn RegisterHotKey(hwnd: *mut c_void, id: i32, fsModifiers: u32, vk: u32) -> i32;
        fn UnregisterHotKey(hwnd: *mut c_void, id: i32) -> i32;
        fn GetMessageW(
            lpMsg: *mut Msg,
            hwnd: *mut c_void,
            wMsgFilterMin: u32,
            wMsgFilterMax: u32,
        ) -> i32;
        fn PeekMessageW(
            lpMsg: *mut Msg,
            hwnd: *mut c_void,
            wMsgFilterMin: u32,
            wMsgFilterMax: u32,
            wRemoveMsg: u32,
        ) -> i32;
        fn PostThreadMessageW(idThread: u32, msg: u32, wParam: usize, lParam: isize) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThreadId() -> u32;
        fn GetLastError() -> u32;
    }

    pub fn post_quit(thread_id: u32) {
        unsafe {
            let _ = PostThreadMessageW(thread_id, WM_QUIT, 0, 0);
        }
    }

    pub fn run_hotkey_loop(
        mods: u32,
        vk: u32,
        ready_tx: SyncSender<Result<u32, String>>,
        events_tx: broadcast::Sender<WindowsShortcutEvent>,
    ) {
        unsafe {
            let mut msg = Msg::default();
            // Ensure message queue is created before reporting thread id.
            let _ = PeekMessageW(&mut msg, core::ptr::null_mut(), 0, 0, 0);
            let tid = GetCurrentThreadId();
            if RegisterHotKey(core::ptr::null_mut(), HOTKEY_ID, mods, vk) == 0 {
                let err = GetLastError();
                let _ = ready_tx.send(Err(format!("RegisterHotKey failed (Win32 error {err})")));
                return;
            }
            let _ = ready_tx.send(Ok(tid));
            while GetMessageW(&mut msg, core::ptr::null_mut(), 0, 0) > 0 {
                if msg.message == WM_HOTKEY && msg.w_param == HOTKEY_ID as usize {
                    let _ = events_tx.send(WindowsShortcutEvent::Triggered);
                }
            }
            let _ = UnregisterHotKey(core::ptr::null_mut(), HOTKEY_ID);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_shortcuts_to_win32_modifiers_and_vk() {
        let spec = WindowsShortcutSpec {
            ctrl: true,
            alt: true,
            shift: false,
            super_key: false,
            key_label: "r".into(),
            is_modifier_only: false,
        };
        assert_eq!(
            shortcut_to_win32_hotkey(&spec),
            Some((MOD_NOREPEAT | MOD_CONTROL | MOD_ALT, u32::from(b'R')))
        );

        let mod_only = WindowsShortcutSpec {
            ctrl: false,
            alt: true,
            shift: false,
            super_key: false,
            key_label: String::new(),
            is_modifier_only: true,
        };
        assert_eq!(
            shortcut_to_win32_hotkey(&mod_only),
            Some((MOD_NOREPEAT | MOD_ALT, 0x20))
        );
    }
}
