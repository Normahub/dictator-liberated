//! Contract 2.4: Windows app relocation, Zone.Identifier quarantine clearing & detached swapper.

#[cfg(target_os = "windows")]
mod win {
    use std::path::{Path, PathBuf};
    use std::process::Stdio;

    use async_trait::async_trait;
    use dictator_liberated_platform_common::{
        PlatformError, PlatformResult, RelocationAndUpdater, RelocationState,
    };

    #[derive(Debug, Default, Clone)]
    pub struct WindowsRelocationAndUpdater;

    #[async_trait]
    impl RelocationAndUpdater for WindowsRelocationAndUpdater {
        async fn detect_quarantine_or_readonly(&self) -> PlatformResult<RelocationState> {
            let exe = std::env::current_exe()?;
            let lower = exe.to_string_lossy().to_ascii_lowercase();
            if lower.contains("\\appdata\\local\\temp\\")
                || lower.contains("\\temporary internet files\\")
            {
                return Ok(RelocationState::QuarantinedOrReadOnly {
                    mount_path: exe.parent().map(Path::to_path_buf).unwrap_or(exe),
                    original_install_dir: std::env::var_os("LOCALAPPDATA")
                        .map(|d| PathBuf::from(d).join("Dictator")),
                });
            }
            Ok(RelocationState::InPlace)
        }

        async fn verify_install_writable(&self, install_dir: &Path) -> PlatformResult<()> {
            let probe = install_dir.join(format!(".dictator-liberated-write-probe-{}", std::process::id()));
            tokio::fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&probe)
                .await
                .map_err(|e| PlatformError::PermissionDenied(e.to_string()))?;
            let _ = tokio::fs::remove_file(&probe).await;
            Ok(())
        }

        async fn clear_quarantine_markers(&self, staged_dir: &Path) -> PlatformResult<()> {
            // Remove NTFS Alternate Data Stream `Zone.Identifier` if present.
            if let Ok(mut rd) = tokio::fs::read_dir(staged_dir).await {
                while let Ok(Some(entry)) = rd.next_entry().await {
                    let ads = format!("{}:Zone.Identifier", entry.path().display());
                    let _ = tokio::fs::remove_file(ads).await;
                }
            }
            Ok(())
        }

        async fn spawn_detached_swapper(
            &self,
            pid: u32,
            current_dir: &Path,
            staged_dir: &Path,
        ) -> PlatformResult<()> {
            use std::os::windows::process::CommandExt;
            const DETACHED_PROCESS: u32 = 0x0000_0008;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;

            let backup = current_dir.with_extension(format!("bak.{}", std::process::id()));
            let ps_script = format!(
                "Wait-Process -Id {} -ErrorAction SilentlyContinue; \
                 if (Test-Path '{}') {{ Move-Item -Force '{}' '{}' }}; \
                 Move-Item -Force '{}' '{}'; \
                 Remove-Item -Recurse -Force '{}' -ErrorAction SilentlyContinue",
                pid,
                current_dir.display(),
                current_dir.display(),
                backup.display(),
                staged_dir.display(),
                current_dir.display(),
                backup.display()
            );
            std::process::Command::new("powershell.exe")
                .args([
                    "-NoProfile",
                    "-WindowStyle",
                    "Hidden",
                    "-Command",
                    &ps_script,
                ])
                .creation_flags(DETACHED_PROCESS | CREATE_NO_WINDOW)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?;
            Ok(())
        }
    }
}

#[cfg(target_os = "windows")]
pub use win::WindowsRelocationAndUpdater;
