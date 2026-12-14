//! Linux global dictation shortcut integration for Hyprland (`hyprctl keyword bind/unbind`)
//! and Wayland `org.freedesktop.portal.GlobalShortcuts` (`zbus`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;

use tokio::process::Command;
use tokio::sync::{broadcast, Mutex};
use zbus::export::futures_core::Stream;
use zbus::zvariant::{OwnedObjectPath, Value};
use zbus::{Connection, Proxy};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShortcutBackendKind {
    Hyprland,
    Portal,
    InApp,
}

impl ShortcutBackendKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Hyprland => "hyprland",
            Self::Portal => "portal",
            Self::InApp => "in_app",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DictationShortcutSpec {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub super_key: bool,
    pub key_label: String,
    pub is_modifier_only: bool,
    pub side: String, // "left" | "right" | "either" | "both"
    pub hold_mode: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortcutBindReport {
    pub backend: ShortcutBackendKind,
    pub active: bool,
    pub hyprland_snippet: String,
    pub detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortalShortcutEvent {
    Activated,
    Deactivated,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RegisteredHyprBind {
    keyword: String, // "bind" or "bindr"
    mods: String,
    key: String,
}

#[derive(Default)]
struct ShortcutManagerInner {
    registered_hypr_binds: Vec<RegisteredHyprBind>,
    portal_session_path: Option<String>,
    portal_active: bool,
    last_error: Option<String>,
}

pub struct LinuxGlobalShortcutManager {
    inner: Arc<Mutex<ShortcutManagerInner>>,
    events_tx: broadcast::Sender<PortalShortcutEvent>,
    portal_tasks: std::sync::Mutex<Vec<tokio::task::AbortHandle>>,
}

impl Default for LinuxGlobalShortcutManager {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for LinuxGlobalShortcutManager {
    fn drop(&mut self) {
        self.abort_portal_tasks();
    }
}

impl LinuxGlobalShortcutManager {
    #[must_use]
    pub fn new() -> Self {
        let (events_tx, _) = broadcast::channel(32);
        Self {
            inner: Arc::new(Mutex::new(ShortcutManagerInner::default())),
            events_tx,
            portal_tasks: std::sync::Mutex::new(Vec::new()),
        }
    }

    fn abort_portal_tasks(&self) {
        if let Ok(mut tasks) = self.portal_tasks.lock() {
            for handle in tasks.drain(..) {
                handle.abort();
            }
        }
    }

    #[must_use]
    pub fn subscribe_events(&self) -> broadcast::Receiver<PortalShortcutEvent> {
        self.events_tx.subscribe()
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

    #[must_use]
    pub fn is_hyprland_session() -> bool {
        std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some_and(|v| !v.is_empty())
    }

    #[must_use]
    pub fn is_wayland_session() -> bool {
        std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
    }

    /// Formats Hyprland `(mods, key)` pair cleanly for both combos and single-modifier triggers.
    #[must_use]
    pub fn format_hyprland_mods_and_key(spec: &DictationShortcutSpec) -> (String, String) {
        let side = spec.side.trim().to_ascii_lowercase();
        let is_right = side == "right";

        if spec.is_modifier_only {
            let mod_key = if spec.ctrl {
                if is_right {
                    "Control_R"
                } else {
                    "Control_L"
                }
            } else if spec.alt {
                if is_right {
                    "Alt_R"
                } else {
                    "Alt_L"
                }
            } else if spec.super_key {
                if is_right {
                    "Super_R"
                } else {
                    "Super_L"
                }
            } else if spec.shift {
                if is_right {
                    "Shift_R"
                } else {
                    "Shift_L"
                }
            } else {
                "Alt_R"
            };
            // On press (`bind`), no prior modifier mask is required for single-modifier press.
            return (String::new(), mod_key.to_string());
        }

        let mut mods = Vec::new();
        if spec.super_key {
            mods.push("SUPER");
        }
        if spec.ctrl {
            mods.push("CTRL");
        }
        if spec.alt {
            mods.push("ALT");
        }
        if spec.shift {
            mods.push("SHIFT");
        }

        let clean_key = match spec.key_label.trim().to_ascii_lowercase().as_str() {
            " " | "space" => "space".to_string(),
            "return" | "enter" => "Return".to_string(),
            "escape" | "esc" => "Escape".to_string(),
            "tab" => "Tab".to_string(),
            "backspace" => "BackSpace".to_string(),
            other if !other.is_empty() => {
                // Keep single-letter uppercase or raw XKB keysym name
                if other.len() == 1 {
                    other.to_ascii_uppercase()
                } else {
                    spec.key_label.trim().to_string()
                }
            }
            _ => "space".to_string(),
        };

        (mods.join(" "), clean_key)
    }

    /// Formats the XDG GlobalShortcuts preferred trigger string (e.g. `"ALT+space"`).
    #[must_use]
    pub fn format_portal_trigger(spec: &DictationShortcutSpec) -> String {
        let mut parts = Vec::new();
        if spec.super_key {
            parts.push("LOGO".to_string());
        }
        if spec.ctrl {
            parts.push("CTRL".to_string());
        }
        if spec.alt {
            parts.push("ALT".to_string());
        }
        if spec.shift {
            parts.push("SHIFT".to_string());
        }
        if !spec.is_modifier_only && !spec.key_label.trim().is_empty() {
            parts.push(spec.key_label.trim().to_string());
        }
        if parts.is_empty() {
            "ALT".to_string()
        } else {
            parts.join("+")
        }
    }

    /// Strips any Linux `/proc/self/exe` `" (deleted)"` suffix and shell-quotes the executable
    /// path when it contains spaces or shell metacharacters.
    #[must_use]
    pub fn shell_quote_exe(exe_path: &Path) -> String {
        let raw = exe_path.to_string_lossy();
        let clean = raw.strip_suffix(" (deleted)").unwrap_or(&raw);
        if clean.is_empty() {
            return "dictator-liberated-desktop".to_string();
        }
        let needs_quotes = clean.bytes().any(|b| {
            b.is_ascii_whitespace()
                || matches!(
                    b,
                    b'\'' | b'"' | b'(' | b')' | b'$' | b'`' | b'\\' | b';' | b'&' | b'|' | b'<' | b'>'
                )
        });
        if !needs_quotes {
            clean.to_string()
        } else {
            format!("'{}'", clean.replace('\'', "'\\''"))
        }
    }

    /// Resolves Hyprland's IPC event socket (`.socket2.sock`) if running in a Hyprland session.
    #[must_use]
    pub fn hyprland_event_socket_path() -> Option<PathBuf> {
        let sig = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").ok()?;
        let sig = sig.trim();
        if sig.is_empty() {
            return None;
        }
        if let Some(xdg) = std::env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty()) {
            let p = PathBuf::from(xdg)
                .join("hypr")
                .join(sig)
                .join(".socket2.sock");
            if p.exists() {
                return Some(p);
            }
        }
        let fallback = PathBuf::from("/tmp/hypr").join(sig).join(".socket2.sock");
        if fallback.exists() {
            Some(fallback)
        } else {
            None
        }
    }

    /// Watches Hyprland's `.socket2.sock` for `configreloaded>>` events and invokes `on_reload`
    /// (debounced 300ms) so runtime dictation keybinds are automatically restored after theme
    /// switches, monitor reloads, or `hyprctl reload`.
    pub async fn watch_hyprland_config_reloads(
        mut shutdown_rx: tokio::sync::watch::Receiver<bool>,
        on_reload: Arc<dyn Fn() + Send + Sync>,
    ) {
        use tokio::io::{AsyncBufReadExt, BufReader};
        use tokio::net::UnixStream;

        if !Self::is_hyprland_session() {
            return;
        }

        loop {
            if *shutdown_rx.borrow() {
                break;
            }
            let Some(sock_path) = Self::hyprland_event_socket_path() else {
                tokio::select! {
                    _ = shutdown_rx.changed() => {
                        if *shutdown_rx.borrow() { break; }
                    }
                    _ = tokio::time::sleep(std::time::Duration::from_secs(5)) => {}
                }
                continue;
            };

            let Ok(stream) = UnixStream::connect(&sock_path).await else {
                tokio::select! {
                    _ = shutdown_rx.changed() => {
                        if *shutdown_rx.borrow() { break; }
                    }
                    _ = tokio::time::sleep(std::time::Duration::from_secs(3)) => {}
                }
                continue;
            };

            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            let mut last_trigger =
                std::time::Instant::now() - std::time::Duration::from_secs(10);

            loop {
                line.clear();
                tokio::select! {
                    changed = shutdown_rx.changed() => {
                        if changed.is_err() || *shutdown_rx.borrow() {
                            return;
                        }
                    }
                    read_res = reader.read_line(&mut line) => {
                        match read_res {
                            Ok(0) | Err(_) => break,
                            Ok(_) => {
                                if line.starts_with("configreloaded>>")
                                    && last_trigger.elapsed() >= std::time::Duration::from_millis(300)
                                {
                                    last_trigger = std::time::Instant::now();
                                    on_reload();
                                }
                            }
                        }
                    }
                }
            }

            tokio::select! {
                _ = shutdown_rx.changed() => {
                    if *shutdown_rx.borrow() { break; }
                }
                _ = tokio::time::sleep(std::time::Duration::from_secs(2)) => {}
            }
        }
    }

    #[must_use]
    pub fn build_hyprland_snippet(spec: &DictationShortcutSpec, exe_path: &Path) -> String {
        let exe_str = Self::shell_quote_exe(exe_path);
        let (mods, key) = Self::format_hyprland_mods_and_key(spec);
        if spec.hold_mode {
            let release_mods = if spec.is_modifier_only {
                if spec.ctrl {
                    "CTRL"
                } else if spec.alt {
                    "ALT"
                } else if spec.super_key {
                    "SUPER"
                } else if spec.shift {
                    "SHIFT"
                } else {
                    ""
                }
            } else {
                mods.as_str()
            };
            format!(
                "bind = {mods}, {key}, exec, {exe_str} --dictation-start\nbindr = {release_mods}, {key}, exec, {exe_str} --dictation-stop"
            )
        } else {
            format!("bind = {mods}, {key}, exec, {exe_str} --dictation-toggle")
        }
    }

    pub(crate) fn validate_hyprctl_output(
        args: &[&str],
        success: bool,
        stdout: &str,
        stderr: &str,
    ) -> Result<(), String> {
        let stdout_trimmed = stdout.trim();
        let stderr_trimmed = stderr.trim();
        let msg = if stderr_trimmed.is_empty() {
            stdout_trimmed
        } else {
            stderr_trimmed
        };
        if !success {
            return Err(format!("System shortcut registration error: {msg}"));
        }
        if args.first().copied() == Some("eval") {
            let is_ok =
                stdout_trimmed == "ok" || stdout_trimmed.lines().any(|l| l.trim() == "ok");
            if !is_ok {
                return Err(format!("System shortcut registration error: {msg}"));
            }
            return Ok(());
        }
        if args.first().copied() == Some("keyword") {
            let combined_lower = format!("{stdout_trimmed}\n{stderr_trimmed}").to_ascii_lowercase();
            for bad in ["unknown", "error", "invalid", "not supported", "failed"] {
                if combined_lower.contains(bad) {
                    return Err(format!("System shortcut registration error: {msg}"));
                }
            }
            return Ok(());
        }
        if stdout_trimmed.eq_ignore_ascii_case("unknown request")
            || stdout_trimmed.starts_with("error:")
            || stdout_trimmed.starts_with("Err:")
        {
            return Err(format!("System shortcut registration error: {msg}"));
        }
        Ok(())
    }

    async fn run_hyprctl(args: &[&str]) -> Result<(), String> {
        let hyprctl = Self::find_in_path("hyprctl")
            .ok_or_else(|| "System shortcut registration unavailable".to_string())?;
        let out = Command::new(hyprctl)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .await
            .map_err(|e| format!("System shortcut registration failed: {e}"))?;
        let stderr = String::from_utf8_lossy(&out.stderr);
        let stdout = String::from_utf8_lossy(&out.stdout);
        Self::validate_hyprctl_output(args, out.status.success(), &stdout, &stderr)
    }

    fn format_lua_bind_combo(mods: &str, key: &str) -> String {
        let mut parts: Vec<&str> = mods.split_whitespace().filter(|p| !p.is_empty()).collect();
        if !key.trim().is_empty() {
            parts.push(key.trim());
        }
        parts.join(" + ")
    }

    fn lua_escape(s: &str) -> String {
        s.replace('\\', "\\\\").replace('"', "\\\"")
    }

    pub async fn unbind_all(&self) {
        self.abort_portal_tasks();
        let binds = {
            let mut st = self.inner.lock().await;
            st.portal_active = false;
            st.portal_session_path = None;
            std::mem::take(&mut st.registered_hypr_binds)
        };
        if Self::is_hyprland_session() {
            let _ = Self::run_hyprctl(&[
                "eval",
                "if _G.__dictator_liberated_dictation_binds then for _, b in ipairs(_G.__dictator_liberated_dictation_binds) do b:set_enabled(false) end; _G.__dictator_liberated_dictation_binds = nil end; if _G.__senator_dictation_binds then for _, b in ipairs(_G.__senator_dictation_binds) do b:set_enabled(false) end; _G.__senator_dictation_binds = nil end; return 'ok'",
            ])
            .await;
            for b in binds {
                if b.keyword != "lua" {
                    let spec_arg = format!("{}, {}", b.mods, b.key);
                    let _ = Self::run_hyprctl(&["keyword", "unbind", &spec_arg]).await;
                }
            }
        }
    }

    async fn try_register_portal_shortcut(
        &self,
        spec: &DictationShortcutSpec,
    ) -> Result<String, String> {
        let conn = Connection::session()
            .await
            .map_err(|e| format!("D-Bus session unavailable: {e}"))?;
        let proxy = Proxy::new(
            &conn,
            "org.freedesktop.portal.Desktop",
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.GlobalShortcuts",
        )
        .await
        .map_err(|e| format!("System global shortcut service unavailable: {e}"))?;

        let token_suffix = format!(
            "dictator_liberated_{}_{}",
            std::process::id(),
            chrono::Utc::now().timestamp_millis()
        );
        let mut create_opts: HashMap<&str, Value<'_>> = HashMap::new();
        create_opts.insert("handle_token", Value::from(token_suffix.as_str()));
        create_opts.insert("session_handle_token", Value::from(token_suffix.as_str()));

        let req_path: OwnedObjectPath = proxy
            .call("CreateSession", &(create_opts,))
            .await
            .map_err(|e| format!("System shortcut session setup failed: {e}"))?;

        // Wait briefly for Response signal or fallback to predictable session handle
        let sender_name = conn
            .unique_name()
            .map(|n| n.as_str().trim_start_matches(':').replace('.', "_"))
            .unwrap_or_else(|| "dictator-liberated".to_string());
        let session_path_str =
            format!("/org/freedesktop/portal/desktop/session/{sender_name}/{token_suffix}");
        let session_path = OwnedObjectPath::try_from(session_path_str.clone()).unwrap_or(req_path);

        let trigger = Self::format_portal_trigger(spec);
        let mut shortcut_props: HashMap<&str, Value<'_>> = HashMap::new();
        shortcut_props.insert("description", Value::from("Toggle Dictator voice dictation"));
        shortcut_props.insert("preferred_trigger", Value::from(trigger.as_str()));

        let shortcuts: Vec<(&str, HashMap<&str, Value<'_>>)> =
            vec![("dictator_liberated_dictation_toggle", shortcut_props)];
        let bind_token = format!("{token_suffix}_bind");
        let mut bind_opts: HashMap<&str, Value<'_>> = HashMap::new();
        bind_opts.insert("handle_token", Value::from(bind_token.as_str()));

        let _: OwnedObjectPath = proxy
            .call("BindShortcuts", &(&session_path, shortcuts, "", bind_opts))
            .await
            .map_err(|e| format!("System shortcut binding failed: {e}"))?;

        // Subscribe to Activated/Deactivated signals in a single tracked task aborted on unbind/Drop.
        self.abort_portal_tasks();
        let tx = self.events_tx.clone();
        let conn_bg = conn.clone();
        let join = tokio::spawn(async move {
            let Ok(bg_proxy) = Proxy::new(
                &conn_bg,
                "org.freedesktop.portal.Desktop",
                "/org/freedesktop/portal/desktop",
                "org.freedesktop.portal.GlobalShortcuts",
            )
            .await
            else {
                return;
            };
            let mut act_stream = bg_proxy.receive_signal("Activated").await.ok();
            let mut deact_stream = bg_proxy.receive_signal("Deactivated").await.ok();
            loop {
                tokio::select! {
                    item = async {
                        match act_stream.as_mut() {
                            Some(s) => std::future::poll_fn(|cx: &mut std::task::Context<'_>| {
                                std::pin::Pin::new(&mut *s).poll_next(cx)
                            }).await,
                            None => std::future::pending().await,
                        }
                    } => {
                        if item.is_some() {
                            let _ = tx.send(PortalShortcutEvent::Activated);
                        } else {
                            act_stream = None;
                            if deact_stream.is_none() {
                                break;
                            }
                        }
                    }
                    item = async {
                        match deact_stream.as_mut() {
                            Some(s) => std::future::poll_fn(|cx: &mut std::task::Context<'_>| {
                                std::pin::Pin::new(&mut *s).poll_next(cx)
                            }).await,
                            None => std::future::pending().await,
                        }
                    } => {
                        if item.is_some() {
                            let _ = tx.send(PortalShortcutEvent::Deactivated);
                        } else {
                            deact_stream = None;
                            if act_stream.is_none() {
                                break;
                            }
                        }
                    }
                }
            }
        });
        if let Ok(mut tasks) = self.portal_tasks.lock() {
            tasks.push(join.abort_handle());
        }

        Ok(session_path_str)
    }

    pub async fn apply_binding(
        &self,
        spec: &DictationShortcutSpec,
        exe_path: &Path,
    ) -> ShortcutBindReport {
        self.unbind_all().await;
        let hyprland_snippet = Self::build_hyprland_snippet(spec, exe_path);

        if Self::is_hyprland_session() {
            let (mods, key) = Self::format_hyprland_mods_and_key(spec);
            let exe_str = Self::shell_quote_exe(exe_path);
            if spec.hold_mode {
                let release_mods = if spec.is_modifier_only {
                    if spec.ctrl {
                        "CTRL"
                    } else if spec.alt {
                        "ALT"
                    } else if spec.super_key {
                        "SUPER"
                    } else if spec.shift {
                        "SHIFT"
                    } else {
                        ""
                    }
                } else {
                    mods.as_str()
                };
                let press_combo = Self::format_lua_bind_combo(&mods, &key);
                let release_combo = Self::format_lua_bind_combo(release_mods, &key);
                let start_cmd = Self::lua_escape(&format!("{exe_str} --dictation-start"));
                let stop_cmd = Self::lua_escape(&format!("{exe_str} --dictation-stop"));
                let lua_eval = format!(
                    "_G.__dictator_liberated_dictation_binds = {{ \
                        hl.bind(\"{}\", hl.dsp.exec_cmd(\"{start_cmd}\")), \
                        hl.bind(\"{}\", hl.dsp.exec_cmd(\"{stop_cmd}\"), {{ release = true }}) \
                    }}; return \"ok\"",
                    Self::lua_escape(&press_combo),
                    Self::lua_escape(&release_combo),
                );
                if Self::run_hyprctl(&["eval", &lua_eval]).await.is_ok() {
                    let mut st = self.inner.lock().await;
                    st.registered_hypr_binds = vec![RegisteredHyprBind {
                        keyword: "lua".into(),
                        mods,
                        key: key.clone(),
                    }];
                    st.last_error = None;
                    return ShortcutBindReport {
                        backend: ShortcutBackendKind::Hyprland,
                        active: true,
                        hyprland_snippet,
                        detail: format!("System hold shortcut active on {key}"),
                    };
                }

                let start_arg = format!("{mods}, {key}, exec, {exe_str} --dictation-start");
                let stop_arg = format!("{release_mods}, {key}, exec, {exe_str} --dictation-stop");
                let r1 = Self::run_hyprctl(&["keyword", "bind", &start_arg]).await;
                let r2 = Self::run_hyprctl(&["keyword", "bindr", &stop_arg]).await;
                match (r1, r2) {
                    (Ok(()), Ok(())) => {
                        let mut st = self.inner.lock().await;
                        st.registered_hypr_binds = vec![
                            RegisteredHyprBind {
                                keyword: "bind".into(),
                                mods: mods.clone(),
                                key: key.clone(),
                            },
                            RegisteredHyprBind {
                                keyword: "bindr".into(),
                                mods: release_mods.to_string(),
                                key: key.clone(),
                            },
                        ];
                        st.last_error = None;
                        return ShortcutBindReport {
                            backend: ShortcutBackendKind::Hyprland,
                            active: true,
                            hyprland_snippet,
                            detail: format!("System hold shortcut active on {key}"),
                        };
                    }
                    (Err(e), _) | (_, Err(e)) => {
                        let mut st = self.inner.lock().await;
                        st.last_error = Some(e.clone());
                        return ShortcutBindReport {
                            backend: ShortcutBackendKind::Hyprland,
                            active: false,
                            hyprland_snippet,
                            detail: e,
                        };
                    }
                }
            } else {
                let toggle_combo = Self::format_lua_bind_combo(&mods, &key);
                let toggle_cmd = Self::lua_escape(&format!("{exe_str} --dictation-toggle"));
                let lua_eval = format!(
                    "_G.__dictator_liberated_dictation_binds = {{ hl.bind(\"{}\", hl.dsp.exec_cmd(\"{toggle_cmd}\")) }}; return \"ok\"",
                    Self::lua_escape(&toggle_combo),
                );
                if Self::run_hyprctl(&["eval", &lua_eval]).await.is_ok() {
                    let mut st = self.inner.lock().await;
                    st.registered_hypr_binds = vec![RegisteredHyprBind {
                        keyword: "lua".into(),
                        mods,
                        key: key.clone(),
                    }];
                    st.last_error = None;
                    return ShortcutBindReport {
                        backend: ShortcutBackendKind::Hyprland,
                        active: true,
                        hyprland_snippet,
                        detail: format!("System global shortcut active on {key}"),
                    };
                }

                let bind_arg = format!("{mods}, {key}, exec, {exe_str} --dictation-toggle");
                match Self::run_hyprctl(&["keyword", "bind", &bind_arg]).await {
                    Ok(()) => {
                        let mut st = self.inner.lock().await;
                        st.registered_hypr_binds = vec![RegisteredHyprBind {
                            keyword: "bind".into(),
                            mods,
                            key: key.clone(),
                        }];
                        st.last_error = None;
                        return ShortcutBindReport {
                            backend: ShortcutBackendKind::Hyprland,
                            active: true,
                            hyprland_snippet,
                            detail: format!("System global shortcut active on {key}"),
                        };
                    }
                    Err(e) => {
                        let mut st = self.inner.lock().await;
                        st.last_error = Some(e.clone());
                        return ShortcutBindReport {
                            backend: ShortcutBackendKind::Hyprland,
                            active: false,
                            hyprland_snippet,
                            detail: e,
                        };
                    }
                }
            }
        }

        if Self::is_wayland_session() {
            match self.try_register_portal_shortcut(spec).await {
                Ok(session_path) => {
                    let mut st = self.inner.lock().await;
                    st.portal_session_path = Some(session_path);
                    st.portal_active = true;
                    st.last_error = None;
                    return ShortcutBindReport {
                        backend: ShortcutBackendKind::Portal,
                        active: true,
                        hyprland_snippet,
                        detail: "System global shortcut active".into(),
                    };
                }
                Err(e) => {
                    let mut st = self.inner.lock().await;
                    st.portal_active = false;
                    st.last_error = Some(e.clone());
                    return ShortcutBindReport {
                        backend: ShortcutBackendKind::Portal,
                        active: false,
                        hyprland_snippet,
                        detail: e,
                    };
                }
            }
        }

        ShortcutBindReport {
            backend: ShortcutBackendKind::InApp,
            active: false,
            hyprland_snippet,
            detail: "Using in-app dictation controls".into(),
        }
    }

    pub async fn status(
        &self,
        spec: &DictationShortcutSpec,
        exe_path: &Path,
    ) -> ShortcutBindReport {
        let hyprland_snippet = Self::build_hyprland_snippet(spec, exe_path);
        let st = self.inner.lock().await;
        if Self::is_hyprland_session() {
            let active = !st.registered_hypr_binds.is_empty();
            let detail = if active {
                "System global shortcut active".into()
            } else if let Some(err) = &st.last_error {
                err.clone()
            } else {
                "Click Register system shortcut or enable Dictation to bind system-wide".into()
            };
            return ShortcutBindReport {
                backend: ShortcutBackendKind::Hyprland,
                active,
                hyprland_snippet,
                detail,
            };
        }
        if Self::is_wayland_session() {
            let active = st.portal_active;
            let detail = if active {
                "System global shortcut active".into()
            } else if let Some(err) = &st.last_error {
                err.clone()
            } else {
                "Click Register system shortcut or enable Dictation to bind system-wide".into()
            };
            return ShortcutBindReport {
                backend: ShortcutBackendKind::Portal,
                active,
                hyprland_snippet,
                detail,
            };
        }
        ShortcutBindReport {
            backend: ShortcutBackendKind::InApp,
            active: false,
            hyprland_snippet,
            detail: "Using in-app dictation controls".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_single_modifier_and_combo_hyprland_binds_cleanly() {
        let right_ctrl = DictationShortcutSpec {
            ctrl: true,
            alt: false,
            shift: false,
            super_key: false,
            key_label: "Ctrl".into(),
            is_modifier_only: true,
            side: "right".into(),
            hold_mode: false,
        };
        assert_eq!(
            LinuxGlobalShortcutManager::format_hyprland_mods_and_key(&right_ctrl),
            (String::new(), "Control_R".to_string())
        );

        let alt_space_hold = DictationShortcutSpec {
            ctrl: false,
            alt: true,
            shift: false,
            super_key: false,
            key_label: "Space".into(),
            is_modifier_only: false,
            side: "either".into(),
            hold_mode: true,
        };
        let snippet = LinuxGlobalShortcutManager::build_hyprland_snippet(
            &alt_space_hold,
            Path::new("/usr/bin/dictator-liberated-desktop"),
        );
        assert!(
            snippet.contains("bind = ALT, space, exec, /usr/bin/dictator-liberated-desktop --dictation-start")
        );
        assert!(
            snippet.contains("bindr = ALT, space, exec, /usr/bin/dictator-liberated-desktop --dictation-stop")
        );
    }

    #[tokio::test]
    async fn unbind_all_and_drop_abort_tracked_portal_tasks_and_details_are_neutral() {
        let mgr = LinuxGlobalShortcutManager::new();
        let dummy = tokio::spawn(std::future::pending::<()>());
        mgr.portal_tasks.lock().unwrap().push(dummy.abort_handle());
        assert_eq!(mgr.portal_tasks.lock().unwrap().len(), 1);
        mgr.unbind_all().await;
        assert_eq!(mgr.portal_tasks.lock().unwrap().len(), 0);
        tokio::task::yield_now().await;
        assert!(dummy.is_finished());

        let dummy2 = tokio::spawn(std::future::pending::<()>());
        let handle2 = dummy2.abort_handle();
        mgr.portal_tasks.lock().unwrap().push(handle2);
        drop(mgr);
        tokio::task::yield_now().await;
        assert!(dummy2.is_finished());

        let spec = DictationShortcutSpec {
            ctrl: false,
            alt: true,
            shift: false,
            super_key: false,
            key_label: "Space".into(),
            is_modifier_only: false,
            side: "either".into(),
            hold_mode: false,
        };
        let mgr2 = LinuxGlobalShortcutManager::new();
        let report = mgr2.status(&spec, Path::new("/usr/bin/dictator-liberated-desktop")).await;
        let lower = report.detail.to_ascii_lowercase();
        for forbidden in ["hyprland", "wayland", "x11", "xorg", "gnome", "kde", "sway", "cinnamon", "macos", "globalshortcuts portal"] {
            assert!(!lower.contains(forbidden), "detail leaked '{forbidden}': {}", report.detail);
        }
    }

    #[test]
    fn validate_hyprctl_output_rejects_non_lua_eval_and_accepts_ok() {
        assert!(LinuxGlobalShortcutManager::validate_hyprctl_output(
            &["eval", "return 'ok'"],
            true,
            "eval is only supported with the lua config manager",
            "",
        )
        .is_err());

        assert!(LinuxGlobalShortcutManager::validate_hyprctl_output(
            &["eval", "return 'ok'"],
            true,
            "ok",
            "",
        )
        .is_ok());

        assert!(LinuxGlobalShortcutManager::validate_hyprctl_output(
            &["keyword", "bind", ", F8, exec, foo"],
            true,
            "ok",
            "",
        )
        .is_ok());

        assert!(LinuxGlobalShortcutManager::validate_hyprctl_output(
            &["keyword", "bind", ", F8, exec, foo"],
            true,
            "Invalid dispatcher",
            "",
        )
        .is_err());

        assert!(LinuxGlobalShortcutManager::validate_hyprctl_output(
            &["keyword", "bind", ", F8, exec, foo"],
            false,
            "ok",
            "failed",
        )
        .is_err());
    }

    #[test]
    fn shell_quote_exe_strips_deleted_suffix_and_quotes_spaces() {
        assert_eq!(
            LinuxGlobalShortcutManager::shell_quote_exe(Path::new(
                "/usr/bin/dictator-liberated-desktop"
            )),
            "/usr/bin/dictator-liberated-desktop"
        );
        assert_eq!(
            LinuxGlobalShortcutManager::shell_quote_exe(Path::new(
                "/home/user/target/release/dictator-liberated-desktop (deleted)"
            )),
            "/home/user/target/release/dictator-liberated-desktop"
        );
        assert_eq!(
            LinuxGlobalShortcutManager::shell_quote_exe(Path::new(
                "/home/my user/dictator-liberated-desktop (deleted)"
            )),
            "'/home/my user/dictator-liberated-desktop'"
        );
    }
}
