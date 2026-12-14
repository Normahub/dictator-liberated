//! Contract 2.11: Linux single-instance `flock`, XDG autostart, SNI tray state,
//! `org.freedesktop.portal.Settings` appearance/reduce-motion stream, and dialogs/file manager.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use dictator_liberated_platform_common::{
    AppPresenceAndTray, AppearanceSnapshot, AutostartOutcome, FileDialogSpec, HapticPattern,
    ModalAlertOutcome, ModalAlertSpec, PlatformError, PlatformResult, SingleInstanceGuard,
    TrayVisualState,
};
use tokio::sync::broadcast;
use zbus::{Connection, Proxy};

const AUTOSTART_DESKTOP_FILENAME: &str = "dictator-liberated-desktop.desktop";
const PORTAL_DBUS_TIMEOUT: Duration = Duration::from_secs(2);

pub struct LinuxPresenceAndTray {
    held_locks: Arc<Mutex<Vec<(PathBuf, File)>>>,
    tray_only: Arc<Mutex<bool>>,
    tray_state: Arc<Mutex<(TrayVisualState, String, String)>>,
    appearance: Arc<Mutex<AppearanceSnapshot>>,
    appearance_tx: broadcast::Sender<AppearanceSnapshot>,
    portal_started: Arc<std::sync::atomic::AtomicBool>,
    portal_task: Mutex<Option<tokio::task::AbortHandle>>,
}

impl Default for LinuxPresenceAndTray {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for LinuxPresenceAndTray {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.portal_task.lock() {
            if let Some(handle) = guard.take() {
                handle.abort();
            }
        }
    }
}

impl LinuxPresenceAndTray {
    #[must_use]
    pub fn new() -> Self {
        let (appearance_tx, _) = broadcast::channel(16);
        let initial = Self::probe_env_appearance();
        Self {
            held_locks: Arc::new(Mutex::new(Vec::new())),
            tray_only: Arc::new(Mutex::new(false)),
            tray_state: Arc::new(Mutex::new((
                TrayVisualState::Active,
                "Dictator".into(),
                "Dictator".into(),
            ))),
            appearance: Arc::new(Mutex::new(initial)),
            appearance_tx,
            portal_started: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            portal_task: Mutex::new(None),
        }
    }

    fn probe_env_appearance() -> AppearanceSnapshot {
        let locale = std::env::var("LC_ALL")
            .or_else(|_| std::env::var("LANG"))
            .unwrap_or_else(|_| "en".into())
            .split('.')
            .next()
            .unwrap_or("en")
            .to_string();
        let dpi_scale = std::env::var("GDK_SCALE")
            .ok()
            .and_then(|s| s.parse::<f32>().ok())
            .filter(|&v| v > 0.0)
            .unwrap_or(1.0);
        let reduce_motion = std::env::var("GTK_ENABLE_ANIMATIONS")
            .is_ok_and(|v| v == "0" || v.eq_ignore_ascii_case("false"));
        let dark_mode =
            std::env::var("GTK_THEME").is_ok_and(|t| t.to_ascii_lowercase().contains("dark"));

        AppearanceSnapshot {
            dark_mode,
            reduce_motion,
            dpi_scale,
            window_occluded: false,
            locale,
        }
    }

    fn autostart_file_path() -> PlatformResult<PathBuf> {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .ok_or_else(|| PlatformError::NotFound("HOME/XDG_CONFIG_HOME not set".into()))?;
        Ok(base.join("autostart").join(AUTOSTART_DESKTOP_FILENAME))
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

    async fn query_portal_appearance(&self) {
        let Ok(Ok(conn)) = tokio::time::timeout(PORTAL_DBUS_TIMEOUT, Connection::session()).await
        else {
            return;
        };
        let Ok(Ok(proxy)) = tokio::time::timeout(
            PORTAL_DBUS_TIMEOUT,
            Proxy::new(
                &conn,
                "org.freedesktop.portal.Desktop",
                "/org/freedesktop/portal/desktop",
                "org.freedesktop.portal.Settings",
            ),
        )
        .await
        else {
            return;
        };

        if let Ok(Ok(val)) = tokio::time::timeout(
            PORTAL_DBUS_TIMEOUT,
            proxy.call::<_, _, zbus::zvariant::OwnedValue>(
                "ReadOne",
                &("org.freedesktop.appearance", "color-scheme"),
            ),
        )
        .await
        {
            if let Ok(scheme) = u32::try_from(val) {
                if let Ok(mut guard) = self.appearance.lock() {
                    guard.dark_mode = scheme == 1;
                }
            }
        }
        if let Ok(Ok(val)) = tokio::time::timeout(
            PORTAL_DBUS_TIMEOUT,
            proxy.call::<_, _, zbus::zvariant::OwnedValue>(
                "ReadOne",
                &("org.gnome.desktop.interface", "enable-animations"),
            ),
        )
        .await
        {
            if let Ok(enabled) = bool::try_from(val) {
                if let Ok(mut guard) = self.appearance.lock() {
                    guard.reduce_motion = !enabled;
                }
            }
        }
    }

    fn ensure_portal_stream(&self) {
        if self
            .portal_started
            .swap(true, std::sync::atomic::Ordering::SeqCst)
        {
            return;
        }
        let appearance = self.appearance.clone();
        let tx = self.appearance_tx.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            let join = handle.spawn(async move {
                let Ok(conn) = Connection::session().await else {
                    return;
                };
                let Ok(proxy) = Proxy::new(
                    &conn,
                    "org.freedesktop.portal.Desktop",
                    "/org/freedesktop/portal/desktop",
                    "org.freedesktop.portal.Settings",
                )
                .await
                else {
                    return;
                };
                use futures_lite_or_poll::StreamExtShim;
                if let Ok(mut stream) = proxy.receive_signal("SettingChanged").await {
                    while let Some(msg) = stream.next_item().await {
                        if let Ok((ns, key, val)) =
                            msg.body()
                                .deserialize::<(String, String, zbus::zvariant::OwnedValue)>()
                        {
                            let mut changed = false;
                            if let Ok(mut guard) = appearance.lock() {
                                if ns == "org.freedesktop.appearance" && key == "color-scheme" {
                                    if let Ok(scheme) = u32::try_from(val) {
                                        guard.dark_mode = scheme == 1;
                                        changed = true;
                                    }
                                } else if ns == "org.gnome.desktop.interface"
                                    && key == "enable-animations"
                                {
                                    if let Ok(enabled) = bool::try_from(val) {
                                        guard.reduce_motion = !enabled;
                                        changed = true;
                                    }
                                }
                                if changed {
                                    let _ = tx.send(guard.clone());
                                }
                            }
                        }
                    }
                }
            });
            if let Ok(mut guard) = self.portal_task.lock() {
                *guard = Some(join.abort_handle());
            }
        }
    }
}

mod futures_lite_or_poll {
    use std::pin::Pin;
    use std::task::Context;

    pub trait StreamExtShim<T> {
        async fn next_item(&mut self) -> Option<T>;
    }

    impl<S, T> StreamExtShim<T> for S
    where
        S: zbus::export::futures_core::Stream<Item = T> + Unpin,
    {
        async fn next_item(&mut self) -> Option<T> {
            std::future::poll_fn(|cx: &mut Context<'_>| Pin::new(&mut *self).poll_next(cx)).await
        }
    }
}

#[async_trait]
impl AppPresenceAndTray for LinuxPresenceAndTray {
    async fn acquire_single_instance(
        &self,
        lock_path: &Path,
        timeout_ms: u64,
    ) -> PlatformResult<SingleInstanceGuard> {
        if let Some(parent) = lock_path.parent() {
            if !parent.as_os_str().is_empty() {
                tokio::fs::create_dir_all(parent).await?;
            }
        }
        let deadline = Instant::now() + Duration::from_millis(timeout_ms.max(50));
        loop {
            let mut file = OpenOptions::new()
                .create(true)
                .truncate(false)
                .read(true)
                .write(true)
                .mode(0o600)
                .open(lock_path)?;
            // SAFETY: `flock` on a valid open file descriptor.
            let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
            if rc == 0 {
                let pid = std::process::id();
                let _ = file.set_len(0);
                let _ = writeln!(file, "{pid}");
                let _ = file.sync_data();
                self.held_locks
                    .lock()
                    .map_err(|_| PlatformError::Other("lock table poisoned".into()))?
                    .push((lock_path.to_path_buf(), file));
                return Ok(SingleInstanceGuard {
                    lock_path: lock_path.to_path_buf(),
                    pid,
                });
            }
            let err = io::Error::last_os_error();
            if err.kind() != io::ErrorKind::WouldBlock
                && err.raw_os_error() != Some(libc::EWOULDBLOCK)
            {
                return Err(PlatformError::Io(err));
            }
            if Instant::now() >= deadline {
                return Err(PlatformError::Conflict(format!(
                    "single-instance lock held at {}",
                    lock_path.display()
                )));
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    async fn activate_existing_instance(&self) -> PlatformResult<()> {
        if std::env::var_os("DISPLAY").is_some() {
            if let Some(wmctrl) = Self::find_in_path("wmctrl") {
                let _ = std::process::Command::new(wmctrl)
                    .args(["-a", "Dictator"])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
        }
        Ok(())
    }

    async fn set_tray_mode(&self, tray_only: bool) -> PlatformResult<()> {
        *self
            .tray_only
            .lock()
            .map_err(|_| PlatformError::Other("tray_only mutex poisoned".into()))? = tray_only;
        Ok(())
    }

    async fn set_autostart(&self, enabled: bool) -> PlatformResult<AutostartOutcome> {
        let desktop_path = Self::autostart_file_path()?;
        if !enabled {
            if desktop_path.exists() {
                tokio::fs::remove_file(&desktop_path).await?;
            }
            return Ok(AutostartOutcome::Removed);
        }

        if let Some(parent) = desktop_path.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("dictator-liberated-desktop"));
        let entry = format!(
            "[Desktop Entry]\n\
             Type=Application\n\
             Name=Dictator\n\
             Icon=dictator-liberated-desktop\n\
             StartupWMClass=dictator-liberated-desktop\n\
             Exec={} --login-launch\n\
             X-GNOME-Autostart-enabled=true\n\
             Terminal=false\n",
            exe.display()
        );
        tokio::fs::write(&desktop_path, entry).await?;
        Ok(AutostartOutcome::Configured)
    }

    async fn set_tray_icon(
        &self,
        state: TrayVisualState,
        tooltip: &str,
        a11y_label: &str,
    ) -> PlatformResult<()> {
        // BUG-29: Never register empty tooltip/title strings (prevents XAppStatusIcon warnings).
        let safe_tooltip = if tooltip.trim().is_empty() {
            "Dictator"
        } else {
            tooltip.trim()
        };
        let safe_a11y = if a11y_label.trim().is_empty() {
            "Dictator"
        } else {
            a11y_label.trim()
        };
        *self
            .tray_state
            .lock()
            .map_err(|_| PlatformError::Other("tray_state mutex poisoned".into()))? =
            (state, safe_tooltip.to_string(), safe_a11y.to_string());
        Ok(())
    }

    async fn current_appearance(&self) -> PlatformResult<AppearanceSnapshot> {
        self.query_portal_appearance().await;
        self.appearance
            .lock()
            .map(|g| g.clone())
            .map_err(|_| PlatformError::Other("appearance mutex poisoned".into()))
    }

    async fn window_occlusion_and_theme_stream(
        &self,
    ) -> PlatformResult<broadcast::Receiver<AppearanceSnapshot>> {
        self.ensure_portal_stream();
        Ok(self.appearance_tx.subscribe())
    }

    async fn show_modal_alert(&self, spec: ModalAlertSpec) -> PlatformResult<ModalAlertOutcome> {
        if let Some(zenity) = Self::find_in_path("zenity") {
            if std::env::var_os("DISPLAY").is_some()
                || std::env::var_os("WAYLAND_DISPLAY").is_some()
            {
                let mut cmd = tokio::process::Command::new(zenity);
                cmd.args([
                    "--question",
                    "--title",
                    &spec.title,
                    "--text",
                    &spec.message,
                    "--ok-label",
                    &spec.primary_label,
                ]);
                if let Some(sec) = &spec.secondary_label {
                    cmd.args(["--cancel-label", sec]);
                }
                let status = cmd
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .await?;
                return Ok(ModalAlertOutcome {
                    primary_clicked: status.success(),
                    suppressed: false,
                });
            }
        }
        Ok(ModalAlertOutcome {
            primary_clicked: false,
            suppressed: false,
        })
    }

    async fn open_file_dialog(&self, spec: FileDialogSpec) -> PlatformResult<Option<PathBuf>> {
        let has_gui = std::env::var_os("DISPLAY").is_some()
            || std::env::var_os("WAYLAND_DISPLAY").is_some();
        if !has_gui {
            return Ok(None);
        }
        if let Some(zenity) = Self::find_in_path("zenity") {
            let mut cmd = tokio::process::Command::new(zenity);
            cmd.args(["--file-selection", "--title", &spec.title]);
            if spec.directory_only {
                cmd.arg("--directory");
            }
            if spec.save_mode {
                cmd.arg("--save");
            }
            if let Some(name) = &spec.default_name {
                cmd.args(["--filename", name]);
            }
            let out = cmd.output().await?;
            if out.status.success() {
                let chosen = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !chosen.is_empty() {
                    return Ok(Some(PathBuf::from(chosen)));
                }
            }
            return Ok(None);
        }
        if spec.directory_only {
            if let Some(kdialog) = Self::find_in_path("kdialog") {
                let out = tokio::process::Command::new(kdialog)
                    .args(["--getexistingdirectory", ".", "--title", &spec.title])
                    .output()
                    .await?;
                if out.status.success() {
                    let chosen = String::from_utf8_lossy(&out.stdout).trim().to_string();
                    if !chosen.is_empty() {
                        return Ok(Some(PathBuf::from(chosen)));
                    }
                }
                return Ok(None);
            }
            if let Some(yad) = Self::find_in_path("yad") {
                let out = tokio::process::Command::new(yad)
                    .args(["--file", "--directory", "--title", &spec.title])
                    .output()
                    .await?;
                if out.status.success() {
                    let chosen = String::from_utf8_lossy(&out.stdout).trim().to_string();
                    if !chosen.is_empty() {
                        return Ok(Some(PathBuf::from(chosen)));
                    }
                }
                return Ok(None);
            }
        }
        Ok(None)
    }

    async fn open_terminal_command(&self, command: &str) -> PlatformResult<()> {
        for term in [
            "x-terminal-emulator",
            "kitty",
            "alacritty",
            "ghostty",
            "gnome-terminal",
            "konsole",
            "xterm",
        ] {
            if let Some(bin) = Self::find_in_path(term) {
                let mut child = std::process::Command::new(bin)
                    .args(["-e", "sh", "-c", command])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()?;
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
                return Ok(());
            }
        }
        Err(PlatformError::NotFound(
            "no Linux terminal emulator found in PATH".into(),
        ))
    }

    async fn reveal_in_file_manager(&self, path: &Path) -> PlatformResult<()> {
        if let Ok(conn) = Connection::session().await {
            if let Ok(proxy) = Proxy::new(
                &conn,
                "org.freedesktop.FileManager1",
                "/org/freedesktop/FileManager1",
                "org.freedesktop.FileManager1",
            )
            .await
            {
                let uri = format!("file://{}", path.display());
                if proxy
                    .call::<_, _, ()>("ShowItems", &(vec![uri], ""))
                    .await
                    .is_ok()
                {
                    return Ok(());
                }
            }
        }
        let target = if path.is_dir() {
            path
        } else {
            path.parent().unwrap_or(path)
        };
        if let Some(xdg) = Self::find_in_path("xdg-open") {
            let mut child = std::process::Command::new(xdg)
                .arg(target)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?;
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
        Ok(())
    }

    async fn trigger_haptic(&self, _pattern: HapticPattern) -> PlatformResult<()> {
        Ok(())
    }
}
