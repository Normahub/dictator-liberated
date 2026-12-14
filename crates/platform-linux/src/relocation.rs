//! Contract 2.4: Linux app relocation / read-only mount detection & detached swapper.

use std::path::{Path, PathBuf};
use std::process::Stdio;

use async_trait::async_trait;
use dictator_liberated_platform_common::{
    PlatformError, PlatformResult, RelocationAndUpdater, RelocationState,
};

#[derive(Debug, Default, Clone)]
pub struct LinuxRelocationAndUpdater;

impl LinuxRelocationAndUpdater {
    /// Inspects `/proc/mounts` text and executable path to detect read-only mounts or AppImage temp mounts.
    #[must_use]
    pub fn classify_exe_and_mounts(
        exe_path: &Path,
        mounts_content: &str,
        appimage_origin: Option<&Path>,
    ) -> RelocationState {
        if let Some(appimage) = appimage_origin {
            let mount_path = exe_path
                .ancestors()
                .find(|p| {
                    p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.starts_with(".mount_"))
                })
                .unwrap_or(exe_path)
                .to_path_buf();
            return RelocationState::QuarantinedOrReadOnly {
                mount_path,
                original_install_dir: appimage.parent().map(Path::to_path_buf),
            };
        }

        let mut best_match: Option<(usize, PathBuf, bool)> = None;
        for line in mounts_content.lines() {
            let mut parts = line.split_whitespace();
            let _dev = parts.next();
            let Some(mount_point_raw) = parts.next() else {
                continue;
            };
            let _fstype = parts.next();
            let Some(opts) = parts.next() else {
                continue;
            };
            let mount_point = PathBuf::from(mount_point_raw.replace("\\040", " "));
            if exe_path.starts_with(&mount_point) {
                let depth = mount_point.as_os_str().len();
                let is_ro = opts.split(',').any(|o| o == "ro");
                if best_match.as_ref().is_none_or(|(d, _, _)| depth > *d) {
                    best_match = Some((depth, mount_point, is_ro));
                }
            }
        }

        if let Some((_, mount_path, true)) = best_match {
            return RelocationState::QuarantinedOrReadOnly {
                mount_path,
                original_install_dir: exe_path.parent().map(Path::to_path_buf),
            };
        }

        RelocationState::InPlace
    }
}

#[async_trait]
impl RelocationAndUpdater for LinuxRelocationAndUpdater {
    async fn detect_quarantine_or_readonly(&self) -> PlatformResult<RelocationState> {
        let exe_path = std::env::current_exe()?.canonicalize()?;
        let mounts = tokio::fs::read_to_string("/proc/mounts")
            .await
            .unwrap_or_default();
        let appimage = std::env::var_os("APPIMAGE").map(PathBuf::from);
        Ok(Self::classify_exe_and_mounts(
            &exe_path,
            &mounts,
            appimage.as_deref(),
        ))
    }

    async fn verify_install_writable(&self, install_dir: &Path) -> PlatformResult<()> {
        if !install_dir.exists() {
            return Err(PlatformError::NotFound(format!(
                "install directory does not exist: {}",
                install_dir.display()
            )));
        }
        let probe = install_dir.join(format!(".dictator-liberated-write-probe-{}", std::process::id()));
        tokio::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&probe)
            .await
            .map_err(|e| {
                PlatformError::PermissionDenied(format!(
                    "install directory not writable ({}): {e}",
                    install_dir.display()
                ))
            })?;
        let _ = tokio::fs::remove_file(&probe).await;
        Ok(())
    }

    async fn clear_quarantine_markers(&self, staged_dir: &Path) -> PlatformResult<()> {
        if !staged_dir.exists() {
            return Err(PlatformError::NotFound(staged_dir.display().to_string()));
        }
        // Best-effort clear of common Linux download origin xattrs if setfattr is present.
        for attr in [
            "user.xdg.origin.url",
            "user.xdg.referrer.url",
            "user.dictator-liberated.quarantine",
        ] {
            let _ = std::process::Command::new("setfattr")
                .args(["-x", attr])
                .arg(staged_dir)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        Ok(())
    }

    async fn spawn_detached_swapper(
        &self,
        pid: u32,
        current_dir: &Path,
        staged_dir: &Path,
    ) -> PlatformResult<()> {
        if !staged_dir.exists() {
            return Err(PlatformError::NotFound(format!(
                "staged update dir missing: {}",
                staged_dir.display()
            )));
        }
        let backup_dir = current_dir.with_extension(format!("bak.{}", std::process::id()));
        let script = r#"
target_pid="$1"
current_dir="$2"
staged_dir="$3"
backup_dir="$4"
waited=0
while kill -0 "$target_pid" 2>/dev/null; do
  sleep 0.2
  waited=$((waited + 1))
  if [ "$waited" -ge 300 ]; then
    exit 1
  fi
done
rm -rf "$backup_dir"
if [ -e "$current_dir" ]; then
  mv "$current_dir" "$backup_dir" || exit 1
fi
if mv "$staged_dir" "$current_dir"; then
  rm -rf "$backup_dir"
else
  if [ -e "$backup_dir" ] && [ ! -e "$current_dir" ]; then
    mv "$backup_dir" "$current_dir" || true
  fi
  exit 1
fi
"#;
        let mut cmd = std::process::Command::new("/bin/sh");
        cmd.arg("-c")
            .arg(script)
            .arg("dictator-liberated-swapper")
            .arg(pid.to_string())
            .arg(current_dir)
            .arg(staged_dir)
            .arg(&backup_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());

        #[cfg(target_os = "linux")]
        {
            use std::os::unix::process::CommandExt;
            // SAFETY: `setsid()` is async-signal-safe between fork and exec.
            unsafe {
                cmd.pre_exec(|| {
                    libc::setsid();
                    Ok(())
                });
            }
        }
        cmd.spawn()?;
        Ok(())
    }
}
