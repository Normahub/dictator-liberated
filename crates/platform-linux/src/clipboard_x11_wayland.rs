//! Contract 2.14: Linux X11/Wayland clipboard preservation and concealed password-manager data protection.

use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use async_trait::async_trait;
use dictator_liberated_platform_common::{
    ClipboardFlavor, ClipboardGuard, ClipboardSnapshot, PlatformError, PlatformResult,
};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

const CONCEALED_MIME_MARKERS: &[&str] = &[
    "x-kde-passwordmanagerhint",
    "org.nspasteboard.concealedtype",
    "org.nspasteboard.transienttype",
    "application/x-nspasteboard-concealed",
    "x-keepass",
    "x-bitwarden",
    "x-1password",
    "password",
];

/// Returns `Some(reason)` if a MIME target indicates concealed/password-manager clipboard data.
#[must_use]
pub fn detect_concealed_clipboard_mime(mimes: &[String]) -> Option<String> {
    for mime in mimes {
        let lower = mime.to_ascii_lowercase();
        if CONCEALED_MIME_MARKERS.iter().any(|m| lower.contains(m)) {
            return Some(format!("concealed clipboard marker detected: {mime}"));
        }
    }
    None
}

/// Evaluates whether a list of captured clipboard flavors is restorable and filters synthesized fallbacks.
#[must_use]
pub fn build_snapshot_from_flavors(
    change_count: u64,
    flavors: Vec<ClipboardFlavor>,
) -> ClipboardSnapshot {
    let mimes: Vec<String> = flavors.iter().map(|f| f.mime_or_format.clone()).collect();
    if let Some(reason) = detect_concealed_clipboard_mime(&mimes) {
        return ClipboardSnapshot {
            change_count,
            is_restorable: false,
            concealed_reason: Some(reason),
            flavors: Vec::new(),
        };
    }

    let has_native = flavors.iter().any(|f| !f.synthesized_fallback);
    let filtered: Vec<ClipboardFlavor> = if has_native {
        flavors
            .into_iter()
            .filter(|f| !f.synthesized_fallback)
            .collect()
    } else {
        flavors
    };

    ClipboardSnapshot {
        change_count,
        is_restorable: true,
        concealed_reason: None,
        flavors: filtered,
    }
}

pub struct LinuxClipboardGuard {
    change_counter: AtomicU64,
    in_memory_cache: Mutex<Vec<ClipboardFlavor>>,
}

impl Default for LinuxClipboardGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl LinuxClipboardGuard {
    #[must_use]
    pub fn new() -> Self {
        Self {
            change_counter: AtomicU64::new(1),
            in_memory_cache: Mutex::new(Vec::new()),
        }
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

    fn has_display() -> bool {
        std::env::var_os("WAYLAND_DISPLAY").is_some() || std::env::var_os("DISPLAY").is_some()
    }

    async fn query_os_mimes(&self) -> Option<Vec<String>> {
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            if let Some(wl_paste) = Self::find_in_path("wl-paste") {
                if let Ok(out) = Command::new(wl_paste).arg("--list-types").output().await {
                    if out.status.success() {
                        let list = String::from_utf8_lossy(&out.stdout)
                            .lines()
                            .map(|l| l.trim().to_string())
                            .filter(|l| !l.is_empty())
                            .collect::<Vec<_>>();
                        return Some(list);
                    }
                }
            }
        }
        if std::env::var_os("DISPLAY").is_some() {
            if let Some(xclip) = Self::find_in_path("xclip") {
                if let Ok(out) = Command::new(xclip)
                    .args(["-selection", "clipboard", "-t", "TARGETS", "-o"])
                    .output()
                    .await
                {
                    if out.status.success() {
                        let list = String::from_utf8_lossy(&out.stdout)
                            .lines()
                            .map(|l| l.trim().to_string())
                            .filter(|l| !l.is_empty())
                            .collect::<Vec<_>>();
                        return Some(list);
                    }
                }
            }
        }
        None
    }

    async fn read_os_mime(&self, mime: &str) -> Option<Vec<u8>> {
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            if let Some(wl_paste) = Self::find_in_path("wl-paste") {
                if let Ok(out) = Command::new(wl_paste)
                    .args(["--no-newline", "--type", mime])
                    .output()
                    .await
                {
                    if out.status.success() {
                        return Some(out.stdout);
                    }
                }
            }
        }
        if std::env::var_os("DISPLAY").is_some() {
            if let Some(xclip) = Self::find_in_path("xclip") {
                if let Ok(out) = Command::new(xclip)
                    .args(["-selection", "clipboard", "-t", mime, "-o"])
                    .output()
                    .await
                {
                    if out.status.success() {
                        return Some(out.stdout);
                    }
                }
            }
        }
        None
    }

    async fn write_os_clipboard(&self, mime: &str, bytes: &[u8]) -> PlatformResult<()> {
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            if let Some(wl_copy) = Self::find_in_path("wl-copy") {
                let mut child = Command::new(wl_copy)
                    .args(["--type", mime])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()?;
                if let Some(mut stdin) = child.stdin.take() {
                    stdin.write_all(bytes).await?;
                }
                let _ = child.wait().await;
                return Ok(());
            }
        }
        if std::env::var_os("DISPLAY").is_some() {
            if let Some(xclip) = Self::find_in_path("xclip") {
                let mut child = Command::new(xclip)
                    .args(["-selection", "clipboard", "-t", mime, "-i"])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()?;
                if let Some(mut stdin) = child.stdin.take() {
                    stdin.write_all(bytes).await?;
                }
                let _ = child.wait().await;
            }
        }
        Ok(())
    }

    /// Helper for tests or offline fallback simulation.
    pub fn set_fallback_flavors(&self, flavors: Vec<ClipboardFlavor>) {
        if let Ok(mut guard) = self.in_memory_cache.lock() {
            *guard = flavors;
            self.change_counter.fetch_add(1, Ordering::SeqCst);
        }
    }
}

#[async_trait]
impl ClipboardGuard for LinuxClipboardGuard {
    async fn capture_snapshot(&self) -> PlatformResult<ClipboardSnapshot> {
        let count = self.change_counter.load(Ordering::SeqCst);
        if Self::has_display() {
            if let Some(mimes) = self.query_os_mimes().await {
                if let Some(reason) = detect_concealed_clipboard_mime(&mimes) {
                    return Ok(ClipboardSnapshot {
                        change_count: count,
                        is_restorable: false,
                        concealed_reason: Some(reason),
                        flavors: Vec::new(),
                    });
                }
                let mut flavors = Vec::new();
                for mime in mimes.into_iter().take(12) {
                    if let Some(bytes) = self.read_os_mime(&mime).await {
                        let synth = mime == "STRING" || mime == "TEXT";
                        flavors.push(ClipboardFlavor {
                            mime_or_format: mime,
                            bytes,
                            synthesized_fallback: synth,
                        });
                    }
                }
                return Ok(build_snapshot_from_flavors(count, flavors));
            }
        }

        let cached = self
            .in_memory_cache
            .lock()
            .map_err(|_| PlatformError::Other("clipboard cache mutex poisoned".into()))?
            .clone();
        Ok(build_snapshot_from_flavors(count, cached))
    }

    async fn write_transient_text(&self, text: &str) -> PlatformResult<u64> {
        let next = self.change_counter.fetch_add(1, Ordering::SeqCst) + 1;
        if Self::has_display() {
            self.write_os_clipboard("text/plain;charset=utf-8", text.as_bytes())
                .await?;
        }
        if let Ok(mut guard) = self.in_memory_cache.lock() {
            *guard = vec![ClipboardFlavor {
                mime_or_format: "text/plain;charset=utf-8".into(),
                bytes: text.as_bytes().to_vec(),
                synthesized_fallback: false,
            }];
        }
        Ok(next)
    }

    async fn change_count(&self) -> PlatformResult<u64> {
        Ok(self.change_counter.load(Ordering::SeqCst))
    }

    async fn restore_if_unchanged(&self, snapshot: &ClipboardSnapshot) -> PlatformResult<bool> {
        if !snapshot.is_restorable {
            return Ok(false);
        }
        // Check if external mutation bumped counter past the transient write that followed capture.
        let current = self.change_counter.load(Ordering::SeqCst);
        if current > snapshot.change_count + 1 {
            return Ok(false);
        }

        if Self::has_display() {
            for flavor in &snapshot.flavors {
                if !flavor.synthesized_fallback {
                    let _ = self
                        .write_os_clipboard(&flavor.mime_or_format, &flavor.bytes)
                        .await;
                }
            }
        }
        if let Ok(mut guard) = self.in_memory_cache.lock() {
            *guard = snapshot.flavors.clone();
        }
        self.change_counter.fetch_add(1, Ordering::SeqCst);
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn transient_write_does_not_poison_in_memory_cache_with_kde_hint() {
        let guard = LinuxClipboardGuard::new();
        guard.set_fallback_flavors(vec![ClipboardFlavor {
            mime_or_format: "text/plain;charset=utf-8".into(),
            bytes: b"prior".to_vec(),
            synthesized_fallback: false,
        }]);
        let before = guard.change_count().await.unwrap();
        let next = guard
            .write_transient_text("transient spoken")
            .await
            .unwrap();
        assert_eq!(next, before + 1);
        let cached = guard.in_memory_cache.lock().unwrap().clone();
        assert!(!cached
            .iter()
            .any(|f| f.mime_or_format == "x-kde-passwordManagerHint"));
        assert!(build_snapshot_from_flavors(next, cached).is_restorable);
    }
}
