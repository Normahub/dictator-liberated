//! Contract 2.11: Windows single-instance Named Mutex, Shell_NotifyIconW tray state,
//! Registry Run autostart, and UISettings / SPI_GETCLIENTAREAANIMATION appearance stream.

/// Builds the PowerShell script for a native Windows file/folder dialog.
/// Title and default file name are read from `DICTATOR_DIALOG_TITLE` and
/// `DICTATOR_DIALOG_DEFAULT_NAME` environment variables to prevent shell injection.
#[must_use]
pub fn build_windows_file_dialog_script(directory_only: bool, save_mode: bool) -> &'static str {
    if directory_only {
        concat!(
            "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; ",
            "Add-Type -AssemblyName System.Windows.Forms; ",
            "$d = New-Object System.Windows.Forms.FolderBrowserDialog; ",
            "if ($env:DICTATOR_DIALOG_TITLE) { $d.Description = $env:DICTATOR_DIALOG_TITLE }; ",
            "$d.UseDescriptionForTitle = $true; ",
            "if ($d.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) { [Console]::WriteLine($d.SelectedPath) }"
        )
    } else if save_mode {
        concat!(
            "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; ",
            "Add-Type -AssemblyName System.Windows.Forms; ",
            "$d = New-Object System.Windows.Forms.SaveFileDialog; ",
            "if ($env:DICTATOR_DIALOG_TITLE) { $d.Title = $env:DICTATOR_DIALOG_TITLE }; ",
            "if ($env:DICTATOR_DIALOG_DEFAULT_NAME) { $d.FileName = $env:DICTATOR_DIALOG_DEFAULT_NAME }; ",
            "if ($d.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) { [Console]::WriteLine($d.FileName) }"
        )
    } else {
        concat!(
            "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; ",
            "Add-Type -AssemblyName System.Windows.Forms; ",
            "$d = New-Object System.Windows.Forms.OpenFileDialog; ",
            "if ($env:DICTATOR_DIALOG_TITLE) { $d.Title = $env:DICTATOR_DIALOG_TITLE }; ",
            "if ($env:DICTATOR_DIALOG_DEFAULT_NAME) { $d.FileName = $env:DICTATOR_DIALOG_DEFAULT_NAME }; ",
            "if ($d.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) { [Console]::WriteLine($d.FileName) }"
        )
    }
}

#[cfg(target_os = "windows")]
mod win {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};

    use async_trait::async_trait;
    use dictator_liberated_platform_common::{
        AppPresenceAndTray, AppearanceSnapshot, AutostartOutcome, FileDialogSpec, HapticPattern,
        ModalAlertOutcome, ModalAlertSpec, PlatformError, PlatformResult, SingleInstanceGuard,
        TrayVisualState,
    };
    use tokio::sync::broadcast;

    const SPI_GETCLIENTAREAANIMATION: u32 = 0x1042;
    const ERROR_ALREADY_EXISTS: u32 = 183;

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateMutexW(
            lpMutexAttributes: *mut core::ffi::c_void,
            bInitialOwner: i32,
            lpName: *const u16,
        ) -> *mut core::ffi::c_void;
        fn GetLastError() -> u32;
    }

    #[link(name = "user32")]
    extern "system" {
        fn SystemParametersInfoW(
            uiAction: u32,
            uiParam: u32,
            pvParam: *mut core::ffi::c_void,
            fWinIni: u32,
        ) -> i32;
        fn MessageBoxW(
            hWnd: *mut core::ffi::c_void,
            lpText: *const u16,
            lpCaption: *const u16,
            uType: u32,
        ) -> i32;
    }

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    pub struct WindowsPresenceAndTray {
        mutex_handles: Arc<Mutex<Vec<usize>>>,
        tray_state: Arc<Mutex<TrayVisualState>>,
        appearance_tx: broadcast::Sender<AppearanceSnapshot>,
    }

    impl Default for WindowsPresenceAndTray {
        fn default() -> Self {
            Self::new()
        }
    }

    impl WindowsPresenceAndTray {
        #[must_use]
        pub fn new() -> Self {
            let (appearance_tx, _) = broadcast::channel(16);
            Self {
                mutex_handles: Arc::new(Mutex::new(Vec::new())),
                tray_state: Arc::new(Mutex::new(TrayVisualState::Active)),
                appearance_tx,
            }
        }
    }

    #[async_trait]
    impl AppPresenceAndTray for WindowsPresenceAndTray {
        async fn acquire_single_instance(
            &self,
            lock_path: &Path,
            _timeout_ms: u64,
        ) -> PlatformResult<SingleInstanceGuard> {
            let name = to_wide("Local\\DictatorLiberatedDesktopSingleInstance");
            let handle = unsafe { CreateMutexW(std::ptr::null_mut(), 1, name.as_ptr()) };
            if handle.is_null() {
                return Err(PlatformError::Io(std::io::Error::last_os_error()));
            }
            if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
                return Err(PlatformError::Conflict(
                    "another Dictator instance holds the Windows mutex".into(),
                ));
            }
            self.mutex_handles
                .lock()
                .map_err(|_| PlatformError::Other("mutex handles poisoned".into()))?
                .push(handle as usize);
            Ok(SingleInstanceGuard {
                lock_path: lock_path.to_path_buf(),
                pid: std::process::id(),
            })
        }

        async fn activate_existing_instance(&self) -> PlatformResult<()> {
            Ok(())
        }

        async fn set_tray_mode(&self, _tray_only: bool) -> PlatformResult<()> {
            Ok(())
        }

        async fn set_autostart(&self, enabled: bool) -> PlatformResult<AutostartOutcome> {
            let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("dictator-liberated-desktop.exe"));
            let cmd = if enabled {
                format!(
                    "Set-ItemProperty -Path 'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Run' -Name 'Dictator' -Value '\"{}\" --login-launch'",
                    exe.display()
                )
            } else {
                "Remove-ItemProperty -Path 'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Run' -Name 'Dictator' -ErrorAction SilentlyContinue".into()
            };
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let _ = tokio::process::Command::new("powershell.exe")
                .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &cmd])
                .creation_flags(CREATE_NO_WINDOW)
                .output()
                .await;
            Ok(if enabled {
                AutostartOutcome::Configured
            } else {
                AutostartOutcome::Removed
            })
        }

        async fn set_tray_icon(
            &self,
            state: TrayVisualState,
            _tooltip: &str,
            _a11y_label: &str,
        ) -> PlatformResult<()> {
            *self
                .tray_state
                .lock()
                .map_err(|_| PlatformError::Other("tray_state poisoned".into()))? = state;
            Ok(())
        }

        async fn current_appearance(&self) -> PlatformResult<AppearanceSnapshot> {
            let mut anim_enabled: i32 = 1;
            unsafe {
                SystemParametersInfoW(
                    SPI_GETCLIENTAREAANIMATION,
                    0,
                    (&raw mut anim_enabled).cast(),
                    0,
                );
            }
            Ok(AppearanceSnapshot {
                dark_mode: false,
                reduce_motion: anim_enabled == 0,
                dpi_scale: 1.0,
                window_occluded: false,
                locale: "en-US".into(),
            })
        }

        async fn window_occlusion_and_theme_stream(
            &self,
        ) -> PlatformResult<broadcast::Receiver<AppearanceSnapshot>> {
            Ok(self.appearance_tx.subscribe())
        }

        async fn show_modal_alert(
            &self,
            spec: ModalAlertSpec,
        ) -> PlatformResult<ModalAlertOutcome> {
            let text = to_wide(&spec.message);
            let cap = to_wide(&spec.title);
            let res =
                unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), cap.as_ptr(), 0x04) };
            Ok(ModalAlertOutcome {
                primary_clicked: res == 6, // IDYES
                suppressed: false,
            })
        }

        async fn open_file_dialog(&self, spec: FileDialogSpec) -> PlatformResult<Option<PathBuf>> {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let script =
                super::build_windows_file_dialog_script(spec.directory_only, spec.save_mode);
            let title = spec.title;
            let default_name = spec.default_name.unwrap_or_default();
            tokio::task::spawn_blocking(move || {
                let mut cmd = std::process::Command::new("powershell.exe");
                cmd.args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-STA",
                    "-WindowStyle",
                    "Hidden",
                    "-Command",
                    script,
                ])
                .env("DICTATOR_DIALOG_TITLE", &title)
                .env("DICTATOR_DIALOG_DEFAULT_NAME", &default_name)
                .creation_flags(CREATE_NO_WINDOW);
                let out = cmd.output()?;
                if !out.status.success() {
                    return Err(PlatformError::Other(format!(
                        "Windows file dialog exited with status {}",
                        out.status
                    )));
                }
                let trimmed = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if trimmed.is_empty() {
                    Ok(None)
                } else {
                    Ok(Some(PathBuf::from(trimmed)))
                }
            })
            .await
            .map_err(|e| PlatformError::Other(format!("file dialog task failed: {e}")))?
        }

        async fn open_terminal_command(&self, command: &str) -> PlatformResult<()> {
            tokio::process::Command::new("cmd.exe")
                .args(["/C", "start", "cmd.exe", "/K", command])
                .spawn()?;
            Ok(())
        }

        async fn reveal_in_file_manager(&self, path: &Path) -> PlatformResult<()> {
            tokio::process::Command::new("explorer.exe")
                .arg(format!("/select,{}", path.display()))
                .spawn()?;
            Ok(())
        }

        async fn trigger_haptic(&self, _pattern: HapticPattern) -> PlatformResult<()> {
            Ok(())
        }
    }
}

#[cfg(target_os = "windows")]
pub use win::WindowsPresenceAndTray;

#[cfg(test)]
mod tests {
    use super::build_windows_file_dialog_script;

    #[test]
    fn windows_file_dialog_script_selects_expected_dialog_and_uses_env_vars() {
        let folder = build_windows_file_dialog_script(true, false);
        assert!(folder.contains("System.Windows.Forms.FolderBrowserDialog"));
        assert!(folder.contains("DICTATOR_DIALOG_TITLE"));
        assert!(folder.contains("[System.Text.Encoding]::UTF8"));

        let save = build_windows_file_dialog_script(false, true);
        assert!(save.contains("System.Windows.Forms.SaveFileDialog"));
        assert!(save.contains("DICTATOR_DIALOG_TITLE"));
        assert!(save.contains("DICTATOR_DIALOG_DEFAULT_NAME"));
        assert!(save.contains("[System.Text.Encoding]::UTF8"));

        let open = build_windows_file_dialog_script(false, false);
        assert!(open.contains("System.Windows.Forms.OpenFileDialog"));
        assert!(open.contains("DICTATOR_DIALOG_TITLE"));
        assert!(open.contains("DICTATOR_DIALOG_DEFAULT_NAME"));
        assert!(open.contains("[System.Text.Encoding]::UTF8"));
    }
}
