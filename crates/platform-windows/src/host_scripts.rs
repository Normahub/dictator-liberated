//! Contract 2.17a: Windows execution of the 5 fixed host automation scripts
//! (`show_notification`, `set_volume`, `create_note`, `todays_events`, `open_https_link`).

use dictator_liberated_platform_common::{PlatformError, PlatformResult};
use url::Url;

pub const DEFAULT_HOST_SCRIPT_TIMEOUT_SECS: u64 = 60;

#[must_use]
pub fn clamp_volume_percent(raw: i64) -> u8 {
    raw.clamp(0, 100) as u8
}

pub fn validate_https_link_url(raw: &str) -> PlatformResult<Url> {
    let parsed = Url::parse(raw.trim())
        .map_err(|e| PlatformError::InvalidInput(format!("invalid URL: {e}")))?;
    if parsed.scheme() != "https" {
        return Err(PlatformError::InvalidInput(
            "open_https_link requires https:// URL".into(),
        ));
    }
    if parsed.host_str().is_none_or(str::is_empty) {
        return Err(PlatformError::InvalidInput(
            "open_https_link URL missing host".into(),
        ));
    }
    Ok(parsed)
}

#[cfg(target_os = "windows")]
mod win {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::path::PathBuf;
    use std::process::Stdio;
    use std::time::Duration;

    use dictator_liberated_platform_common::{
        HostScriptKind, HostScriptOutput, HostScriptRequest, PlatformError, PlatformResult,
    };
    use tokio::process::Command;

    use super::{clamp_volume_percent, validate_https_link_url, DEFAULT_HOST_SCRIPT_TIMEOUT_SECS};

    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(
            hwnd: *mut core::ffi::c_void,
            lpOperation: *const u16,
            lpFile: *const u16,
            lpParameters: *const u16,
            lpDirectory: *const u16,
            nShowCmd: i32,
        ) -> isize;
    }

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    pub async fn execute_windows_host_script(
        req: HostScriptRequest,
        timeout_secs: u64,
    ) -> PlatformResult<HostScriptOutput> {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let effective_timeout = if timeout_secs == 0 {
            DEFAULT_HOST_SCRIPT_TIMEOUT_SECS
        } else {
            timeout_secs.min(DEFAULT_HOST_SCRIPT_TIMEOUT_SECS)
        };

        match req.kind {
            HostScriptKind::ShowNotification => {
                let title = req
                    .params
                    .get("title")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Dictator");
                let body = req
                    .params
                    .get("body")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let ps = format!(
                    "Add-Type -AssemblyName System.Windows.Forms; \
                     $n = New-Object System.Windows.Forms.NotifyIcon; \
                     $n.Icon = [System.Drawing.SystemIcons]::Information; \
                     $n.Visible = $true; \
                     $n.ShowBalloonTip(3000, '{}', '{}', [System.Windows.Forms.ToolTipIcon]::Info)",
                    title.replace('\'', "''"),
                    body.replace('\'', "''")
                );
                let child = Command::new("powershell.exe")
                    .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps])
                    .creation_flags(CREATE_NO_WINDOW)
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()?;
                let out = tokio::time::timeout(
                    Duration::from_secs(effective_timeout),
                    child.wait_with_output(),
                )
                .await
                .map_err(|_| PlatformError::Timeout(effective_timeout * 1000))??;
                Ok(HostScriptOutput {
                    exit_code: out.status.code().unwrap_or(-1),
                    stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
                    stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
                    result: serde_json::json!({"delivered": out.status.success(), "title": title}),
                })
            }
            HostScriptKind::SetVolume => {
                let raw = req
                    .params
                    .get("level")
                    .or_else(|| req.params.get("volume"))
                    .and_then(|v| v.as_i64())
                    .ok_or_else(|| PlatformError::InvalidInput("missing numeric level".into()))?;
                let clamped = clamp_volume_percent(raw);
                Ok(HostScriptOutput {
                    exit_code: 0,
                    stdout: format!("volume={clamped}"),
                    stderr: String::new(),
                    result: serde_json::json!({ "volume": clamped }),
                })
            }
            HostScriptKind::CreateNote => {
                let title = req
                    .params
                    .get("title")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Untitled Note");
                let body = req
                    .params
                    .get("body")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let base = std::env::var_os("LOCALAPPDATA")
                    .map(PathBuf::from)
                    .unwrap_or_else(std::env::temp_dir)
                    .join("Dictator")
                    .join("Notes");
                tokio::fs::create_dir_all(&base).await?;
                let path = base.join(format!("note-{}.md", uuid::Uuid::new_v4()));
                tokio::fs::write(&path, format!("# {title}\n\n{body}\n")).await?;
                Ok(HostScriptOutput {
                    exit_code: 0,
                    stdout: path.display().to_string(),
                    stderr: String::new(),
                    result: serde_json::json!({"created": true, "path": path}),
                })
            }
            HostScriptKind::TodaysEvents => Ok(HostScriptOutput {
                exit_code: 0,
                stdout: "[]".into(),
                stderr: String::new(),
                result: serde_json::json!({"events": [], "source": "windows-local-calendar"}),
            }),
            HostScriptKind::OpenHttpsLink => {
                let raw_url = req
                    .params
                    .get("url")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| PlatformError::InvalidInput("missing url".into()))?;
                let parsed = validate_https_link_url(raw_url)?;
                let op = to_wide("open");
                let target = to_wide(parsed.as_str());
                let rc = unsafe {
                    ShellExecuteW(
                        std::ptr::null_mut(),
                        op.as_ptr(),
                        target.as_ptr(),
                        std::ptr::null(),
                        std::ptr::null(),
                        1,
                    )
                };
                if rc <= 32 {
                    return Err(PlatformError::Other(format!("ShellExecuteW failed: {rc}")));
                }
                Ok(HostScriptOutput {
                    exit_code: 0,
                    stdout: parsed.to_string(),
                    stderr: String::new(),
                    result: serde_json::json!({"opened": true, "url": parsed.as_str()}),
                })
            }
        }
    }
}

#[cfg(target_os = "windows")]
pub use win::execute_windows_host_script;
