//! Contract 2.12: Linux global input interception, synthetic Unicode/paste/chord-breaker typing
//! (`x11rb` XTest + Wayland fallback), and AT-SPI2 accessibility focus/UI tree (`zbus`).

use std::collections::HashSet;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use dictator_liberated_platform_common::{
    FocusSnapshot, InputAndAccessibility, InputEvent, PlatformError, PlatformResult, RectF,
    UiAutomationCommand, UiAutomationResult,
};
use tokio::sync::broadcast;
use zbus::{Connection, Proxy};

const MAX_UNICODE_CHUNK_UTF16: usize = 20;
const TAP_WATCHDOG_TIMEOUT_SECS: u64 = 5;
/// Neutral unmapped X11 keycode used for synthetic chord-breaker key injection.
const NEUTRAL_CHORD_BREAKER_KEYCODE: u8 = 248;

/// Splits text into chunks of at most `max_units` UTF-16 code units without splitting surrogate pairs.
#[must_use]
pub fn chunk_utf16_safe(text: &str, max_units: usize) -> Vec<String> {
    let cap = max_units.clamp(1, MAX_UNICODE_CHUNK_UTF16);
    let mut chunks = Vec::new();
    let mut cur = String::new();
    let mut cur_units = 0usize;

    for ch in text.chars() {
        let len16 = ch.len_utf16();
        if cur_units + len16 > cap && !cur.is_empty() {
            chunks.push(std::mem::take(&mut cur));
            cur_units = 0;
        }
        cur.push(ch);
        cur_units += len16;
    }
    if !cur.is_empty() {
        chunks.push(cur);
    }
    chunks
}

/// Classifies an AT-SPI2 role/state tuple into `(is_password_or_secure, is_web_document)`.
#[must_use]
pub fn classify_atspi_role(role_name: &str, states: &[String]) -> (bool, bool) {
    let lower_role = role_name.to_ascii_lowercase();
    let is_password = lower_role.contains("password")
        || states
            .iter()
            .any(|s| s.eq_ignore_ascii_case("protected") || s.eq_ignore_ascii_case("password"));
    let is_web_doc = lower_role == "document web"
        || lower_role == "document-web"
        || lower_role.contains("web document");
    (is_password, is_web_doc)
}

pub struct LinuxInputAndAccessibility {
    tx: broadcast::Sender<InputEvent>,
    swallow_keys: Arc<Mutex<HashSet<u32>>>,
    revision: Arc<AtomicU64>,
    last_tap_heartbeat_ms: Arc<AtomicU64>,
    synthetic_in_flight: Arc<AtomicBool>,
}

impl Default for LinuxInputAndAccessibility {
    fn default() -> Self {
        Self::new()
    }
}

impl LinuxInputAndAccessibility {
    #[must_use]
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(256);
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        Self {
            tx,
            swallow_keys: Arc::new(Mutex::new(HashSet::new())),
            revision: Arc::new(AtomicU64::new(0)),
            last_tap_heartbeat_ms: Arc::new(AtomicU64::new(now_ms)),
            synthetic_in_flight: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn record_tap_heartbeat(&self) {
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        self.last_tap_heartbeat_ms.store(now_ms, Ordering::SeqCst);
    }

    fn find_in_path(bin: &str) -> Option<PathBuf> {
        let path_var = std::env::var_os("PATH")?;
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(bin);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        None
    }

    fn x11_fake_key_combo(keysyms_or_codes: &[(u8, bool)]) -> PlatformResult<()> {
        use x11rb::connection::Connection as X11Conn;
        use x11rb::protocol::xtest::ConnectionExt as XTestExt;

        let (conn, screen_num) = x11rb::connect(None)
            .map_err(|e| PlatformError::Other(format!("X11 connect failed: {e}")))?;
        let root = conn.setup().roots[screen_num].root;
        for &(keycode, press) in keysyms_or_codes {
            let ev_type = if press { 2u8 } else { 3u8 }; // KeyPress = 2, KeyRelease = 3
            conn.xtest_fake_input(ev_type, keycode, 0, root, 0, 0, 0)
                .map_err(|e| PlatformError::Other(format!("XTest fake_input failed: {e}")))?;
        }
        conn.flush()
            .map_err(|e| PlatformError::Other(format!("X11 flush failed: {e}")))?;
        Ok(())
    }

    fn query_x11_active_window_pid_and_title() -> Option<(u32, String)> {
        use x11rb::connection::Connection as X11Conn;
        use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as XProtoExt};

        let (conn, screen_num) = x11rb::connect(None).ok()?;
        let root = conn.setup().roots[screen_num].root;
        let active_atom = conn
            .intern_atom(false, b"_NET_ACTIVE_WINDOW")
            .ok()?
            .reply()
            .ok()?
            .atom;
        let prop = conn
            .get_property(false, root, active_atom, AtomEnum::WINDOW, 0, 1)
            .ok()?
            .reply()
            .ok()?;
        let win = prop.value32()?.next()?;

        let pid_atom = conn
            .intern_atom(false, b"_NET_WM_PID")
            .ok()?
            .reply()
            .ok()?
            .atom;
        let pid_prop = conn
            .get_property(false, win, pid_atom, AtomEnum::CARDINAL, 0, 1)
            .ok()?
            .reply()
            .ok()?;
        let pid = pid_prop.value32()?.next().unwrap_or(0);

        let name_atom = conn
            .intern_atom(false, b"_NET_WM_NAME")
            .ok()?
            .reply()
            .ok()?
            .atom;
        let title = conn
            .get_property(false, win, name_atom, AtomEnum::ANY, 0, 256)
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| String::from_utf8_lossy(&r.value).into_owned())
            .unwrap_or_default();

        Some((pid, title))
    }

    async fn query_atspi_focus_inner() -> Option<(String, bool, bool, Option<RectF>)> {
        let session = Connection::session().await.ok()?;
        let bus_proxy = Proxy::new(&session, "org.a11y.Bus", "/org/a11y/bus", "org.a11y.Bus")
            .await
            .ok()?;
        let a11y_addr: String = bus_proxy.call("GetAddress", &()).await.ok()?;
        if a11y_addr.is_empty() {
            return None;
        }
        // Connect to AT-SPI2 registry if address parses cleanly.
        let addr: zbus::Address = a11y_addr.parse().ok()?;
        let a11y_conn = zbus::connection::Builder::address(addr)
            .ok()?
            .build()
            .await
            .ok()?;
        let reg = Proxy::new(
            &a11y_conn,
            "org.a11y.atspi.Registry",
            "/org/a11y/atspi/accessible/root",
            "org.a11y.atspi.Accessible",
        )
        .await
        .ok()?;
        let name: String = reg.get_property("Name").await.ok().unwrap_or_default();
        let role_name: String = reg.call("GetRoleName", &()).await.ok().unwrap_or_default();
        let attrs: std::collections::HashMap<String, String> = reg
            .call("GetAttributes", &())
            .await
            .ok()
            .unwrap_or_default();
        let mut states = Vec::new();
        if let Some(role_attr) = attrs.get("role") {
            states.push(role_attr.clone());
        }
        if attrs.get("protected").is_some_and(|v| v == "true")
            || attrs.get("input-type").is_some_and(|v| v == "password")
        {
            states.push("protected".into());
        }
        let (is_password, is_web_doc) = classify_atspi_role(&role_name, &states);
        Some((name, is_password, is_web_doc, None))
    }
}

#[async_trait]
impl InputAndAccessibility for LinuxInputAndAccessibility {
    async fn subscribe_input_events(&self) -> PlatformResult<broadcast::Receiver<InputEvent>> {
        self.record_tap_heartbeat();
        Ok(self.tx.subscribe())
    }

    async fn set_swallow_keys(&self, keys: Vec<u32>) -> PlatformResult<()> {
        let mut guard = self
            .swallow_keys
            .lock()
            .map_err(|_| PlatformError::Other("swallow_keys mutex poisoned".into()))?;
        guard.clear();
        guard.extend(keys);
        Ok(())
    }

    fn user_input_revision(&self) -> u64 {
        self.revision.load(Ordering::SeqCst)
    }

    async fn is_secure_keyboard_locked(&self) -> PlatformResult<bool> {
        // Linux X11/Wayland password detection occurs per focused element via AT-SPI2; no global SecureInput lock.
        Ok(false)
    }

    async fn check_tap_health(&self) -> PlatformResult<bool> {
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let last = self.last_tap_heartbeat_ms.load(Ordering::SeqCst);
        Ok(now_ms.saturating_sub(last) <= TAP_WATCHDOG_TIMEOUT_SECS * 1000)
    }

    async fn send_unicode_chunks(
        &self,
        text: &str,
        max_utf16_per_chunk: usize,
    ) -> PlatformResult<()> {
        self.synthetic_in_flight.store(true, Ordering::SeqCst);
        let chunks = chunk_utf16_safe(text, max_utf16_per_chunk);
        let result = if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            if let Some(wtype) = Self::find_in_path("wtype") {
                for chunk in chunks {
                    let _ = std::process::Command::new(&wtype)
                        .arg(&chunk)
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .status()?;
                }
                Ok(())
            } else {
                Err(PlatformError::UnsupportedOnPlatform(
                    "wtype not found for Wayland Unicode synthesis".into(),
                ))
            }
        } else if let Some(xdotool) = Self::find_in_path("xdotool") {
            for chunk in chunks {
                let _ = std::process::Command::new(&xdotool)
                    .args(["type", "--clearmodifiers", "--delay", "0", "--", &chunk])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()?;
            }
            Ok(())
        } else {
            Err(PlatformError::UnsupportedOnPlatform(
                "no X11/Wayland text synthesis backend available".into(),
            ))
        };
        self.synthetic_in_flight.store(false, Ordering::SeqCst);
        self.revision.fetch_add(1, Ordering::SeqCst);
        result
    }

    async fn send_shift_return(&self) -> PlatformResult<()> {
        self.synthetic_in_flight.store(true, Ordering::SeqCst);
        let res = if std::env::var_os("DISPLAY").is_some() {
            // Shift_L (50), Return (36) on standard evdev X11 keymap
            Self::x11_fake_key_combo(&[(50, true), (36, true), (36, false), (50, false)])
        } else {
            Ok(())
        };
        self.synthetic_in_flight.store(false, Ordering::SeqCst);
        res
    }

    async fn send_paste_shortcut(&self) -> PlatformResult<()> {
        self.synthetic_in_flight.store(true, Ordering::SeqCst);
        let res = if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            if let Some(wtype) = Self::find_in_path("wtype") {
                std::process::Command::new(wtype)
                    .args(["-M", "ctrl", "-k", "v", "-m", "ctrl"])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()?;
                Ok(())
            } else {
                Ok(())
            }
        } else if std::env::var_os("DISPLAY").is_some() {
            // Control_L (37), v (55) on standard evdev X11 keymap
            Self::x11_fake_key_combo(&[(37, true), (55, true), (55, false), (37, false)])
        } else {
            Ok(())
        };
        self.synthetic_in_flight.store(false, Ordering::SeqCst);
        res
    }

    async fn send_chord_breaker(&self) -> PlatformResult<()> {
        if std::env::var_os("DISPLAY").is_some() {
            let _ = Self::x11_fake_key_combo(&[
                (NEUTRAL_CHORD_BREAKER_KEYCODE, true),
                (NEUTRAL_CHORD_BREAKER_KEYCODE, false),
            ]);
        }
        Ok(())
    }

    async fn query_focus_snapshot(&self, timeout_ms: u64) -> PlatformResult<FocusSnapshot> {
        let cap_ms = if timeout_ms == 0 { 300 } else { timeout_ms };
        let (x11_pid, x11_title) =
            tokio::task::spawn_blocking(Self::query_x11_active_window_pid_and_title)
                .await
                .ok()
                .flatten()
                .unwrap_or((0, String::new()));

        let atspi = tokio::time::timeout(
            Duration::from_millis(cap_ms),
            Self::query_atspi_focus_inner(),
        )
        .await
        .ok()
        .flatten();

        let exe_path = (x11_pid > 0)
            .then(|| std::fs::read_link(format!("/proc/{x11_pid}/exe")).ok())
            .flatten();
        let app_name = if !x11_title.is_empty() {
            x11_title
        } else if let Some((ref name, _, _, _)) = atspi {
            name.clone()
        } else {
            "unknown".into()
        };
        let app_id = exe_path
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("unknown")
            .to_string();

        let (_, is_password, is_web_document, caret_rect) =
            atspi.unwrap_or((String::new(), false, false, None));

        Ok(FocusSnapshot {
            app_pid: x11_pid,
            app_id,
            app_name,
            exe_path,
            element_role: None,
            is_password_or_secure: is_password,
            is_web_document,
            caret_rect,
            field_rect: None,
            preceding_3_chars: None,
            off_focus: x11_pid == 0 && std::env::var_os("DISPLAY").is_some(),
        })
    }

    async fn mutate_focused_text(
        &self,
        new_value: &str,
        _selection: Option<(usize, usize)>,
    ) -> PlatformResult<()> {
        let snap = self.query_focus_snapshot(250).await?;
        if snap.is_password_or_secure || snap.is_web_document {
            return Err(PlatformError::PermissionDenied(
                "refusing direct text mutation on secure or web document element".into(),
            ));
        }
        self.send_unicode_chunks(new_value, MAX_UNICODE_CHUNK_UTF16)
            .await
    }

    async fn reactivate_app(&self, pid: u32, timeout_ms: u64) -> PlatformResult<()> {
        let cap_ms = if timeout_ms == 0 { 220 } else { timeout_ms };
        if let Some(xdotool) = Self::find_in_path("xdotool") {
            let deadline = Instant::now() + Duration::from_millis(cap_ms);
            let out = std::process::Command::new(xdotool)
                .args(["search", "--pid", &pid.to_string(), "windowactivate"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()?;
            if out.success() || Instant::now() >= deadline {
                return Ok(());
            }
        }
        Ok(())
    }

    async fn run_ui_automation(
        &self,
        cmd: UiAutomationCommand,
    ) -> PlatformResult<UiAutomationResult> {
        match cmd.action.as_str() {
            "focus_snapshot" => {
                let snap = self.query_focus_snapshot(300).await?;
                Ok(UiAutomationResult {
                    ok: true,
                    payload: serde_json::to_value(snap)
                        .map_err(|e| PlatformError::Other(e.to_string()))?,
                })
            }
            "type_text" => {
                let text = cmd.value.unwrap_or_default();
                self.send_unicode_chunks(&text, MAX_UNICODE_CHUNK_UTF16)
                    .await?;
                Ok(UiAutomationResult {
                    ok: true,
                    payload: serde_json::json!({ "typed": text.len() }),
                })
            }
            other => Err(PlatformError::UnsupportedOnPlatform(format!(
                "unsupported Linux UI automation action '{other}'"
            ))),
        }
    }
}
